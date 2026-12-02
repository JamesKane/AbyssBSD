// SPDX-License-Identifier: BSD-2-Clause
//
// bootstrapd, run as the real executable with a control connection, as
// loginwindow runs it (PHASE3 P3.7). Serialized: the runtime directory is an
// environment variable, the whole process's.

import Foundation
import Testing
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) @testable import BootstrapCore
@_spi(Otorongo) import DBusBridgeCore

#if canImport(Glibc)
import Glibc
#endif

/// A bootstrapd in a private runtime directory, with our end of its control
/// connection.
private final class Harness {
    let dir: String
    let control: Int32
    var daemon: Spawn.Child?

    init(_ options: [String] = []) throws {
        var template = Array("\(scratchBase)/oto-bs-XXXXXX".utf8CString)
        guard let d = template.withUnsafeMutableBufferPointer({ mkdtemp($0.baseAddress!).map { String(cString: $0) } })
        else { throw SystemError.last("mkdtemp") }
        dir = d
        setenv("OTO_RUNTIME_DIR", dir, 1)
        unsetenv(Bootstrap.grantVariable)
        let (ours, theirs) = try IPC.socketPair()
        control = ours
        defer { close(theirs) }
        daemon = try Spawn.supervised([Harness.executable("bootstrapd"), "--socket", Bootstrap.socketPath,
                                       "--control-fd", "3"] + options, passing: [theirs])
        try waitUntil { Bootstrap.isRunning() }
    }

    deinit {
        if let d = daemon.take() { try? d.signal(SIGTERM); _ = try? d.reap() }
        close(control)
        if let d = opendir(dir) {
            while let e = readdir(d) {
                let name = withUnsafeBytes(of: e.pointee.d_name) { String(cString: $0.baseAddress!.assumingMemoryBound(to: CChar.self)) }
                if name != "." && name != ".." { unlink(dir + "/" + name) }
            }
            closedir(d)
        }
        rmdir(dir)
        unsetenv("OTO_RUNTIME_DIR")
    }

    var daemonPid: Int32 { daemon?.pid ?? -1 }
    var daemonFD: Int32 { daemon?.descriptor ?? -1 }

    /// Grant `name` to a new connection; returns the end a service would get.
    func grant(_ name: String) throws -> Int32 {
        let (forDaemon, forService) = try IPC.socketPair()
        defer { close(forDaemon) }
        var m = Msg()
        m.set("method", "grant")
        m.set("name", name)
        m.set("connection", fd: forDaemon)
        try IPC.send(m, on: control)
        return forService
    }

    /// `declare` or `withdraw`, as loginwindow says them.
    func tell(_ method: String, _ name: String) throws {
        var m = Msg()
        m.set("method", method)
        m.set("name", name)
        try IPC.send(m, on: control)
    }

    /// The name bootstrapd next asks to have started, if it does within `ms`.
    func asked(within ms: Int32 = 900) -> String? {
        guard readable(control, within: ms), var m = try? IPC.receive(on: control) else { return nil }
        m.closeFDs()
        return m.string("method") == "start" ? m.string("name") : nil
    }

    /// Check in as the service loginwindow starts for `name`.
    func checkIn(_ name: String) throws -> Bootstrap.Registration {
        setenv(Bootstrap.grantVariable, String(try grant(name)), 1)
        return try Bootstrap.checkIn(name)
    }

    static func executable(_ name: String) -> String {
        let me = (try? Platform.selfExecutable()) ?? ""
        return URL(fileURLWithPath: me).deletingLastPathComponent().appendingPathComponent(name).path
    }
}

/// Poll `condition` for up to 0.9 s.
private func waitUntil(_ condition: () -> Bool) throws {
    let deadline = now() + 0.9
    while !condition() {
        guard now() < deadline else { throw SystemError("waiting", errno: ETIMEDOUT) }
        var p = pollfd(fd: -1, events: 0, revents: 0)
        _ = poll(&p, 0, 2)
    }
}

private func now() -> Double {
    var ts = timespec()
    clock_gettime(CLOCK_MONOTONIC, &ts)
    return Double(ts.tv_sec) + Double(ts.tv_nsec) / 1e9
}

/// Whether the other end of `fd` has gone, within `ms`.
private func ended(_ fd: Int32, within ms: Int32 = 900) -> Bool {
    var byte: UInt8 = 0
    return readable(fd, within: ms) && recv(fd, &byte, 1, 0) == 0
}

private func text(_ s: String) -> Msg {
    var m = Msg()
    m.set("text", s)
    return m
}

/// The next connection `r` is given, waiting for it.
private func next(_ r: Bootstrap.Registration) throws -> Bootstrap.Accepted {
    try #require(readable(r.fd), "a connection arrives")
    return try #require(try r.accept())
}

/// Whether `fd` becomes readable within `ms`.
private func readable(_ fd: Int32, within ms: Int32 = 900) -> Bool {
    var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
    return poll(&p, 1, ms) > 0
}

@Suite(.serialized) struct BootstrapdTests {
    @Test func aProcessMayClaimOnlyItsOwnPerProcessName() throws {
        let h = try Harness()
        let mine = "menus.test.\(getpid())"
        let r = try Bootstrap.checkIn(mine)
        #expect(r.viaBootstrap)
        #expect(Bootstrap.list(prefix: "menus.") == [mine])

        #expect(throws: IPCError.self) { try Bootstrap.checkIn("menus.test.1") }      // another pid's
        #expect(throws: IPCError.self) { try Bootstrap.checkIn("com.otorongo.pbs") }  // a system name
        #expect(throws: IPCError.self) { try Bootstrap.checkIn(mine) }                // taken

        r.invalidate()
        try waitUntil { Bootstrap.list(prefix: "menus.").isEmpty }
        withExtendedLifetime(h) {}
    }

    @Test func aSystemNameNeedsTheConnectionLoginwindowGranted() throws {
        let h = try Harness()
        let granted = try h.grant("com.otorongo.test")
        setenv(Bootstrap.grantVariable, String(granted), 1)
        let r = try Bootstrap.checkIn("com.otorongo.test")
        #expect(r.viaBootstrap)
        #expect(getenv(Bootstrap.grantVariable) == nil, "the grant is not inherited")

        // A grant is for one name only.
        let other = try h.grant("com.otorongo.other")
        setenv(Bootstrap.grantVariable, String(other), 1)
        #expect(throws: IPCError.self) { try Bootstrap.checkIn("com.otorongo.wrong") }
        #expect(Bootstrap.list(prefix: "com.otorongo.") == ["com.otorongo.test"])
        withExtendedLifetime((h, r)) {}
    }

    /// The service learns who its client is from bootstrapd, which read it
    /// from the client's own connection: the client's pid, not bootstrapd's.
    @Test func theServiceSeesTheClientsCredentialsNotBootstrapds() throws {
        let h = try Harness()
        let name = "menus.test.\(getpid())"
        let r = try Bootstrap.checkIn(name)
        let client = try Spawn.supervised([Harness.executable("otomenu"), "describe", name])
        #expect(readable(r.fd), "a connection arrives")
        let a = try #require(try r.accept())
        close(a.fd)   // the client is told nothing and gives up
        #expect(a.credentials.pid == client.pid)
        #expect(a.credentials.pid != h.daemonPid)
        #expect(a.credentials.uid == geteuid())
        _ = try client.reap()
        withExtendedLifetime(r) {}
    }

    @Test func lookingUpANameNobodyHoldsFails() throws {
        let h = try Harness()
        #expect(throws: IPCError.self) { _ = try Bootstrap.lookUp("menus.nobody.1") }
        withExtendedLifetime(h) {}
    }

    // MARK: Services on their way (PHASE4 S4.4)

    @Test func aDeclaredServiceIsAskedForOnceAndHearsWhatWasSentBeforeItCame() throws {
        let h = try Harness()
        let name = "com.otorongo.test"
        try h.tell("declare", name)
        // Answered at once, with nobody to take it.
        let first = try Bootstrap.lookUp(name)
        try IPC.send(text("early"), on: first.raw)
        #expect(h.asked() == name)
        let second = try Bootstrap.lookUp(name)
        #expect(!readable(h.control, within: 20), "it is asked for once")
        #expect(Bootstrap.list(prefix: "com.") == [], "nobody holds it yet")

        let r = try h.checkIn(name)
        let a = try next(r)
        defer { close(a.fd) }
        #expect(a.credentials.pid == getpid())
        var m = try IPC.receive(on: a.fd)
        m.closeFDs()
        #expect(m.string("text") == "early")
        try IPC.send(text("late"), on: a.fd)
        var reply = try IPC.receive(on: first.raw)
        reply.closeFDs()
        #expect(reply.string("text") == "late")
        let b = try next(r)
        close(b.fd)
        #expect(ended(second.raw))

        // It goes: the next look-up asks for it again, whether or not
        // bootstrapd has seen it go.
        r.invalidate()
        let third = try Bootstrap.lookUp(name)
        #expect(h.asked() == name)
        _ = consume third
        withExtendedLifetime(h) {}
    }

    /// loginwindow's own services too, from the grant to the check-in: a
    /// program that looks one up while it starts is not turned away.
    @Test func aGrantedServiceCanBeLookedUpBeforeItChecksIn() throws {
        let h = try Harness()
        let granted = try h.grant("com.otorongo.test")
        try waitUntil { (try? Bootstrap.lookUp("com.otorongo.test")) != nil }
        let early = try Bootstrap.lookUp("com.otorongo.test")
        try IPC.send(text("early"), on: early.raw)
        #expect(!readable(h.control, within: 20), "it has been started already")
        setenv(Bootstrap.grantVariable, String(granted), 1)
        let r = try Bootstrap.checkIn("com.otorongo.test")
        // The first of the two is `waitUntil`'s, dropped by now.
        close(try next(r).fd)
        let a = try next(r)
        defer { close(a.fd) }
        var m = try IPC.receive(on: a.fd)
        m.closeFDs()
        #expect(m.string("text") == "early")
        withExtendedLifetime((h, r)) {}
    }

    @Test func whoWaitsForAServiceThatIsNotComingReadsTheEnd() throws {
        let h = try Harness()
        // It ends without checking in.
        let granted = try h.grant("com.otorongo.dies")
        try waitUntil { (try? Bootstrap.lookUp("com.otorongo.dies")) != nil }
        let first = try Bootstrap.lookUp("com.otorongo.dies")
        close(granted)
        #expect(ended(first.raw))
        #expect(throws: IPCError.self) { _ = try Bootstrap.lookUp("com.otorongo.dies") }

        // loginwindow gives it up.
        try h.tell("declare", "com.otorongo.gone")
        let second = try Bootstrap.lookUp("com.otorongo.gone")
        #expect(h.asked() == "com.otorongo.gone")
        try h.tell("withdraw", "com.otorongo.gone")
        #expect(ended(second.raw))
        #expect(throws: IPCError.self) { _ = try Bootstrap.lookUp("com.otorongo.gone") }
        withExtendedLifetime(h) {}
    }

    @Test func theWaitForAServiceRunsOutAndItCanBeAskedForAgain() throws {
        let h = try Harness(["--hold", "0.05"])
        try h.tell("declare", "com.otorongo.slow")
        for _ in 0 ..< 2 {
            let waiting = try Bootstrap.lookUp("com.otorongo.slow")
            #expect(h.asked() == "com.otorongo.slow")
            #expect(ended(waiting.raw))
        }
        withExtendedLifetime(h) {}
    }

    /// As many as are held for one name, and no more; and the service's
    /// check-in connection takes all of them.
    @Test func onlySoManyAreHeldAndAllOfThemArrive() throws {
        let h = try Harness()
        try h.tell("declare", "com.otorongo.test")
        var waiting: [Int32] = []
        defer { for fd in waiting { close(fd) } }
        for _ in 0 ..< 32 { waiting.append(try Bootstrap.lookUp("com.otorongo.test").release()) }
        #expect(throws: IPCError.self) { _ = try Bootstrap.lookUp("com.otorongo.test") }
        let r = try h.checkIn("com.otorongo.test")
        for _ in 0 ..< 32 { close(try next(r).fd) }
        for fd in waiting { #expect(ended(fd)) }
        withExtendedLifetime((h, r)) {}
    }

    /// The case S4.3 left open: a program listens, and another posts, before
    /// `notifyd` has started.
    @Test func whatIsSaidToNotifydBeforeItStartsIsHeard() throws {
        let h = try Harness()
        try h.tell("declare", NotifyWire.serviceName)
        let listener = try Bootstrap.lookUp(NotifyWire.serviceName)
        try IPC.send(try #require(NotifyWire.message("watch", name: "org.example.ping")), on: listener.raw)
        #expect(h.asked() == NotifyWire.serviceName)
        let poster = try Bootstrap.lookUp(NotifyWire.serviceName)
        let note = NotifyWire.Note(name: "org.example.ping", object: "early")
        try IPC.send(try #require(NotifyWire.message("post", note)), on: poster.raw)

        // The watch is read before the post: `notifyd` serves those it has
        // before it takes the next, and takes one at a time, in the order
        // they were held.
        let granted = try h.grant(NotifyWire.serviceName)
        let daemon = try Spawn.supervised([Harness.executable("notifyd")],
                                          environment: [Bootstrap.grantVariable: "3"], passing: [granted])
        close(granted)
        #expect(readable(listener.raw), "the listener hears of it")
        var heard = try IPC.receive(on: listener.raw)
        heard.closeFDs()
        #expect(NotifyWire.note(heard)?.object == "early")
        try daemon.signal(SIGTERM)
        _ = try daemon.reap()
        withExtendedLifetime(h) {}
    }

    @Test func bootstrapdEndsWithLoginwindow() throws {
        let h = try Harness()
        close(h.control)
        let fd = h.daemonFD
        #expect(fd >= 0)
        var p = pollfd(fd: fd, events: Spawn.Child.exitEvents, revents: 0)
        #expect(poll(&p, 1, 900) > 0, "bootstrapd exits when its control connection closes")
        var status: Int32 = -1
        if let d = h.daemon.take() { status = try d.reap() }
        #expect(status == 0)
        #expect(access(Bootstrap.socketPath, F_OK) != 0, "its socket is gone")
    }

    /// loginwindow ends bootstrapd with SIGTERM at log-out: it exits 0 and
    /// leaves no socket behind.
    @Test func sigtermEndsBootstrapdAndRemovesItsSocket() throws {
        let h = try Harness()
        #expect(access(Bootstrap.socketPath, F_OK) == 0)
        var status: Int32 = -1
        if let d = h.daemon.take() {
            try d.signal(SIGTERM)
            var p = pollfd(fd: d.descriptor, events: Spawn.Child.exitEvents, revents: 0)
            #expect(poll(&p, 1, 900) > 0, "bootstrapd exits on SIGTERM")
            status = try d.reap()
        }
        #expect(status == 0)
        #expect(access(Bootstrap.socketPath, F_OK) != 0, "its socket is gone")
    }

    // MARK: MenuWire end to end through bootstrapd, with `otomenu` as the client

    private final class App: MenuProvider {
        let menuModel = MenuBarModel(appName: "Converter", menus: [
            Menu("Edit", [.command(Command("edit.copy", "Copy", key: .cmd("c"), summary: "Copy."))]),
        ])
        var copies = 0
        func menuValidate(_ c: Command) -> Enablement { .enabled }
        func menuPerform(_ c: Command, arguments: [String: String]) -> CommandResult { copies += 1; return .ok(nil) }
    }

    @Test func otomenuRunsAVerbFoundThroughBootstrapd() throws {
        let h = try Harness()
        let app = App()
        let service = try MenuService(name: MenuWire.serviceName(app: "com.example.Converter", pid: getpid()),
                                      provider: app)
        let out = try IPC.socketPair(transport: .stream)
        defer { close(out.0) }
        let client = try Spawn.supervised([Harness.executable("otomenu"), "run", "converter", "edit.copy"],
                                          output: out.1)
        close(out.1)
        // Serve until the client has had its answer.
        let deadline = now() + 0.9
        while app.copies == 0 && now() < deadline {
            // Under bootstrapd the connection can arrive before its request:
            // watch it too, as an application does.
            let watched = [service.fd] + service.waitingConnections.map(\.fd)
            if watched.contains(where: { readable($0, within: 5) }) { service.serviceReadable() }
        }
        #expect(app.copies == 1)
        #expect(try client.reap() == 0)
        var buf = [UInt8](repeating: 0, count: 64)
        let n = read(out.0, &buf, buf.count)
        #expect(String(decoding: buf[0..<max(0, n)], as: UTF8.self) == "ok\n")
        withExtendedLifetime(h) {}
    }
}

/// What the daemon does at the edges of its descriptors: not spin when it
/// has none left, and not take more connections than it is told to. (In the
/// serialized suite: the harness sets an environment variable, the whole
/// process's.)
extension BootstrapdTests {
    @Test func connectionsPastTheLimitAreClosedNotKept() throws {
        let h = try Harness(["--max-clients", "5"])
        let first = try IPC.connect(path: Bootstrap.socketPath)
        let second = try IPC.connect(path: Bootstrap.socketPath)
        #expect(!ended(first.raw, within: 100), "within the limit it is kept")
        // Then more than there is room for, as many as can be told apart
        // from the probes the harness itself made: some are closed.
        var more: [Int32] = []
        defer { for fd in more { close(fd) } }
        for _ in 0..<12 { more.append(try IPC.connect(path: Bootstrap.socketPath).release()) }
        var closed = 0
        for fd in more where ended(fd, within: 50) { closed += 1 }
        #expect(closed >= 6, "\(closed) closed")
        #expect(!ended(first.raw, within: 10) && !ended(second.raw, within: 10), "those first made are kept")
        withExtendedLifetime(h) {}
    }

    /// An error of `accept` is one of three things: nothing more to take,
    /// one that went away (take the next), or no room (stop for a while:
    /// the listener stays readable, and polling it again spins).
    @Test func whatAnAcceptErrorMeansForTheLoop() {
        #expect(Bootstrapd.acceptDecision(errno: EAGAIN) == .done)
        #expect(Bootstrapd.acceptDecision(errno: ECONNABORTED) == .skip)
        #expect(Bootstrapd.acceptDecision(errno: EPROTO) == .skip)
        for full in [EMFILE, ENFILE, ENOBUFS, ENOMEM] {
            #expect(Bootstrapd.acceptDecision(errno: full) == .pause, "\(full)")
        }
        #expect(Bootstrapd.acceptDecision(errno: EBADF) == .done)
    }
}

/// Foreign menus (PHASE4 S6.2): the holder of `com.otorongo.dbus-bridge`
/// serves GTK windows' menus under names that end in the GTK application's
/// pid, not its own. (In the serialized suite, for the same reason.)
extension BootstrapdTests {
    /// The answers `r` has had to its claims, waiting for `count` of them.
    private func answers(_ r: Bootstrap.Registration, _ count: Int) throws -> [String: String?] {
        var got: [String: String?] = [:]
        r.claimAnswered = { name, why in got[name] = .some(why) }
        defer { r.claimAnswered = nil }
        let deadline = now() + 0.9
        while got.count < count, now() < deadline {
            if readable(r.fd, within: 50), let a = try r.accept() { close(a.fd) }
        }
        return got
    }

    @Test func theBridgeClaimsForeignMenuNamesAndReachesTheirClients() throws {
        let h = try Harness()
        let r = try h.checkIn(ForeignMenuWire.serviceName)
        let foreign = ForeignMenuWire.address(appID: "org.example.Editor", pid: 1, window: 3)
        try r.claim(foreign)
        #expect(try answers(r, 1) == [foreign: String?.none])
        #expect(Bootstrap.list(prefix: "menus.") == [foreign])

        // A client of that name reaches the bridge, which is told the name.
        let client = try Bootstrap.lookUp(foreign)
        let a = try next(r)
        close(a.fd)
        #expect(a.name == foreign)
        #expect(a.credentials.pid == getpid())
        _ = consume client

        // Released when asked, and again when the bridge goes.
        try r.release(foreign)
        try waitUntil { Bootstrap.list(prefix: "menus.").isEmpty }
        try r.claim(foreign)
        #expect(try answers(r, 1) == [foreign: String?.none])
        r.invalidate()
        try waitUntil { Bootstrap.list(prefix: "menus.").isEmpty }
        withExtendedLifetime(h) {}
    }

    @Test func theBridgeClaimsNothingButForeignMenuNames() throws {
        let h = try Harness()
        let r = try h.checkIn(ForeignMenuWire.serviceName)
        let native = MenuWire.serviceName(app: "org.example.Editor", pid: 1)
        try r.claim(native)
        try r.claim("com.otorongo.pbs")
        let got = try answers(r, 2)
        #expect(got.count == 2 && got.values.allSatisfy { $0 != nil }, "\(got)")
        // A name someone else holds stays theirs.
        let mine = ForeignMenuWire.address(appID: "x", pid: getpid(), window: 2)
        let other = try Bootstrap.checkIn(mine)
        try r.claim(mine)
        #expect(try answers(r, 1)[mine] != .some(nil))
        // Refusals cost the bridge nothing: it keeps its own name.
        #expect(Bootstrap.list(prefix: "com.otorongo.") == [ForeignMenuWire.serviceName])
        withExtendedLifetime((h, r, other)) {}
    }

    @Test func noOtherServiceAndNoStrangerMayClaimForeignMenuNames() throws {
        let h = try Harness()
        let foreign = ForeignMenuWire.address(appID: "x", pid: 1, window: 2)
        // A stranger meets the per-process rule: not pid 1's name, but its own.
        #expect(throws: IPCError.self) { try Bootstrap.checkIn(foreign) }
        let own = try Bootstrap.checkIn(ForeignMenuWire.address(appID: "x", pid: getpid(), window: 2))
        // Another system service may not claim it.
        let r = try h.checkIn("com.otorongo.test")
        try r.claim(foreign)
        #expect(try answers(r, 1)[foreign] != .some(nil))
        #expect(!Bootstrap.list(prefix: "menus.").contains(foreign))
        withExtendedLifetime((h, r, own)) {}
    }

    /// dbus-bridge's own serving path, end to end: a window's menus claimed
    /// on the bridge's registration and run by `otomenu`, and the
    /// WindowServer's messages reaching the bridge on the same registration.
    @Test func theBridgesHostServesAWindowAndHearsTheWindowServer() throws {
        let h = try Harness()
        let r = try h.checkIn(ForeignMenuWire.serviceName)
        let host = MenuServiceHost(registration: r)
        var controls: [Int32] = []
        host.onControl = { controls.append($0) }
        defer { for fd in controls { close(fd) } }
        let app = App()
        let name = ForeignMenuWire.address(appID: "com.example.Converter", pid: 1, window: 4)
        #expect(host.publish(name, app))
        try waitUntil { Bootstrap.list(prefix: "menus.") == [name] }

        let out = try IPC.socketPair(transport: .stream)
        defer { close(out.0) }
        let client = try Spawn.supervised([Harness.executable("otomenu"), "run", name, "edit.copy"], output: out.1)
        close(out.1)
        let deadline = now() + 0.9
        while app.copies == 0 && now() < deadline {
            var fds = host.watched
            if poll(&fds, nfds_t(fds.count), 5) > 0 {
                for p in fds where p.revents != 0 { host.ready(p.fd) }
            }
        }
        #expect(app.copies == 1)
        #expect(try client.reap() == 0)

        // The WindowServer's connection to the bridge's own name.
        let ws = try Bootstrap.lookUp(ForeignMenuWire.serviceName)
        try IPC.send(ForeignMenuWire.message(clear: 4), on: ws.raw)
        try waitUntil {
            if readable(r.fd, within: 5) { host.ready(r.fd) }
            return !controls.isEmpty
        }
        var m = try IPC.receive(on: controls[0])
        m.closeFDs()
        #expect(ForeignMenuWire.cleared(m) == 4)

        host.withdraw(name)
        try waitUntil { Bootstrap.list(prefix: "menus.").isEmpty }
        _ = consume ws
        withExtendedLifetime((h, r)) {}
    }
}
