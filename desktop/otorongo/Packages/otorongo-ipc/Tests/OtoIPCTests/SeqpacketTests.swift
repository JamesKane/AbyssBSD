// SPDX-License-Identifier: BSD-2-Clause
//
// The SOCK_SEQPACKET framing (new in Otorongo), descriptor ownership in
// unpack, and the two menu-model fixes. Every test runs in milliseconds: no
// sleeps, no timeouts.

import Testing
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

private func pair(_ t: IPC.Transport) -> (Int32, Int32) {
    var sv: [Int32] = [-1, -1]
    #if os(Linux)
    let type = t == .seqpacket ? Int32(SOCK_SEQPACKET.rawValue) : Int32(SOCK_STREAM.rawValue)
    #else
    let type = t == .seqpacket ? Int32(SOCK_SEQPACKET) : Int32(SOCK_STREAM)
    #endif
    precondition(socketpair(AF_UNIX, type, 0, &sv) == 0)
    return (sv[0], sv[1])
}


@Suite struct SeqpacketFramingTests {
    @Test func aMessageAndItsDescriptorsAreOneRecord() throws {
        let (a, b) = pair(.seqpacket)
        defer { close(a); close(b) }
        var p: [Int32] = [-1, -1]
        #expect(pipe(&p) == 0)
        var m = Msg()
        m.set("method", "Pasteboard.Write")
        m.set("data", fd: p[1])
        try IPC.send(m, on: a)
        close(p[1])
        var got = try IPC.receive(on: b)
        #expect(got.string("method") == "Pasteboard.Write")
        let taken = got.takeFD("data")
        let fd = try #require(taken)
        #expect(write(fd, "z", 1) == 1)
        var c: UInt8 = 0
        #expect(read(p[0], &c, 1) == 1 && c == UInt8(ascii: "z"))
        close(fd); close(p[0])
    }

    @Test func messagesKeepTheirBoundaries() throws {
        let (a, b) = pair(.seqpacket)
        defer { close(a); close(b) }
        for i in 0..<5 {
            var m = Msg(); m.set("i", UInt64(i)); try IPC.send(m, on: a)
        }
        for i in 0..<5 { #expect(try IPC.receive(on: b).uint64("i") == UInt64(i)) }
    }

    @Test func aRecordOverTheCapIsRefusedBeforeSending() {
        let (a, b) = pair(.seqpacket)
        defer { close(a); close(b) }
        var m = Msg(); m.set("blob", bytes: [UInt8](repeating: 1, count: IPC.maxRecord))
        #expect(throws: IPCError.tooLarge(IPC.maxRecord + 18)) { try IPC.send(m, on: a) }
    }

    /// A record larger than the receiver's capacity gets the connection shut
    /// down, and the rest of the record is never read as a message (FreeBSD
    /// would deliver it as the next record). Small sizes on purpose: records
    /// near the kernel's buffer size behave differently per system, and that
    /// is not what this tests.
    @Test func anOversizedRecordShutsTheConnection() throws {
        let (a, b) = pair(.seqpacket)
        defer { close(a); close(b) }
        var m = Msg(); m.set("blob", bytes: [UInt8](repeating: 0x41, count: 2000))
        try IPC.send(m, on: a)
        #expect(throws: IPCError.self) { try IPC.receive(on: b, capacity: 1024) }
        // Shut down: nothing more is read from it, not even the remainder.
        #expect(throws: IPCError.self) { try IPC.receive(on: b) }
    }

    @Test func aClosedPeerIsClosed() {
        let (a, b) = pair(.seqpacket)
        close(a)
        #expect(throws: IPCError.closed) { try IPC.receive(on: b) }
        close(b)
    }

    @Test func aServerAndClientTalkInRecords() throws {
        var t = Array("\(scratchBase)/oto-ipc-sp-XXXXXX".utf8CString)
        let dir = t.withUnsafeMutableBufferPointer { String(cString: mkdtemp($0.baseAddress!)) }
        defer { rmdir(dir) }
        let path = dir + "/s.sock"
        let server = try IPC.Server(path: path, mode: 0o600)
        defer { server.shutdownAndUnlink() }
        let client = try IPC.connect(path: path)
        var req = Msg(); req.set("method", "Ping")
        try IPC.send(req, on: client.raw)
        #expect(try server.serveOne { r in var m = Msg(); m.set("echo", r.string("method") ?? ""); return m })
        #expect(try IPC.receive(on: client.raw).string("echo") == "Ping")
    }

    /// A descriptor the handler takes is the handler's: the server must not
    /// close it afterwards (it used to, closing its own copy of the request).
    @Test func aDescriptorTheHandlerKeepsStaysOpen() throws {
        var t = Array("\(scratchBase)/oto-ipc-sp-XXXXXX".utf8CString)
        let dir = t.withUnsafeMutableBufferPointer { String(cString: mkdtemp($0.baseAddress!)) }
        defer { rmdir(dir) }
        let path = dir + "/s.sock"
        let server = try IPC.Server(path: path, mode: 0o600)
        defer { server.shutdownAndUnlink() }
        let client = try IPC.connect(path: path)
        let (r, w) = writeEnd()
        defer { close(r) }
        var req = Msg(); req.set("buffer", fd: w)
        try IPC.send(req, on: client.raw)
        close(w)
        var kept: Int32 = -1
        #expect(try server.serveOne { request in kept = request.takeFD("buffer") ?? -1; return Msg() })
        #expect(kept >= 0)
        #expect(!writerClosed(r), "the server closed a descriptor the handler took")
        close(kept)
        #expect(writerClosed(r))
        _ = try IPC.receive(on: client.raw)
    }

    /// Two fields naming one descriptor would close it twice.
    @Test func aDescriptorNamedTwiceIsMalformed() throws {
        var m = Msg()
        m.set("a", fd: 0)
        var bytes = try m.pack()
        // Append a second field "b" naming index 0 too, and bump the count.
        bytes[5] = 0; bytes[6] = 2
        bytes += [0, 1, UInt8(ascii: "b"), 5, 0]
        let (r, w) = writeEnd()
        defer { close(r) }
        #expect(throws: IPCError.self) { _ = try Msg.unpack(bytes, fds: [w]) }
        #expect(writerClosed(r), "unpack owns the descriptor and closes it on error")
    }

    @Test func manyDistinctNamesParseInLinearTime() throws {
        // Built by hand: Msg.set is a linear scan, fine for the handful of
        // fields a sender sets, and not what is under test.
        let n = 20_000
        var bytes = Array("OTOM".utf8) + [1, UInt8(n >> 8), UInt8(n & 0xff)]
        for i in 0..<n {
            let name = Array("k\(i)".utf8)
            bytes += [0, UInt8(name.count)] + name + [3, 1]
        }
        let parsed = try Msg.unpack(bytes)
        #expect(parsed.fields.count == 20_000)
        #expect(parsed.bool("k19999") == true)
    }
}

/// Whether unpack closed a descriptor is checked through a pipe: its read end
/// sees EOF only once every write end is closed. (Checking an fd *number* races
/// with parallel tests that reuse it.)
private func writeEnd() -> (read: Int32, write: Int32) {
    var p: [Int32] = [-1, -1]
    precondition(pipe(&p) == 0)
    _ = fcntl(p[0], F_SETFL, O_NONBLOCK)
    return (p[0], p[1])
}

private func writerClosed(_ readEnd: Int32) -> Bool {
    var c: UInt8 = 0
    return read(readEnd, &c, 1) == 0      // EOF; -1/EAGAIN means a writer is still open
}

@Suite struct OwnershipTests {
    @Test func descriptorsNoFieldNamesAreClosed() throws {
        var m = Msg(); m.set("x", UInt64(1))
        let p = writeEnd()
        defer { close(p.read) }
        _ = try Msg.unpack(try m.pack(), fds: [p.write])
        #expect(writerClosed(p.read), "an unreferenced descriptor leaked")
    }

    @Test func aDuplicateNameDoesNotOrphanADescriptor() throws {
        // Two fd fields with the same name: the second replaces the first.
        var bytes = Array("OTOM".utf8) + [1, 0, 2]
        bytes += [0, 1, 0x66, 5, 0]
        bytes += [0, 1, 0x66, 5, 1]
        let first = writeEnd(), second = writeEnd()
        defer { close(first.read); close(second.read) }
        var m = try Msg.unpack(bytes, fds: [first.write, second.write])
        #expect(m.fd("f") == second.write)
        #expect(writerClosed(first.read), "the replaced field's descriptor leaked")
        #expect(!writerClosed(second.read))
        m.closeFDs()
    }

    @Test func everyDescriptorIsClosedOnError() {
        let p = writeEnd()
        defer { close(p.read) }
        #expect(throws: IPCError.self) { try Msg.unpack(Array("NOPE".utf8), fds: [p.write]) }
        #expect(writerClosed(p.read))
    }

    @Test func packRefusesWhatItCannotEncode() {
        var m = Msg()
        m.set(String(repeating: "n", count: Int(UInt16.max) + 1), UInt64(1))
        #expect(throws: IPCError.self) { try m.pack() }
        var many = Msg()
        for i in 0...Msg.maxFDs { many.set("f\(i)", fd: 0) }
        #expect(throws: IPCError.self) { try many.pack() }
    }
}

/// A quick, deterministic robustness pass over the decoder: mutations of
/// valid frames must decode or throw, never crash or hang. Not a fuzzer
/// (a libFuzzer target is later work), but seeded, so a failure reproduces.
@Suite struct DecoderRobustnessTests {
    struct SplitMix: RandomNumberGenerator {
        var state: UInt64
        mutating func next() -> UInt64 {
            state &+= 0x9E37_79B9_7F4A_7C15
            var z = state
            z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
            z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
            return z ^ (z >> 31)
        }
    }

    @Test func mutatedFramesNeverCrash() throws {
        var seed = Msg()
        seed.set("method", "Frame.Present")
        seed.set("seq", UInt64(42))
        seed.set("damage", true)
        seed.set("rect", bytes: [0, 1, 2, 3])
        seed.set("buffer", fd: 0)
        let base = try seed.pack()
        var rng = SplitMix(state: 0x0707_1973)
        var decoded = 0
        for _ in 0..<2000 {
            var b = base
            for _ in 0..<Int.random(in: 1...4, using: &rng) {
                switch Int.random(in: 0..<3, using: &rng) {
                case 0: b[Int.random(in: 0..<b.count, using: &rng)] = UInt8.random(in: 0...255, using: &rng)
                case 1: b.removeLast(Int.random(in: 0...min(8, b.count), using: &rng))
                default: b.insert(UInt8.random(in: 0...255, using: &rng), at: Int.random(in: 0...b.count, using: &rng))
                }
                if b.isEmpty { break }
            }
            // No real descriptors: -1 entries are harmless to close.
            if (try? Msg.unpack(b, fds: [-1])) != nil { decoded += 1 }
        }
        #expect(decoded < 2000, "every mutation decoded; the mutator is not mutating")
    }
}

@Suite struct MenuModelFixTests {
    @Test func retitlingKeepsWrites() {
        let save = Command("file.save", "Save", key: .cmd("s"), summary: "Save it.", writes: true)
        #expect(save.retitled("Save…").writes)
        let model = MenuBarModel(appName: "T", menus: [Menu("File", [.command(save)])])
        #expect(model.retitled(["file.save": "Save As…"]).command("file.save")?.writes == true)
    }

    @Test func aCRLFGtkAddressDecodesLikeAnLFOne() throws {
        let a = GtkMenuAddress(applicationID: "org.gnome.Gedit", busName: ":1.42",
                               applicationPath: "/org/gnome/Gedit", menubarPath: "/org/gnome/Gedit/menus/menubar",
                               appMenuPath: "", windowPath: "/org/gnome/Gedit/window/1")
        let crlf = a.encoded.split(separator: "\n", omittingEmptySubsequences: false).joined(separator: "\r\n")
        #expect(GtkMenuAddress(encoded: a.encoded) == a)
        #expect(GtkMenuAddress(encoded: crlf) == a)
    }
}
