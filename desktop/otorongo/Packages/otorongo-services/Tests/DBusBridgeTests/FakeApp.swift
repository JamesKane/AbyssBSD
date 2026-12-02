// SPDX-License-Identifier: BSD-2-Clause
//
// An application at the other end of a socket pair, speaking real D-Bus
// bytes (DBusWire), and a fake GTK application that exports org.gtk.Menus
// and org.gtk.Actions the way the GLib documentation describes them. Single
// threaded: the test turns the bridge and lets the app answer, in rounds.

import DBusWire
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

/// The test's own clock: nothing waits for real time.
final class Clock {
    var now = 1000.0
}

func makeServer(_ clock: Clock, limits: DBusServerLimits = DBusServerLimits()) throws -> DBusServer {
    let s = try DBusServer(limits: limits)
    s.now = { clock.now }
    return s
}

func ascii(_ s: String) -> [UInt8] { Array(s.utf8) }

func hex(_ s: String) -> String {
    let digits = Array("0123456789abcdef")
    return String(s.utf8.flatMap { [digits[Int($0 >> 4)], digits[Int($0 & 0xF)]] })
}

class FakeApp {
    private(set) var fd: Int32
    let server: DBusServer
    var input: [UInt8] = []
    var serial: UInt32 = 0
    var unique: [UInt8] = []
    /// Messages read and not yet looked at.
    var inbox: [Message] = []
    /// Whether the bridge has hung up.
    var ended = false
    /// Whether the bridge has let the connection go: asked of the bridge, as
    /// the end of the socket shows only once every copy is closed, and a
    /// process another test forks holds a copy until it execs.
    var dropped: Bool { id.map { !server.isOpen($0) } ?? true }
    var id: ConnectionID?

    init(_ server: DBusServer, pid: Int32? = getpid(), uid: UInt32 = geteuid()) throws {
        let pair = try IPC.socketPair(transport: .stream)
        fd = pair.0
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL, 0) | O_NONBLOCK)
        try? UnixSocket.disableSIGPIPE(fd)
        self.server = server
        id = server.adopt(pair.1, credentials: UnixSocket.PeerCredentials(uid: uid, gid: getegid(), pid: pid))
    }

    deinit { hangUp() }

    /// Close our end, once: a descriptor closed twice may be another test's by then.
    func hangUp() {
        if fd >= 0 { close(fd) }
        fd = -1
    }

    func write(_ bytes: [UInt8], descriptors: [Int32] = []) {
        var at = 0
        var fds = descriptors
        while at < bytes.count {
            guard let n = try? UnixSocket.send(fd, Array(bytes[at...]), descriptors: fds) else { return }
            fds = []
            at += n
        }
    }

    /// Everything the bridge has sent.
    func read() {
        while true {
            guard let r = try? UnixSocket.receive(fd, capacity: 65536, detectOversize: false) else { return }
            for d in r.descriptors { close(d) }
            if r.peerClosed { ended = true; return }
            input += r.bytes
        }
    }

    /// Lines of the authentication conversation read so far.
    func lines() -> [String] {
        read()
        let text = String(decoding: input, as: UTF8.self)
        return text.split(separator: "\r\n").map(String.init)
    }

    /// Parse every whole message in `input` into `inbox`.
    func receive() {
        read()
        while let total = try? Message.frameLength(input), input.count >= total {
            if let m = try? Message(bytes: Array(input.prefix(total))) { inbox.append(m) }
            input.removeFirst(total)
        }
    }

    func send(_ m: Message, descriptors: [Int32] = []) {
        guard let bytes = try? m.encoded() else { fatalError("unencodable \(m)") }
        write(bytes, descriptors: descriptors)
    }

    func nextSerial() -> UInt32 { serial += 1; return serial }

    @discardableResult
    func callDriver(_ member: String, _ body: [DBusValue] = [], interface: String = "org.freedesktop.DBus",
                    flags: MessageFlags = []) -> UInt32 {
        let s = nextSerial()
        send(Message(type: .methodCall, serial: s, flags: flags, path: "/org/freedesktop/DBus",
                     interface: interface, member: member, destination: "org.freedesktop.DBus", body: body))
        return s
    }

    /// The reply (or error) to `serial`, once the bridge has turned.
    func reply(to serial: UInt32) -> Message? {
        receive()
        guard let i = inbox.firstIndex(where: { $0.replySerial == serial }) else { return nil }
        return inbox.remove(at: i)
    }

    /// Authenticate as GDBus does, agree descriptors, and say Hello.
    func connect(_ turn: () -> Void) {
        write([0] + ascii("AUTH EXTERNAL \(hex(String(geteuid())))\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\n"))
        turn()
        read()
        // The two lines of the conversation, then messages.
        for _ in 0..<2 {
            guard let nl = input.firstIndex(of: 0x0A) else { break }
            input.removeFirst(nl + 1)
        }
        let s = callDriver("Hello")
        turn()
        if case .string(let name)? = reply(to: s)?.body.first { unique = name }
        inbox.removeAll()
    }
}

/// A GTK application: a menu bar at `/app/menus/menubar`, an application
/// at `/app` and a window at `/app/window/1`.
final class FakeGtk: FakeApp {
    var groups: [UInt32: [(menu: UInt32, items: [[String: DBusValue]])]] = [:]
    var appActions: [String: GAction] = [:]
    var winActions: [String: GAction] = [:]
    /// What the bridge asked, in order: "Start [0]", "End [0, 1]", "Activate win.x".
    var log: [String] = []
    var activations: [(path: String, name: String, parameter: [DBusValue])] = []
    /// Ignore calls, as an application that has hung.
    var silent = false
    /// Keep calls unanswered until `answerHeld`, as a busy application.
    var holding = false
    private var held: [Message] = []

    func answerHeld() {
        let calls = held
        held = []
        for m in calls { answer(m) }
    }

    static let menubar = "/app/menus/menubar"
    static let appPath = "/app"
    static let windowPath = "/app/window/1"

    var properties: ForeignMenuWire.Properties {
        ForeignMenuWire.Properties(window: 7, pid: getpid(), appID: "org.example.Editor",
                                   uniqueName: String(decoding: unique, as: UTF8.self),
                                   menuBarPath: Self.menubar, windowPath: Self.windowPath,
                                   applicationPath: Self.appPath)
    }

    static func item(_ label: String, action: String? = nil, target: DBusValue? = nil, accel: String? = nil,
                     section: (UInt32, UInt32)? = nil, submenu: (UInt32, UInt32)? = nil,
                     hiddenWhen: String? = nil) -> [String: DBusValue] {
        var d: [String: DBusValue] = ["label": .string(ascii(label))]
        if let action { d["action"] = .string(ascii(action)) }
        if let target { d["target"] = target }
        if let accel { d["accel"] = .string(ascii(accel)) }
        if let hiddenWhen { d["hidden-when"] = .string(ascii(hiddenWhen)) }
        if let s = section { d[":section"] = .structure([.uint32(s.0), .uint32(s.1)]) }
        if let s = submenu { d[":submenu"] = .structure([.uint32(s.0), .uint32(s.1)]) }
        return d
    }

    static func encode(_ items: [[String: DBusValue]]) -> DBusValue {
        let entry = DBusType.dictEntry(key: .string, value: .variant)
        return .array(.array(entry), items.map { item in
            .array(entry, item.keys.sorted().map { .dictEntry(key: .string(ascii($0)), value: .variant(item[$0]!)) })
        })
    }

    static func encode(_ a: GAction) -> DBusValue {
        .structure([.boolean(a.enabled), .signature(a.parameterType),
                    .array(.variant, a.state.map { [.variant($0)] } ?? [])])
    }

    static let actionType = DBusType.dictEntry(key: .string, value: .structure([.boolean, .signature, .array(.variant)]))

    /// Answer every call that has come.
    func serve() {
        receive()
        let calls = inbox.filter { $0.type == .methodCall }
        inbox.removeAll { $0.type == .methodCall }
        guard !silent else { return }
        if holding {
            held += calls
            return
        }
        for m in calls { answer(m) }
    }

    private func answer(_ m: Message) {
        let path = String(decoding: m.path ?? [], as: UTF8.self)
        let member = String(decoding: m.member ?? [], as: UTF8.self)
        func ok(_ body: [DBusValue]) {
            guard !m.flags.contains(.noReplyExpected) else { return }
            var r = Message(type: .methodReturn, serial: nextSerial(), replySerial: m.serial, body: body)
            r.destination = m.sender
            send(r)
        }
        func numbers(_ v: DBusValue?) -> [UInt32] {
            guard case .array(_, let xs)? = v else { return [] }
            return xs.compactMap { if case .uint32(let n) = $0 { return n } else { return nil } }
        }
        switch (path, member) {
        case (Self.menubar, "Start"):
            let asked = numbers(m.body.first)
            log.append("Start \(asked)")
            var rows: [DBusValue] = []
            for g in asked.sorted() {
                for (menu, items) in groups[g] ?? [] {
                    rows.append(.structure([.uint32(g), .uint32(menu), Self.encode(items)]))
                }
            }
            let rowType = DBusType.structure([.uint32, .uint32, .array(.array(.dictEntry(key: .string, value: .variant)))])
            ok([.array(rowType, rows)])
        case (Self.menubar, "End"):
            log.append("End \(numbers(m.body.first))")
        case (Self.appPath, "DescribeAll"), (Self.windowPath, "DescribeAll"):
            let actions = path == Self.appPath ? appActions : winActions
            ok([.array(Self.actionType, actions.keys.sorted().map {
                .dictEntry(key: .string(ascii($0)), value: Self.encode(actions[$0]!))
            })])
        case (_, "Activate"):
            guard case .string(let name)? = m.body.first, m.body.count == 3,
                  case .array(_, let parameter) = m.body[1] else { return }
            let n = String(decoding: name, as: UTF8.self)
            log.append("Activate \(path == Self.appPath ? "app" : "win").\(n)")
            activations.append((path, n, parameter))
            ok([])
        default:
            var e = Message(type: .error, serial: nextSerial(), errorName: "org.freedesktop.DBus.Error.UnknownMethod",
                            replySerial: m.serial)
            e.destination = m.sender
            if !m.flags.contains(.noReplyExpected) { send(e) }
        }
    }

    /// `org.gtk.Menus.Changed` for one menu.
    func menuChanged(group: UInt32, menu: UInt32, position: UInt32, removed: UInt32, added: [[String: DBusValue]]) {
        let rowType = DBusType.structure([.uint32, .uint32, .uint32, .uint32,
                                          .array(.array(.dictEntry(key: .string, value: .variant)))])
        send(Message(type: .signal, serial: nextSerial(), path: Self.menubar, interface: "org.gtk.Menus",
                     member: "Changed",
                     body: [.array(rowType, [.structure([.uint32(group), .uint32(menu), .uint32(position),
                                                         .uint32(removed), Self.encode(added)])])]))
    }

    /// `org.gtk.Actions.Changed` on the window: enabled flags only.
    func windowActionsChanged(enabled: [String: Bool]) {
        for (k, v) in enabled { winActions[k]?.enabled = v }
        send(Message(type: .signal, serial: nextSerial(), path: Self.windowPath, interface: "org.gtk.Actions",
                     member: "Changed",
                     body: [.array(.string, []),
                            .array(.dictEntry(key: .string, value: .boolean),
                                   enabled.keys.sorted().map { .dictEntry(key: .string(ascii($0)), value: .boolean(enabled[$0]!)) }),
                            .array(.dictEntry(key: .string, value: .variant), []),
                            .array(Self.actionType, [])]))
    }
}

/// Records what the bridge publishes, and keeps the providers, as the real
/// host's MenuServices do (weakly: the bridge keeps them).
final class Recorder: MenuPublisher {
    var published: [String: MenuProvider] = [:]
    var changes: [String: Int] = [:]
    var withdrawn: [String] = []
    func publish(_ name: String, _ provider: MenuProvider) -> Bool {
        published[name] = provider
        return true
    }
    func changed(_ name: String) { changes[name, default: 0] += 1 }
    func withdraw(_ name: String) {
        published[name] = nil
        withdrawn.append(name)
    }
}
