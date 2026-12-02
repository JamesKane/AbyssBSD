// SPDX-License-Identifier: BSD-2-Clause
//
// The bridge's D-Bus sockets: applications connect to it as their session
// bus (`DBUS_SESSION_BUS_ADDRESS=unix:path=…`). Adapted from ADE's
// BridgeEndpoint (AbyssBSD desktop/de/dbusbridge, e329b0c2^), with the
// corrections its Rust port made and SALVAGE §3 lists:
//
// - A write's byte count is success, not failure (ADE's Swift took any
//   nonzero result of sending descriptors as an error), and a short write
//   resumes where it stopped.
// - Descriptors that arrive are counted against a limit, and each message's
//   own are closed as soon as it is read: the bridge forwards nothing, so
//   nothing it was sent can be sent twice. A message that declares
//   descriptors that did not come ends the connection.
// - The reader (DBusWire) has its depth, size and signature limits, and a
//   frame's length is checked before any room is made for it.
//
// One `poll(2)` loop, every connection non-blocking, no thread per client.
// A peer that stops reading fills its own queue and is dropped when that
// passes a limit; a peer that stops answering times out its calls. Nobody
// waits for anybody.
//
// It is a bridge, never a bus (ADR-0005): every connection talks to the
// driver (Driver.swift) and to the bridge, never to another connection. A
// message to any other name is answered ServiceUnknown at once, so nothing
// waits on a portal that isn't here. Nothing is started by name.

import DBusWire
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo) public typealias ConnectionID = UInt64

/// How a call the bridge made ended.
@_spi(Otorongo) public enum CallResult: Sendable {
    case reply(Message)
    /// An error reply: its name, and the message.
    case error(String, Message)
    /// The application didn't answer in time.
    case timedOut
    /// The connection ended first.
    case closed
}

@_spi(Otorongo) public struct DBusServerLimits: Sendable {
    public var maxConnections = 64
    /// The longest message taken, header and body.
    public var maxMessage = 4 << 20
    /// Unsent bytes for one connection before it is dropped as not reading.
    public var maxQueued = 8 << 20
    /// Descriptors received and not yet taken by a message, and the most one
    /// message may declare.
    public var maxDescriptors = 16
    /// Calls the bridge may have waiting on one connection.
    public var maxPendingCalls = 256
    public init() {}
}

@_spi(Otorongo) public final class DBusServer {
    /// The bridge's own unique name: the sender of every call it makes.
    public static let bridgeName = Array(":1.0".utf8)

    private final class Connection {
        let id: ConnectionID
        let fd: Int32
        let credentials: UnixSocket.PeerCredentials
        var sasl: SASLServer?
        var descriptorsAgreed = false
        var input: [UInt8] = []
        var inputStart = 0
        var descriptors: [Int32] = []
        var output: [[UInt8]] = []
        var outputOffset = 0
        var queued = 0
        var driver: DriverPeer
        var serial: UInt32 = 0
        var calls: [UInt32: (deadline: Double, done: (CallResult) -> Void)] = [:]

        init(id: ConnectionID, fd: Int32, credentials: UnixSocket.PeerCredentials, sasl: SASLServer) {
            self.id = id
            self.fd = fd
            self.credentials = credentials
            self.sasl = sasl
            driver = DriverPeer(unique: Array(":1.\(id)".utf8), uid: credentials.uid, pid: credentials.pid)
        }

        func nextSerial() -> UInt32 {
            serial = serial &+ 1
            if serial == 0 { serial = 1 }
            return serial
        }
    }

    public let limits: DBusServerLimits
    private let wireLimits: Limits
    /// 32 hex digits, for `OK` and `GetId`.
    public let guid: [UInt8]
    private var listener: IPC.Server?
    private var acceptPausedUntil = 0.0
    private var connections: [ConnectionID: Connection] = [:]
    private var lastID: ConnectionID = 0
    private let uid = geteuid()
    private let pid = getpid()

    /// Monotonic seconds. A test sets its own.
    public var now: () -> Double = monotonicSeconds
    public var say: (String) -> Void = { _ in }
    /// A connection said Hello: its unique name is known.
    public var onGreeted: (ConnectionID) -> Void = { _ in }
    /// A signal for the bridge (broadcast, or sent to it).
    public var onSignal: (ConnectionID, Message) -> Void = { _, _ in }
    /// A reply came to a call that had already timed out.
    public var onLateReply: (ConnectionID) -> Void = { _ in }
    /// A connection has ended. Its calls have been told `.closed` already.
    public var onClosed: (ConnectionID) -> Void = { _ in }

    private var services: [BusService] = []
    private var serviceNames: [[UInt8]: BusService] = [:]

    /// Answer for `service`'s names from now on. A name already taken by
    /// another service is not taken again; false then.
    @discardableResult
    public func register(_ service: BusService) -> Bool {
        guard service.names.allSatisfy({ serviceNames[$0] == nil && DBusText.isValidBusName($0) && $0.first != UInt8(ascii: ":") }) else {
            return false
        }
        services.append(service)
        for n in service.names { serviceNames[n] = service }
        return true
    }

    /// The names the bridge answers for, in order of registration.
    public var serviceNameList: [[UInt8]] { services.flatMap(\.names) }

    /// Listen at `path` (mode 0600, the socket a session names in
    /// `DBUS_SESSION_BUS_ADDRESS`); nil listens nowhere, for connections
    /// handed in with `adopt`.
    public init(listeningAt path: String? = nil, limits: DBusServerLimits = DBusServerLimits()) throws(IPCError) {
        self.limits = limits
        wireLimits = Limits(maxMessageLength: limits.maxMessage, maxDescriptors: limits.maxDescriptors)
        var random = SystemRandomNumberGenerator()
        var hex: [UInt8] = []
        let digits = Array("0123456789abcdef".utf8)
        for _ in 0..<16 {
            let b = UInt8.random(in: 0...255, using: &random)
            hex += [digits[Int(b >> 4)], digits[Int(b & 0xF)]]
        }
        guid = hex
        if let path {
            let server = try IPC.Server(path: path, mode: 0o600, transport: .stream)
            try server.setNonBlocking(true)
            listener = server
        }
    }

    deinit {
        for c in connections.values {
            Glibc.close(c.fd)
            for d in c.descriptors { Glibc.close(d) }
        }
        listener?.shutdownAndUnlink()
    }

    /// Stop listening and remove the socket.
    public func shutdown() {
        listener?.shutdownAndUnlink()
        listener = nil
    }

    public var connectionCount: Int { connections.count }

    public func isOpen(_ id: ConnectionID) -> Bool { connections[id] != nil }

    // MARK: - Connections

    /// A connection, which the server now owns, from a peer whose
    /// credentials are `credentials`. Nil when it was refused: another
    /// user's, or one too many.
    @discardableResult
    public func adopt(_ fd: Int32, credentials: UnixSocket.PeerCredentials) -> ConnectionID? {
        let flags = fcntl(fd, F_GETFL, 0)
        guard credentials.uid == uid, connections.count < limits.maxConnections,
              flags >= 0, fcntl(fd, F_SETFL, flags | O_NONBLOCK) >= 0 else {
            say("refused a connection (\(credentials.uid == uid ? "too many" : "another user's"))")
            Glibc.close(fd)
            return nil
        }
        try? UnixSocket.disableSIGPIPE(fd)
        lastID += 1
        connections[lastID] = Connection(id: lastID, fd: fd, credentials: credentials,
                                         sasl: SASLServer(uid: credentials.uid, guid: guid))
        return lastID
    }

    /// The connection whose unique name is `name`, once it has said Hello.
    public func connection(named name: [UInt8]) -> ConnectionID? {
        connections.values.first { $0.driver.greeted && $0.driver.unique == name }?.id
    }

    public func uniqueName(of id: ConnectionID) -> [UInt8]? {
        connections[id].flatMap { $0.driver.greeted ? $0.driver.unique : nil }
    }

    public func credentials(of id: ConnectionID) -> UnixSocket.PeerCredentials? { connections[id]?.credentials }

    /// End a connection.
    public func close(_ id: ConnectionID, _ why: String = "") {
        guard let c = connections.removeValue(forKey: id) else { return }
        if !why.isEmpty { say("dropped \(String(decoding: c.driver.unique, as: UTF8.self)): \(why)") }
        Glibc.close(c.fd)
        for d in c.descriptors { Glibc.close(d) }
        let calls = c.calls
        c.calls = [:]
        for serial in calls.keys.sorted() { calls[serial]?.done(.closed) }
        for service in services { service.closed(id) }
        onClosed(id)
    }

    // MARK: - The loop

    /// What to watch: the listener and every connection.
    public var watched: [pollfd] {
        var fds: [pollfd] = []
        if let listener, now() >= acceptPausedUntil {
            fds.append(pollfd(fd: listener.fd, events: Int16(POLLIN), revents: 0))
        }
        for id in connections.keys.sorted() {
            guard let c = connections[id] else { continue }
            fds.append(pollfd(fd: c.fd, events: Int16(POLLIN) | (c.output.isEmpty ? 0 : Int16(POLLOUT)), revents: 0))
        }
        return fds
    }

    /// When the next call times out, or the listener is listened to again.
    public var nextDeadline: Double? {
        var times = connections.values.flatMap { $0.calls.values.map(\.deadline) }
        if listener != nil, acceptPausedUntil > now() { times.append(acceptPausedUntil) }
        return times.min()
    }

    /// `fd`, one of `watched`, is ready.
    public func ready(_ fd: Int32, _ revents: Int16) {
        if let listener, fd == listener.fd {
            acceptConnections()
            return
        }
        guard let c = connections.values.first(where: { $0.fd == fd }) else { return }
        if revents & Int16(POLLOUT) != 0 { flush(c) }
        if revents & Int16(POLLIN | POLLHUP | POLLERR) != 0, connections[c.id] != nil { read(c) }
    }

    /// Tell every call that is past its deadline.
    public func expire() {
        let t = now()
        for id in connections.keys.sorted() {
            guard let c = connections[id] else { continue }
            for serial in c.calls.keys.sorted() {
                guard let call = c.calls[serial], call.deadline <= t else { continue }
                c.calls[serial] = nil
                call.done(.timedOut)
            }
        }
    }

    private func acceptConnections() {
        guard let listener else { return }
        while true {
            let c: OwnedFD
            do { c = try UnixSocket.accept(listener.fd) } catch {
                switch error.errno {
                case ECONNABORTED, EPROTO: continue
                case EMFILE, ENFILE, ENOBUFS, ENOMEM:
                    // The listener stays readable: polling it again would spin.
                    say("out of descriptors; not taking connections for a while")
                    acceptPausedUntil = now() + 0.1
                    return
                default: return
                }
            }
            guard let creds = try? UnixSocket.peerCredentials(c.raw) else { continue }
            adopt(c.release(), credentials: creds)
        }
    }

    // MARK: - Reading

    private func read(_ c: Connection) {
        let r: UnixSocket.Received
        do {
            r = try UnixSocket.receive(c.fd, capacity: 64 * 1024, maxDescriptors: UnixSocket.maxDescriptors,
                                       detectOversize: false)
        } catch {
            if error.errno == EAGAIN || error.errno == EWOULDBLOCK || error.errno == EINTR { return }
            return close(c.id, "read: \(error)")
        }
        // Owned first, so that every way out closes them.
        c.descriptors += r.descriptors
        if r.peerClosed { return close(c.id) }
        if r.truncated { return close(c.id, "descriptors cut short") }
        if !r.descriptors.isEmpty, !c.descriptorsAgreed {
            return close(c.id, "descriptors that weren't agreed")
        }
        if c.descriptors.count > limits.maxDescriptors {
            return close(c.id, "\(c.descriptors.count) descriptors unclaimed")
        }
        if var sasl = c.sasl {
            let (reply, outcome) = sasl.feed(r.bytes)
            c.sasl = sasl
            if !reply.isEmpty { queue(c, reply) }
            switch outcome {
            case .more: return
            case .refused(let why): return close(c.id, why)
            case .begun(let rest):
                c.sasl = nil
                c.descriptorsAgreed = sasl.agreedUnixFDs
                c.input = rest
            }
        } else {
            c.input += r.bytes
        }
        frames(c)
    }

    private func frames(_ c: Connection) {
        defer {
            if connections[c.id] != nil, c.inputStart > 0 {
                c.input.removeFirst(c.inputStart)
                c.inputStart = 0
            }
        }
        while connections[c.id] != nil {
            let available = c.input[c.inputStart...]
            let total: Int
            do throws(DBusError) {
                guard let t = try Message.frameLength(available, limits: wireLimits) else { return }
                total = t
            } catch {
                return close(c.id, "a message that can't be taken (\(error))")
            }
            guard available.count >= total else { return }
            let frame = Array(available.prefix(total))
            c.inputStart += total
            let m: Message
            do throws(DBusError) {
                m = try Message(bytes: frame, availableDescriptors: c.descriptors.count, limits: wireLimits)
            } catch {
                return close(c.id, "a message that does not parse (\(error))")
            }
            // This message's own descriptors: nothing is forwarded, so they
            // are closed now, and its `h` values name nothing.
            let count = Int(m.unixFDs)
            for d in c.descriptors.prefix(count) { Glibc.close(d) }
            c.descriptors.removeFirst(count)
            route(c, m)
        }
    }

    // MARK: - Routing: to the driver, to the bridge, or back to the sender

    private func route(_ c: Connection, _ incoming: Message) {
        var m = incoming
        // The sender is who the bridge says, never who the message says.
        m.sender = c.driver.unique
        let quiet = m.flags.contains(.noReplyExpected)
        guard c.driver.greeted || (m.type == .methodCall && m.destination == Driver.name
                                   && m.member == Array("Hello".utf8)) else {
            return close(c.id, "a message before Hello")
        }
        let toSelf = m.destination.map { c.driver.owns($0) } ?? false
        switch m.type {
        case .methodCall:
            if m.destination == Driver.name {
                let wasGreeted = c.driver.greeted
                let answers = Driver.answer(m, peer: &c.driver, bridge: Self.bridgeName, guid: guid,
                                            bridgeUID: uid, bridgePID: pid, services: serviceNameList)
                for a in answers { send(a, on: c) }
                if !wasGreeted && c.driver.greeted { onGreeted(c.id) }
            } else if toSelf {
                queueEncoded(c, m)
            } else if let service = m.destination.flatMap({ serviceNames[$0] }) ?? servicing(m) {
                dispatch(m, to: service, from: c)
            } else if !quiet {
                let (name, text) = m.destination == Self.bridgeName
                    ? (Driver.Error.unknownObject, "the bridge exports no objects")
                    : (Driver.Error.serviceUnknown,
                       "\(String(decoding: m.destination ?? [], as: UTF8.self)) is not here: the bridge connects applications to the desktop, not to each other")
                send(Driver.error(to: m, c.driver, name, text), on: c, from: Driver.name)
            }
        case .methodReturn, .error:
            if m.destination == Self.bridgeName, let serial = m.replySerial,
               let call = c.calls.removeValue(forKey: serial) {
                if m.type == .error {
                    call.done(.error(String(decoding: m.errorName ?? [], as: UTF8.self), m))
                } else {
                    call.done(.reply(m))
                }
            } else if m.destination == Self.bridgeName {
                // An answer to a call that timed out: the application has
                // woken up.
                onLateReply(c.id)
            } else if toSelf {
                queueEncoded(c, m)
            }
        case .signal:
            if m.destination == nil || m.destination == Self.bridgeName {
                onSignal(c.id, m)
            } else if toSelf {
                queueEncoded(c, m)
            }
        default:
            break   // a type of a later version: read, and ignored
        }
    }

    /// The service with the object a call to the bridge's own unique name is
    /// for (`BusService.paths`), if any.
    private func servicing(_ m: Message) -> BusService? {
        guard m.destination == Self.bridgeName, let path = m.path else { return nil }
        return services.first { service in
            service.paths.contains { path == $0 || path.starts(with: $0 + [UInt8(ascii: "/")]) }
        }
    }

    /// A call for a service: answered through `respond`, which is spent
    /// after one use and ignored if the connection is gone by then.
    private func dispatch(_ call: Message, to service: BusService, from c: Connection) {
        let id = c.id
        let quiet = call.flags.contains(.noReplyExpected)
        var spent = false
        service.handle(call, from: id) { [weak self] reply in
            guard !spent else { return }
            spent = true
            guard !quiet, let self, let c = self.connections[id] else { return }
            var m: Message
            switch reply {
            case .reply(let body):
                m = Message(type: .methodReturn, serial: 1, replySerial: call.serial, body: body)
            case .error(let name, let text):
                m = Message(type: .error, serial: 1, errorName: name, replySerial: call.serial,
                            body: [.string(Array(text.utf8))])
            }
            self.send(m, on: c, from: Self.bridgeName)
        }
    }

    // MARK: - Writing

    /// Send `m`, numbered by this connection, from the bridge, to `id`.
    /// False when the connection has gone or the message can't be written.
    @discardableResult
    public func send(_ m: Message, to id: ConnectionID) -> Bool {
        guard let c = connections[id] else { return false }
        return send(m, on: c, from: m.sender ?? Self.bridgeName)
    }

    /// Call a method of the application on `id`; `done` is told how it
    /// ended, once, and never from inside this call. False when the call
    /// can't be made: `done` is then never told.
    @discardableResult
    public func call(_ m: Message, on id: ConnectionID, timeout: Double,
                     _ done: @escaping (CallResult) -> Void) -> Bool {
        guard let c = connections[id], c.driver.greeted, c.calls.count < limits.maxPendingCalls else { return false }
        var call = m
        call.flags.remove(.noReplyExpected)
        call.serial = c.nextSerial()
        call.sender = Self.bridgeName
        call.destination = c.driver.unique
        guard let bytes = try? call.encoded() else { return false }
        // Queued first: a queue that overflows ends the connection, and the
        // call is then not made rather than told `.closed` from in here.
        queue(c, bytes)
        guard connections[id] != nil else { return false }
        c.calls[call.serial] = (now() + timeout, done)
        return true
    }

    @discardableResult
    private func send(_ m: Message, on c: Connection, from sender: [UInt8]? = nil) -> Bool {
        var out = m
        out.serial = c.nextSerial()
        out.sender = sender ?? m.sender ?? Self.bridgeName
        out.destination = c.driver.unique
        guard let bytes = try? out.encoded() else {
            say("a message to \(String(decoding: c.driver.unique, as: UTF8.self)) that can't be written")
            return false
        }
        queue(c, bytes)
        return true
    }

    /// A message sent to the connection's own name: back to it, as it was.
    private func queueEncoded(_ c: Connection, _ m: Message) {
        guard let bytes = try? m.encoded() else { return }
        queue(c, bytes)
    }

    private func queue(_ c: Connection, _ bytes: [UInt8]) {
        c.output.append(bytes)
        c.queued += bytes.count
        if c.queued > limits.maxQueued { return close(c.id, "stopped reading (\(c.queued) bytes queued)") }
        flush(c)
    }

    private func flush(_ c: Connection) {
        while let head = c.output.first {
            let rest = Array(head[c.outputOffset...])
            let n: Int
            do { n = try UnixSocket.send(c.fd, rest) } catch {
                if error.errno == EAGAIN || error.errno == EWOULDBLOCK || error.errno == EINTR { return }
                return close(c.id, "write: \(error)")
            }
            // A count is what was sent; the rest waits for room.
            c.queued -= n
            if n < rest.count {
                c.outputOffset += n
                return
            }
            c.output.removeFirst()
            c.outputOffset = 0
        }
    }
}

func monotonicSeconds() -> Double {
    var ts = timespec()
    _ = unsafe clock_gettime(CLOCK_MONOTONIC, &ts)
    return Double(ts.tv_sec) + Double(ts.tv_nsec) / 1e9
}
