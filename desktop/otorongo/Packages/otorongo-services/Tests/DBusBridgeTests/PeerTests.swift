// SPDX-License-Identifier: BSD-2-Clause
//
// The bridge as an application's session bus (PHASE4 S6.2): authentication,
// the driver, strangers, and what a hostile peer can do to it.

import Testing
import DBusWire
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

/// A bridge with nothing to publish to, and a clock of the test's.
struct Rig {
    let clock = Clock()
    let server: DBusServer
    let bridge: DBusBridge
    let recorder = Recorder()

    init(limits: DBusServerLimits = DBusServerLimits()) throws {
        server = try makeServer(clock, limits: limits)
        bridge = DBusBridge(server: server, publisher: recorder)
    }

    /// A few rounds of the bridge and the apps: all that has been sent is
    /// served, with nothing waited for.
    func settle(_ apps: FakeApp...) {
        for _ in 0..<6 {
            bridge.turn(waitingAtMost: 0)
            for case let g as ServesCalls in apps { g.serve() }
        }
    }

    /// Turn until the bridge has seen a hang-up. Not at once: a process
    /// another test forks holds a copy of every descriptor until it execs,
    /// and the end of the connection is seen only when that copy goes. The
    /// wait is for the event, bounded, never for a time.
    func settleUntilHungUp(_ gone: () -> Bool) {
        for _ in 0..<20 where !gone() { bridge.turn(waitingAtMost: 20) }
    }

    func app(pid: Int32? = getpid()) throws -> FakeApp {
        let a = try FakeApp(server, pid: pid)
        a.connect { settle() }
        return a
    }
}

struct SASLTests {
    let guid = Array("0123456789abcdef0123456789abcdef".utf8)

    private func run(_ s: inout SASLServer, _ text: String) -> (String, SASLServer.Outcome) {
        let (reply, outcome) = s.feed(Array(text.utf8))
        return (String(decoding: reply, as: UTF8.self), outcome)
    }

    @Test func externalForTheSocketsUidIsAccepted() {
        var s = SASLServer(uid: 1001, guid: guid)
        let (reply, outcome) = run(&s, "\0AUTH EXTERNAL \(hex("1001"))\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\nlB")
        #expect(reply == "OK 0123456789abcdef0123456789abcdef\r\nAGREE_UNIX_FD\r\n")
        #expect(outcome == .begun(rest: Array("lB".utf8)), "what follows BEGIN is the message stream")
        #expect(s.agreedUnixFDs)
    }

    /// A client may send its first messages in the same write as BEGIN:
    /// those bytes are the stream's, not the conversation's, and don't count
    /// against its bound.
    @Test func messagesSentWithBeginAreNotCountedAsTalk() {
        var s = SASLServer(uid: 5, guid: guid)
        let stream = [UInt8](repeating: 0x6C, count: 4096)
        let (_, outcome) = s.feed([0] + Array("AUTH EXTERNAL \(hex("5"))\r\nBEGIN\r\n".utf8) + stream)
        #expect(outcome == .begun(rest: stream))
    }

    @Test func externalWithItsDataLaterOrNone() {
        var s = SASLServer(uid: 7, guid: guid)
        #expect(run(&s, "\0AUTH EXTERNAL\r\n").0 == "DATA\r\n")
        #expect(run(&s, "DATA\r\n").0.hasPrefix("OK "), "no data: the uid the socket proved")
        #expect(run(&s, "BEGIN\r\n").1 == .begun(rest: []))
        #expect(!s.agreedUnixFDs)
    }

    @Test func anotherUidOrMechanismIsRejected() {
        var s = SASLServer(uid: 1001, guid: guid)
        #expect(run(&s, "\0AUTH EXTERNAL \(hex("0"))\r\n").0 == "REJECTED EXTERNAL\r\n")
        #expect(run(&s, "AUTH DBUS_COOKIE_SHA1 \(hex("1001"))\r\n").0 == "REJECTED EXTERNAL\r\n")
        #expect(run(&s, "AUTH ANONYMOUS\r\n").0 == "REJECTED EXTERNAL\r\n")
        #expect(run(&s, "AUTH\r\n").0 == "REJECTED EXTERNAL\r\n")
        #expect(run(&s, "AUTH EXTERNAL zz\r\n").0 == "REJECTED EXTERNAL\r\n")
        #expect(run(&s, "NEGOTIATE_UNIX_FD\r\n").0.hasPrefix("ERROR"), "not before OK")
        if case .refused = run(&s, "BEGIN\r\n").1 {} else { Issue.record("BEGIN unauthenticated must end it") }
    }

    @Test func noCredentialsByteOrTooMuchTalkIsRefused() {
        var s = SASLServer(uid: 1, guid: guid)
        if case .refused = run(&s, "AUTH EXTERNAL 31\r\n").1 {} else { Issue.record("no NUL") }
        var t = SASLServer(uid: 1, guid: guid)
        // No newline ever: the buffer is bounded all the same.
        if case .refused = t.feed([0] + [UInt8](repeating: 0x41, count: 4096)).outcome {} else {
            Issue.record("an endless line")
        }
        var u = SASLServer(uid: 1, guid: guid)
        var last = SASLServer.Outcome.more
        for _ in 0..<40 { last = u.feed(Array("\0AUTH\r\n".utf8.dropFirst(0))).outcome; if last != .more { break } }
        if case .refused = last {} else { Issue.record("endless retries") }
    }
}

struct PeerTests {
    @Test func aConnectionAuthenticatesOverTheSocket() throws {
        let rig = try Rig()
        let app = try FakeApp(rig.server)
        app.write([0] + ascii("AUTH EXTERNAL \(hex(String(geteuid())))\r\n"))
        rig.settle()
        #expect(app.lines() == ["OK " + String(decoding: rig.server.guid, as: UTF8.self)])
        let wrong = try FakeApp(rig.server)
        wrong.write([0] + ascii("AUTH EXTERNAL \(hex(String(geteuid() &+ 1)))\r\n"))
        rig.settle()
        #expect(wrong.lines() == ["REJECTED EXTERNAL"])
    }

    @Test func anotherUsersConnectionIsClosedAtOnce() throws {
        let rig = try Rig()
        let app = try FakeApp(rig.server, uid: geteuid() &+ 1)
        #expect(app.id == nil)
        app.read()
        #expect(app.dropped)
        #expect(rig.server.connectionCount == 0)
    }

    @Test func helloGivesAUniqueNameAndNamesAreGranted() throws {
        let rig = try Rig()
        let a = try rig.app(), b = try rig.app()
        #expect(a.unique == ascii(":1.1") && b.unique == ascii(":1.2"))

        let s = a.callDriver("RequestName", [.string(ascii("org.example.Editor")), .uint32(4)])
        rig.settle()
        #expect(a.reply(to: s)?.body == [.uint32(1)])
        #expect(a.inbox.contains { $0.member == ascii("NameAcquired") && $0.body == [.string(ascii("org.example.Editor"))] })
        // The second copy is granted it too: neither sees the other.
        let t = b.callDriver("RequestName", [.string(ascii("org.example.Editor")), .uint32(4)])
        let o = b.callDriver("GetNameOwner", [.string(ascii(":1.1"))])
        let l = b.callDriver("ListNames")
        rig.settle()
        #expect(b.reply(to: t)?.body == [.uint32(1)])
        #expect(b.reply(to: o)?.errorName == ascii(Driver.Error.nameHasNoOwner))
        #expect(b.reply(to: l)?.body == [.array(.string, ["org.freedesktop.DBus", ":1.0", ":1.2", "org.example.Editor"]
            .map { .string(ascii($0)) })], "its own names, the driver's and the bridge's: nobody else's")

        let owner = a.callDriver("GetNameOwner", [.string(ascii("org.example.Editor"))])
        let bridge = a.callDriver("NameHasOwner", [.string(DBusServer.bridgeName)])
        let release = a.callDriver("ReleaseName", [.string(ascii("org.example.Editor"))])
        let gone = a.callDriver("NameHasOwner", [.string(ascii("org.example.Editor"))])
        rig.settle()
        #expect(a.reply(to: owner)?.body == [.string(ascii(":1.1"))])
        #expect(a.reply(to: bridge)?.body == [.boolean(true)], "the bridge, which calls it, has an owner")
        #expect(a.reply(to: release)?.body == [.uint32(1)])
        #expect(a.reply(to: gone)?.body == [.boolean(false)])
    }

    @Test func theDriverAnswersTheRestSensibly() throws {
        let rig = try Rig()
        let a = try rig.app()
        let names = a.callDriver("ListNames")
        let id = a.callDriver("GetId")
        let add = a.callDriver("AddMatch", [.string(ascii("type='signal',interface='org.gtk.Menus'"))])
        let remove = a.callDriver("RemoveMatch", [.string(ascii("type='signal',interface='org.gtk.Menus'"))])
        let again = a.callDriver("RemoveMatch", [.string(ascii("type='signal',interface='org.gtk.Menus'"))])
        let start = a.callDriver("StartServiceByName", [.string(ascii("org.freedesktop.portal.Desktop")), .uint32(0)])
        let ping = a.callDriver("Ping", interface: "org.freedesktop.DBus.Peer")
        let monitor = a.callDriver("BecomeMonitor", [.array(.string, []), .uint32(0)],
                                   interface: "org.freedesktop.DBus.Monitoring")
        let uid = a.callDriver("GetConnectionUnixUser", [.string(a.unique)])
        let quiet = a.callDriver("GetId", flags: .noReplyExpected)
        rig.settle()
        #expect(a.reply(to: names)?.body == [.array(.string, [.string(Driver.name), .string(DBusServer.bridgeName),
                                                               .string(a.unique)])])
        #expect(a.reply(to: id)?.body == [.string(rig.server.guid)])
        #expect(a.reply(to: add)?.type == .methodReturn)
        #expect(a.reply(to: remove)?.type == .methodReturn)
        #expect(a.reply(to: again)?.errorName == ascii(Driver.Error.matchRuleNotFound))
        #expect(a.reply(to: start)?.errorName == ascii(Driver.Error.serviceUnknown), "nothing is started by name")
        #expect(a.reply(to: ping)?.type == .methodReturn)
        #expect(a.reply(to: monitor)?.errorName == ascii(Driver.Error.accessDenied))
        #expect(a.reply(to: uid)?.body == [.uint32(geteuid())])
        #expect(a.reply(to: quiet) == nil)
    }

    @Test func everyOtherNameIsUnknownAtOnce() throws {
        let rig = try Rig()
        let a = try rig.app()
        let portal = a.nextSerial()
        a.send(Message(type: .methodCall, serial: portal, path: "/org/freedesktop/portal/desktop",
                       interface: "org.freedesktop.portal.Settings", member: "ReadAll",
                       destination: "org.freedesktop.portal.Desktop", body: [.array(.string, [])]))
        let other = a.nextSerial()
        a.send(Message(type: .methodCall, serial: other, path: "/", member: "Anything", destination: ":1.99"))
        let bridge = a.nextSerial()
        a.send(Message(type: .methodCall, serial: bridge, path: "/", member: "Anything", destination: ":1.0"))
        let quiet = a.nextSerial()
        a.send(Message(type: .methodCall, serial: quiet, flags: .noReplyExpected, path: "/", member: "Anything",
                       destination: "org.example.Elsewhere"))
        rig.settle()
        let p = a.reply(to: portal)
        #expect(p?.errorName == ascii(Driver.Error.serviceUnknown))
        #expect(p?.sender == Driver.name)
        #expect(a.reply(to: other)?.errorName == ascii(Driver.Error.serviceUnknown))
        #expect(a.reply(to: bridge)?.errorName == ascii(Driver.Error.unknownObject))
        #expect(a.reply(to: quiet) == nil)
    }

    @Test func aCallToItsOwnNameComesBackToIt() throws {
        let rig = try Rig()
        let a = try rig.app()
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: "/org/example", member: "Raise",
                       destination: String(decoding: a.unique, as: UTF8.self)))
        rig.settle()
        a.receive()
        #expect(a.inbox.contains { $0.serial == s && $0.member == ascii("Raise") && $0.sender == a.unique })
    }

    @Test func aMessageBeforeHelloEndsTheConnection() throws {
        let rig = try Rig()
        let a = try FakeApp(rig.server)
        a.write([0] + ascii("AUTH EXTERNAL\r\nDATA\r\nBEGIN\r\n"))
        a.callDriver("ListNames")
        rig.settle()
        a.read()
        #expect(a.dropped)
    }

    // MARK: hostile peers

    @Test func garbageAfterAuthenticationEndsOnlyThatConnection() throws {
        let rig = try Rig()
        let good = try rig.app(), bad = try rig.app()
        bad.write(Array(repeating: 0x58, count: 64))
        rig.settle()
        bad.read()
        #expect(bad.dropped)
        let s = good.callDriver("GetId")
        rig.settle()
        #expect(good.reply(to: s) != nil, "the others go on")
    }

    @Test func anOversizeMessageIsRefusedFromItsHeader() throws {
        var limits = DBusServerLimits()
        limits.maxMessage = 4096
        let rig = try Rig(limits: limits)
        let a = try rig.app()
        // Only the 16-byte prefix: a body of 1 MiB is declared, none sent.
        var prefix: [UInt8] = [UInt8(ascii: "l"), 1, 0, 1]
        prefix += [0, 0, 0x10, 0] + [9, 0, 0, 0] + [0, 0, 0, 0]
        a.write(prefix)
        rig.settle()
        a.read()
        #expect(a.dropped, "no room was made for it")
    }

    @Test func aPeerThatClosesMidMessageIsForgottenAndItsCallsEnd() throws {
        let rig = try Rig()
        let gtk = try FakeGtk(rig.server)
        gtk.connect { rig.settle() }
        var outcome: CallResult?
        let id = try #require(gtk.id)
        rig.server.call(Message(type: .methodCall, serial: 1, path: "/app", interface: "org.gtk.Actions",
                                member: "DescribeAll"), on: id, timeout: 2) { outcome = $0 }
        let whole = try Message(type: .methodCall, serial: 50, path: "/", member: "X",
                                destination: "org.freedesktop.DBus").encoded()
        gtk.write(Array(whole.prefix(whole.count / 2)))
        rig.settle()
        gtk.hangUp()
        rig.settleUntilHungUp { rig.server.connectionCount == 0 }
        #expect(rig.server.connectionCount == 0)
        if case .closed? = outcome {} else { Issue.record("the call ends with the connection: \(String(describing: outcome))") }
    }

    @Test func aPeerThatStopsReadingIsDroppedNotWaitedFor() throws {
        var limits = DBusServerLimits()
        limits.maxQueued = 4096
        let rig = try Rig(limits: limits)
        let slow = try rig.app(), other = try rig.app()
        // Its replies pile up in the socket and then in the bridge's queue;
        // it never reads them.
        var rounds = 0
        while rig.server.uniqueName(of: slow.id!) != nil && rounds < 400 {
            for _ in 0..<64 { slow.callDriver("Introspect", interface: "org.freedesktop.DBus.Introspectable") }
            rig.bridge.turn(waitingAtMost: 0)
            rounds += 1
        }
        #expect(rig.server.uniqueName(of: slow.id!) == nil, "dropped after \(rounds) rounds")
        let s = other.callDriver("GetId")
        rig.settle()
        #expect(other.reply(to: s) != nil)
    }

    @Test func tooManyConnectionsAreRefused() throws {
        var limits = DBusServerLimits()
        limits.maxConnections = 2
        let rig = try Rig(limits: limits)
        let a = try FakeApp(rig.server), b = try FakeApp(rig.server), c = try FakeApp(rig.server)
        #expect(a.id != nil && b.id != nil && c.id == nil)
        c.read()
        #expect(c.dropped)
    }

    // MARK: descriptors

    private func pipeEnds() throws -> (read: Int32, write: Int32) {
        var p: [Int32] = [-1, -1]
        guard unsafe pipe(&p) == 0 else { throw SystemError.last("pipe") }
        _ = fcntl(p[0], F_SETFL, fcntl(p[0], F_GETFL, 0) | O_NONBLOCK)
        return (p[0], p[1])
    }

    /// Whether every copy of the pipe's write end is closed. Waited for, with
    /// a bound: a process another test forks holds copies until it execs.
    private func writersGone(_ r: Int32) -> Bool {
        var p = pollfd(fd: r, events: Int16(POLLIN), revents: 0)
        guard unsafe poll(&p, 1, 900) > 0 else { return false }
        var b: UInt8 = 0
        return unsafe read(r, &b, 1) == 0
    }

    @Test func aMessagesDescriptorsAreClosedOnceItIsRead() throws {
        let rig = try Rig()
        let a = try rig.app()
        let p = try pipeEnds()
        defer { close(p.read) }
        let s = a.nextSerial()
        let m = Message(type: .methodCall, serial: s, path: "/", member: "Take",
                        destination: "org.example.Elsewhere", unixFDs: 1, body: [.unixFD(0)])
        a.send(m, descriptors: [p.write])
        close(p.write)
        rig.settle()
        #expect(a.reply(to: s)?.errorName == ascii(Driver.Error.serviceUnknown))
        #expect(writersGone(p.read), "the bridge kept no copy")
    }

    @Test func descriptorsThatDidntArriveOrWerentAgreedEndTheConnection() throws {
        let rig = try Rig()
        let a = try rig.app()
        a.send(Message(type: .methodCall, serial: a.nextSerial(), path: "/", member: "Take",
                       destination: "org.example.Elsewhere", unixFDs: 1, body: [.unixFD(0)]))
        rig.settle()
        a.read()
        #expect(a.dropped, "declared, and never sent")

        // Without NEGOTIATE_UNIX_FD, none may come.
        let b = try FakeApp(rig.server)
        let p = try pipeEnds()
        defer { close(p.read) }
        b.write([0] + ascii("AUTH EXTERNAL\r\nDATA\r\nBEGIN\r\n"))
        rig.settle()
        b.write([0], descriptors: [p.write])
        close(p.write)
        rig.settle()
        b.read()
        #expect(b.dropped)
        #expect(writersGone(p.read))
    }

    @Test func descriptorsPastTheLimitEndTheConnectionAndAreClosed() throws {
        var limits = DBusServerLimits()
        limits.maxDescriptors = 2
        let rig = try Rig(limits: limits)
        let a = try rig.app()
        let p = try pipeEnds()
        defer { close(p.read) }
        // Descriptors with no message to claim them, past the limit.
        a.write([0x6C], descriptors: [p.write, p.write, p.write])
        close(p.write)
        rig.settle()
        a.read()
        #expect(a.dropped)
        #expect(writersGone(p.read))
    }
}
