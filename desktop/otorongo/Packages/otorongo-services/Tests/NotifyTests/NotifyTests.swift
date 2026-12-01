// SPDX-License-Identifier: BSD-2-Clause
import Testing
import NotifyCore
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

struct NotifyCoreTests {
    @Test func thoseWatchingANameHearOfItThePosterToo() {
        var core = NotifyCore()
        for id in 1...4 { core.opened(id) }
        #expect(core.watch(1, "a") && core.watch(2, "a") && core.watch(3, "b") && core.watch(4, nil))
        #expect(core.post(1, name: "a") == [1, 2, 4])
        #expect(core.post(2, name: "c") == [4])
        core.unwatch(4, nil)
        core.unwatch(2, "a")
        core.closed(1)
        #expect(core.post(3, name: "a") == [])
        #expect(core.post(1, name: "a") == [], "gone")
    }

    @Test func oneThatPostsTooFastIsDroppedAndComesBack() {
        var limits = NotifyLimits()
        limits.rate = 10; limits.burst = 3; limits.names = 2
        var core = NotifyCore(limits: limits)
        let start = ContinuousClock.now
        core.opened(1, now: start)
        core.opened(2, now: start)
        _ = core.watch(2, "a")
        for _ in 0..<3 { #expect(core.post(1, name: "a", now: start) == [2]) }
        #expect(core.post(1, name: "a", now: start) == [] && core.dropped == 1)
        // Another's posting is its own affair.
        #expect(core.post(2, name: "a", now: start) == [2])
        #expect(core.post(1, name: "a", now: start + .milliseconds(100)) == [2])
        #expect(core.post(1, name: "a", now: start + .milliseconds(100)) == [])
        for _ in 0..<3 { #expect(core.post(1, name: "a", now: start + .seconds(60)) == [2]) }
        #expect(core.post(1, name: "a", now: start + .seconds(60)) == [], "no more saved than the burst")
        #expect(core.watch(1, "a") && core.watch(1, "b") && core.watch(1, "a") && !core.watch(1, "c"))
    }
}

struct NotifyServerTests {
    private func connect(_ server: NotifyServer) throws -> Int32 {
        let (mine, theirs) = try IPC.socketPair()
        server.adopt(theirs)
        return mine
    }

    /// A few turns: all that has been sent is served.
    private func serve(_ server: NotifyServer) {
        for _ in 0..<3 { server.turn(waitingAtMost: 1) }
    }

    private func readable(_ fd: Int32) -> Bool {
        var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        return poll(&p, 1, 0) > 0
    }

    private func next(_ fd: Int32) throws -> NotifyWire.Note? {
        guard readable(fd) else { return nil }
        var m = try IPC.receive(on: fd)
        defer { m.closeFDs() }
        return m.string("op") == "note" ? NotifyWire.note(m) : nil
    }

    private func send(_ message: Msg?, _ fd: Int32) throws { try IPC.send(try #require(message), on: fd) }

    @Test func carriesANoteFromOneToAnother() throws {
        let server = NotifyServer()
        let a = try connect(server), b = try connect(server)
        defer { close(a); close(b) }
        try send(NotifyWire.message("watch", name: "changed"), b)
        let note = NotifyWire.Note(name: "changed", object: "it", info: [1, 2, 3], immediately: true)
        // The watch is read before the post, whichever connection comes first.
        serve(server)
        try send(NotifyWire.message("post", note), a)
        serve(server)
        #expect(try next(b) == note)
        #expect(try next(a) == nil)
    }

    @Test func nonsenseCostsOnlyItsSender() throws {
        let server = NotifyServer()
        let good = try connect(server)
        defer { close(good) }
        try send(NotifyWire.message("watch", name: nil), good)
        for bad in [Array("junk".utf8), []] {
            let sender = try connect(server)
            _ = bad.withUnsafeBytes { write(sender, $0.baseAddress, $0.count) }
            if bad.isEmpty { var m = Msg(); m.set("op", "reboot"); try IPC.send(m, on: sender) }
            serve(server)
            close(sender)
        }
        let sender = try connect(server)
        var post = Msg()
        post.set("op", "post"); post.set("name", bytes: [0xFF])
        try IPC.send(post, on: sender)
        serve(server)
        close(sender)
        #expect(server.connections == 1)
        let honest = try connect(server)
        defer { close(honest) }
        try send(NotifyWire.message("post", .init(name: "still here")), honest)
        serve(server)
        #expect(try next(good)?.name == "still here")
    }

    /// One that never reads misses what doesn't fit, and holds up nobody.
    @Test func aDeafWatcherHoldsUpNobody() throws {
        var limits = NotifyLimits()
        limits.burst = 100_000; limits.rate = 100_000
        let server = NotifyServer(limits: limits)
        let deaf = try connect(server), poster = try connect(server), listener = try connect(server)
        defer { close(deaf); close(poster); close(listener) }
        try send(NotifyWire.message("watch", name: "a"), deaf)
        try send(NotifyWire.message("watch", name: "a"), listener)
        serve(server)
        let big = Array(repeating: UInt8(7), count: 40_000)
        var heard = 0
        for _ in 0..<60 {
            try send(NotifyWire.message("post", .init(name: "a", info: big)), poster)
            serve(server)
            if try next(listener) != nil { heard += 1 }
        }
        #expect(heard == 60 && server.connections == 3)
    }
}
