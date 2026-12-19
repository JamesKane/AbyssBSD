// SPDX-License-Identifier: BSD-2-Clause
//
// `pbs`'s server (PHASE4 S4.2) against a real WindowServer, in this process
// and a turn at a time, with short limits. The other programs are data
// control clients on the privileged socket, which this process, the
// WindowServer's parent, may use; the applications are connections of ours.

import Foundation
import Testing
import PasteboardCore
import CPasteboardWayland
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

private let utf8 = "text/plain;charset=utf-8", text = "public.utf8-plain-text"
private let general = PasteboardCore.general

/// A headless WindowServer with a privileged socket.
private final class Compositor {
    let dir: String
    let privileged: String
    private let process = Process()

    init(_ path: String) throws {
        let base = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"].flatMap { $0.utf8.count < 40 ? $0 : nil } ?? "/tmp"
        dir = "\(base)/oto-pb-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        privileged = dir + "/wp"
        var env = Session.inheritedEnvironment()
        env["XDG_RUNTIME_DIR"] = dir
        env["HOME"] = dir
        env["XDG_CONFIG_HOME"] = dir
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = ["headless", "--hz", "60", "--socket", dir + "/w0", "--privileged-socket", privileged]
        process.environment = env
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try process.start()
        let socket = dir + "/w0"
        guard Session.wait(0.8, { Session.accepts(socket) && FileManager.default.fileExists(atPath: self.privileged) })
        else { throw SessionError("the WindowServer never listened") }
    }

    deinit {
        if process.isRunning { kill(process.processIdentifier, SIGKILL); process.awaitExit() }
        try? FileManager.default.removeItem(atPath: dir)
    }
}

/// Another program: it sets the selection and reads it.
private final class Program {
    enum Source { case gives([UInt8]), saysNothing, trickles }
    private var connection: OpaquePointer?
    private var offers: [String: Source] = [:]
    private var held: [Int32] = []
    private var trickling: [Int32] = []
    /// The selection as last told, when it is another's.
    private(set) var seen: (offer: UInt32, mimes: [String])?
    private(set) var emptied = false

    init(_ compositor: Compositor) throws {
        var hooks = pw_hooks()
        hooks.ctx = Unmanaged.passUnretained(self).toOpaque()
        hooks.selection = { ctx, offer, mimes, n in
            let me = Unmanaged<Program>.fromOpaque(ctx!).takeUnretainedValue()
            me.seen = (offer, (0..<Int(n)).map { String(cString: mimes![$0]!) })
            me.emptied = false
        }
        hooks.emptied = { ctx in
            let me = Unmanaged<Program>.fromOpaque(ctx!).takeUnretainedValue()
            me.seen = nil
            me.emptied = true
        }
        hooks.send = { ctx, mime, fd in
            Unmanaged<Program>.fromOpaque(ctx!).takeUnretainedValue().sent(String(cString: mime!), fd)
        }
        var why: UnsafePointer<CChar>?
        connection = pw_new(compositor.privileged, &hooks, &why)
        if connection == nil { throw SessionError("a program: \(why.map { String(cString: $0) } ?? "?")") }
        guard pw_start(connection) else { throw SessionError("a program: the server went") }
    }

    deinit { go() }

    /// Leave, as a program that quits does.
    func go() {
        for fd in held + trickling { close(fd) }
        held = []
        trickling = []
        pw_destroy(connection)
        connection = nil
    }

    func copy(_ offers: [String: Source]) {
        self.offers = offers
        let copies = offers.keys.sorted().map { strdup($0) }
        defer { for c in copies { free(c) } }
        var pointers = copies.map { UnsafePointer($0) }
        pw_set_selection(connection, &pointers, Int32(pointers.count), "application/x-otorongo-source;test")
        _ = pw_flush(connection)
    }

    private func sent(_ mime: String, _ fd: Int32) {
        switch offers[mime] {
        case .gives(let bytes):
            _ = bytes.withUnsafeBytes { write(fd, $0.baseAddress, $0.count) }
            close(fd)
        case .saysNothing: held.append(fd)
        case .trickles: trickling.append(fd)
        case nil: close(fd)
        }
    }

    /// Ask the selection for `mime`: the end to read.
    func paste(_ mime: String) -> Int32? {
        guard let seen, let ends = try? Platform.closeOnExecPipe() else { return nil }
        let asked = pw_receive(connection, seen.offer, mime, ends.write)
        _ = pw_flush(connection)
        close(ends.write)
        if !asked { close(ends.read); return nil }
        return ends.read
    }

    func turn() {
        guard connection != nil else { return }
        _ = pw_dispatch(connection)
        for fd in trickling {
            var byte: UInt8 = 46
            _ = write(fd, &byte, 1)
        }
        _ = pw_flush(connection)
    }
}

/// One application's connection to the server.
private final class Application {
    let calls: Int32
    private(set) var events: Int32 = -1

    init(_ server: PasteboardServer) throws {
        let (mine, theirs) = try IPC.socketPair()
        let (listening, telling) = try IPC.socketPair()
        calls = mine
        events = listening
        server.adopt(theirs)
        var hello = PasteboardService.message("hello")
        hello.set("name", general)
        hello.set("events", fd: telling)
        try IPC.send(hello, on: calls)
        close(telling)
    }

    deinit { close(calls); close(events) }

    func send(_ op: String, _ name: String = general, _ more: (inout Msg) -> Void = { _ in }) throws {
        var m = PasteboardService.message(op)
        m.set("name", name)
        more(&m)
        try IPC.send(m, on: calls)
    }

    static func readable(_ fd: Int32) -> Bool {
        var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        return poll(&p, 1, 0) > 0
    }
}

/// The server and the others, turned until something is so.
private struct World {
    let server: PasteboardServer
    var programs: [Program] = []

    @discardableResult
    func turn(until done: () -> Bool) -> Bool {
        let end = ContinuousClock.now + .milliseconds(500)
        while !done() {
            guard ContinuousClock.now < end else { return false }
            for program in programs { program.turn() }
            _ = server.turn(waitingAtMost: 2)
        }
        return true
    }

    /// The answer to what an application just asked: the count, and the types
    /// when it was `open`.
    func answer(_ app: Application) throws -> (count: UInt64?, types: [String]?) {
        guard turn(until: { Application.readable(app.calls) }) else { throw SessionError("no reply") }
        var reply = try IPC.receive(on: app.calls)
        defer { reply.closeFDs() }
        return (reply.uint64("count"), reply.bytes("types").flatMap(PasteboardService.types))
    }

    func types(_ app: Application) throws -> [String] {
        try app.send("open")
        return try answer(app).types ?? []
    }

    /// What comes down a pipe, to its end.
    func everything(_ fd: Int32) -> String? {
        defer { close(fd) }
        var got: [UInt8] = []
        var ended = false
        turn(until: {
            while Application.readable(fd) {
                var buffer = [UInt8](repeating: 0, count: 4096)
                let n = buffer.withUnsafeMutableBytes { Glibc.read(fd, $0.baseAddress, $0.count) }
                if n <= 0 { ended = true; return true }
                got += buffer[0..<n]
            }
            return false
        })
        return ended ? String(decoding: got, as: UTF8.self) : nil
    }

    func read(_ app: Application, _ type: String) throws -> String? {
        let ends = try Platform.closeOnExecPipe()
        try app.send("read") { $0.set("type", type); $0.set("into", fd: ends.write) }
        close(ends.write)
        return everything(ends.read)
    }
}

private let windowServer = Binaries.windowServer

extension Sessions {
@Suite struct PasteboardServerTests {
    private func short() -> TransferLimits {
        var l = TransferLimits()
        l.idle = .milliseconds(60)
        l.total = .milliseconds(150)
        return l
    }

    /// `pbs` starting, again perhaps, with a copy already made.
    @Test(.enabled(if: windowServer != nil)) func takesTheSelectionThereIsAndKeepsItWhenItsOwnerGoes() throws {
        let compositor = try Compositor(windowServer!)
        let theirs = try Program(compositor)
        theirs.copy([utf8: .gives(Array("there before".utf8))])
        theirs.turn()
        var world = World(server: try PasteboardServer(display: compositor.privileged, transferLimits: short()))
        world.programs = [theirs]
        let app = try Application(world.server)
        #expect(world.turn(until: { (try? world.types(app)) == [text] }))
        #expect(try world.read(app, text) == "there before")
        theirs.go()
        let other = try Program(compositor)
        world.programs = [other]
        // Another program finds it, offered by `pbs`.
        #expect(world.turn(until: { other.seen?.mimes.contains(utf8) == true }))
        #expect(try world.read(app, text) == "there before")
        let fd = try #require(other.paste(utf8))
        #expect(world.everything(fd) == "there before")
    }

    @Test(.enabled(if: windowServer != nil)) func givesUpOnASourceThatSaysNothingOrTrickles() throws {
        let compositor = try Compositor(windowServer!)
        var world = World(server: try PasteboardServer(display: compositor.privileged, transferLimits: short()))
        let app = try Application(world.server)
        let theirs = try Program(compositor)
        world.programs = [theirs]
        theirs.copy([utf8: .gives([65]), "image/png": .saysNothing, "text/html": .trickles])
        #expect(world.turn(until: { (try? world.types(app))?.count == 3 }))
        // Past the limits, then gone: only what came is left.
        let later = ContinuousClock.now + .milliseconds(200)
        world.turn(until: { ContinuousClock.now >= later })
        theirs.go()
        world.programs = []
        #expect(world.turn(until: { (try? world.types(app)) == [text] }))
        #expect(try world.read(app, text) == "A")
    }

    /// An application's copy reaches another program from the application,
    /// and, once given and the application gone, from `pbs`. A reader that
    /// takes nothing holds up nobody.
    @Test(.enabled(if: windowServer != nil)) func servesAnApplicationsCopy() throws {
        let compositor = try Compositor(windowServer!)
        var world = World(server: try PasteboardServer(display: compositor.privileged, transferLimits: short()))
        var owner: Application? = try Application(world.server)
        let theirs = try Program(compositor)
        world.programs = [theirs]
        try owner!.send("clear")
        #expect(try world.answer(owner!).count == 1)
        try owner!.send("declare") { $0.set("types", bytes: PasteboardService.pack(types: [text])) }
        #expect(world.turn(until: { theirs.seen?.mimes.contains(utf8) == true }))
        // Promised: the owner is asked when somebody reads.
        let pasting = try #require(theirs.paste(utf8))
        #expect(world.turn(until: { Application.readable(owner!.events) }))
        var asked = try IPC.receive(on: owner!.events)
        #expect(asked.string("op") == "send" && asked.string("type") == text)
        let taken = asked.takeFD("into")
        let into = try #require(taken)
        _ = write(into, "asked for", 9)
        close(into)
        #expect(world.everything(pasting) == "asked for")
        // Given before it goes, more than a pipe holds.
        let large = [UInt8](repeating: 97, count: 300_000)
        let ends = try Platform.closeOnExecPipe()
        try owner!.send("give") {
            $0.set("type", text); $0.set("data", fd: ends.read); $0.set("size", UInt64(large.count))
        }
        close(ends.read)
        let written = DispatchSemaphore(value: 0)
        let fd = ends.write
        Thread.detachNewThread {
            var off = 0
            while off < large.count {
                let n = large.withUnsafeBytes { write(fd, $0.baseAddress! + off, large.count - off) }
                if n <= 0 { break }
                off += n
            }
            close(fd)
            written.signal()
        }
        #expect(world.turn(until: { written.wait(timeout: .now()) == .success }))
        owner = nil
        // One reader takes nothing; another is served meanwhile.
        let stalled = try #require(theirs.paste(utf8))
        defer { close(stalled) }
        let reader = try Application(world.server)
        #expect(try world.read(reader, text)?.utf8.count == large.count)
    }

    /// A hand-over cut short, by a quitting application out of time, is not
    /// taken for the whole.
    @Test(.enabled(if: windowServer != nil)) func aShortHandOverIsNotKept() throws {
        let compositor = try Compositor(windowServer!)
        let world = World(server: try PasteboardServer(display: compositor.privileged, transferLimits: short()))
        var owner: Application? = try Application(world.server)
        try owner!.send("clear")
        _ = try world.answer(owner!)
        try owner!.send("declare") { $0.set("types", bytes: PasteboardService.pack(types: [text])) }
        let ends = try Platform.closeOnExecPipe()
        try owner!.send("give") { $0.set("type", text); $0.set("data", fd: ends.read); $0.set("size", UInt64(10)) }
        close(ends.read)
        _ = write(ends.write, "half", 4)
        close(ends.write)
        let later = ContinuousClock.now + .milliseconds(40)
        world.turn(until: { ContinuousClock.now >= later })
        owner = nil
        let reader = try Application(world.server)
        #expect(world.turn(until: { (try? world.types(reader)) == [] }))
    }

    /// Clients that send nonsense, take every name, or never listen cost
    /// nobody else anything.
    @Test(.enabled(if: windowServer != nil)) func survivesHostileClients() throws {
        let compositor = try Compositor(windowServer!)
        var limits = PasteboardLimits()
        limits.pasteboards = 4
        var world = World(server: try PasteboardServer(display: compositor.privileged, limits: limits,
                                                       transferLimits: short()))
        let nonsense = try Application(world.server)
        _ = write(nonsense.calls, "nonsense", 8)
        #expect(world.turn(until: { Application.readable(nonsense.calls) }), "dropped")
        let greedy = try Application(world.server)
        var refused = 0
        for i in 0..<6 {
            try greedy.send("open", "name\(i)")
            if try world.answer(greedy).count == nil { refused += 1 }
        }
        #expect(refused > 0)
        // It never reads what it is told, and is told much.
        let deaf = try Application(world.server)
        _ = try world.types(deaf)
        let app = try Application(world.server)
        for _ in 0..<2000 {
            try app.send("clear")
            _ = try world.answer(app)
            if Application.hungUp(deaf.calls) { break }
        }
        #expect(Application.hungUp(deaf.calls), "dropped")
        let theirs = try Program(compositor)
        world.programs = [theirs]
        theirs.copy([utf8: .gives([66])])
        #expect(world.turn(until: { (try? world.types(app)) == [text] }))
        #expect(try world.read(app, text) == "B")
    }
}
}

extension Application {
    static func hungUp(_ fd: Int32) -> Bool {
        var p = pollfd(fd: fd, events: 0, revents: 0)
        return poll(&p, 1, 0) > 0 && p.revents & Int16(POLLHUP) != 0
    }
}
