// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

/// Wait for `fd` to report any of `events`, up to `ms` milliseconds.
private func waitFor(_ fd: Int32, events: Int16, ms: Int32) -> Int16 {
    var p = pollfd(fd: fd, events: events, revents: 0)
    let r = poll(&p, 1, ms)
    return r > 0 ? p.revents : 0
}

private func readAll(_ fd: Int32, until needle: String, ms: Int32) -> String {
    var out = [UInt8]()
    let deadline = Date().addingTimeInterval(Double(ms) / 1000)
    var buf = [UInt8](repeating: 0, count: 4096)
    while Date() < deadline {
        if waitFor(fd, events: Int16(POLLIN), ms: 50) & Int16(POLLIN | POLLHUP) != 0 {
            let n = read(fd, &buf, buf.count)
            if n > 0 { out += buf[0..<n] } else if n == 0 { break }
        }
        if String(decoding: out, as: UTF8.self).contains(needle) { break }
    }
    return String(decoding: out, as: UTF8.self)
}

private func socketPair(_ type: Int32) -> (Int32, Int32) {
    var fds: [Int32] = [-1, -1]
    #if os(Linux)
    let t = type | Int32(SOCK_CLOEXEC.rawValue)
    #else
    let t = type | SOCK_CLOEXEC
    #endif
    precondition(socketpair(AF_UNIX, t, 0, &fds) == 0)
    return (fds[0], fds[1])
}

#if os(Linux)
private let SEQPACKET = Int32(SOCK_SEQPACKET.rawValue)
#else
private let SEQPACKET = SOCK_SEQPACKET
#endif

@Suite(.serialized) struct SupervisedChildTests {
    @Test func exitIsReadableAndReapGivesTheStatus() throws {
        let child = try Spawn.supervised(["sh", "-c", "exit 7"])
        #expect(child.pid > 0)
        let ev = waitFor(child.descriptor, events: Int16(POLLIN | POLLHUP), ms: 5000)
        #expect(ev & Int16(POLLIN | POLLHUP | POLLERR) != 0, "no exit event")
        let st = try child.reap()
        #expect((st >> 8) & 0xff == 7)
        #expect(try child.reap() == 0, "a second reap is harmless")
    }

    @Test func aSignalEndsTheChild() throws {
        let child = try Spawn.supervised(["sleep", "30"])
        try child.signal(SIGTERM)
        _ = waitFor(child.descriptor, events: Int16(POLLIN | POLLHUP), ms: 5000)
        let st = try child.reap()
        #expect(st & 0x7f == SIGTERM)
    }

    @Test func outputGoesToTheGivenDescriptor() throws {
        var p: [Int32] = [-1, -1]
        #expect(pipe(&p) == 0)
        let child = try Spawn.supervised(["sh", "-c", "echo to-out; echo to-err >&2"], output: p[1])
        close(p[1])
        let text = readAll(p[0], until: "to-err", ms: 5000)
        close(p[0])
        try child.reap()
        #expect(text.contains("to-out") && text.contains("to-err"))
    }

    @Test func droppingTheHandleLeavesNoZombie() throws {
        var pid: Int32 = 0
        do { pid = try Spawn.supervised(["true"]).pid }   // deinit reaps
        // This pid, not -1: other suites have children of their own running.
        var status: Int32 = 0
        errno = 0
        #expect(waitpid(pid, &status, WNOHANG) == -1 && errno == ECHILD, "the child was not reaped")
    }

    @Test func droppingARunningChildKillsIt() throws {
        var pid: Int32 = 0
        do { pid = try Spawn.supervised(["sleep", "30"]).pid }
        // Gone, and nothing left to reap (FreeBSD: the kernel reaped it when
        // its descriptor closed; Linux: release killed and waited).
        var status: Int32 = 0
        errno = 0
        #expect(waitpid(pid, &status, WNOHANG) == -1 && errno == ECHILD)
        // On FreeBSD the kernel's kill-and-reap finishes a moment after the
        // descriptor closes; allow it up to a second.
        var gone = false
        for _ in 0..<100 where !gone {
            gone = kill(pid, 0) == -1 && errno == ESRCH
            if !gone { usleep(10_000) }
        }
        #expect(gone, "the child is still running")
    }

    @Test func anUnknownProgramIsNotForked() {
        #expect(throws: SystemError.self) { try Spawn.supervised(["no-such-program-\(getpid())"]) }
    }
}

@Suite(.serialized) struct TerminalTests {
    @Test func aProgramRunsOnItsOwnTerminalAtTheGivenSize() throws {
        let t = try Spawn.onTerminal(["sh", "-c", "stty size; tty -s && echo has-tty"], rows: 33, columns: 101)
        defer { close(t.master) }
        let text = readAll(t.master, until: "has-tty", ms: 5000)
        #expect(text.contains("33 101"), "stty said: \(text)")
        #expect(text.contains("has-tty"))
        var st: Int32 = 0
        while waitpid(t.pid, &st, 0) < 0 && errno == EINTR {}
    }

    @Test func theDirectoryIsWhereItStarts() throws {
        let t = try Spawn.onTerminal(["sh", "-c", "pwd"], directory: "/tmp")
        defer { close(t.master) }
        let text = readAll(t.master, until: "tmp", ms: 5000)
        #expect(text.contains("/tmp"))
        var st: Int32 = 0
        while waitpid(t.pid, &st, 0) < 0 && errno == EINTR {}
    }
}

@Suite struct SocketTests {
    @Test func descriptorsTravelWithTheBytesAndArriveCloseOnExec() throws {
        let (a, b) = socketPair(SEQPACKET)
        defer { close(a); close(b) }
        var p: [Int32] = [-1, -1]
        #expect(pipe(&p) == 0)
        try UnixSocket.send(a, Array("hello".utf8), descriptors: [p[1]], endOfRecord: true)
        close(p[1])
        let got = try UnixSocket.receive(b, capacity: 64)
        #expect(got.bytes == Array("hello".utf8))
        #expect(got.descriptors.count == 1)
        #expect(!got.truncated)
        let fd = got.descriptors[0]
        #expect(fcntl(fd, F_GETFD) & FD_CLOEXEC != 0)
        // The received end writes into the pipe we kept.
        #expect(write(fd, "x", 1) == 1)
        var c: UInt8 = 0
        #expect(read(p[0], &c, 1) == 1 && c == UInt8(ascii: "x"))
        close(fd); close(p[0])
    }

    @Test func aRecordLargerThanTheBufferIsReportedTruncated() throws {
        let (a, b) = socketPair(SEQPACKET)
        defer { close(a); close(b) }
        try UnixSocket.send(a, [UInt8](repeating: 1, count: 100), endOfRecord: true)
        let got = try UnixSocket.receive(b, capacity: 10)
        #expect(got.bytes.count == 10)
        #expect(got.truncated, "a framing layer must be told the record was cut")
    }

    @Test func extraDescriptorsAreClosedNotLeaked() throws {
        let (a, b) = socketPair(SEQPACKET)
        defer { close(a); close(b) }
        var p: [Int32] = [-1, -1]
        #expect(pipe(&p) == 0)
        try UnixSocket.send(a, [1], descriptors: [p[0], p[1], p[0]])
        let got = try UnixSocket.receive(b, capacity: 8, maxDescriptors: 1)
        #expect(got.descriptors.count == 1)
        close(got.descriptors[0]); close(p[0]); close(p[1])
    }

    @Test func aVanishedPeerIsAnErrorNotADeath() throws {
        let (a, b) = socketPair(SOCK_STREAM_VALUE)
        close(b)
        #expect(throws: SystemError.self) { try UnixSocket.sendAll(a, [UInt8](repeating: 0, count: 1 << 20)) }
        close(a)
    }

    @Test func peerCredentialsAreOurs() throws {
        let (a, b) = socketPair(SOCK_STREAM_VALUE)
        defer { close(a); close(b) }
        let cred = try UnixSocket.peerCredentials(a)
        #expect(cred.uid == getuid())
        #expect(cred.gid == getgid())
        if let pid = cred.pid { #expect(pid == getpid()) }
    }

    @Test func emptyMessagesAndTooManyDescriptorsAreRefused() {
        #expect(throws: SystemError.self) { try UnixSocket.send(0, []) }
        #expect(throws: SystemError.self) {
            try UnixSocket.send(0, [1], descriptors: [Int32](repeating: 0, count: UnixSocket.maxDescriptors + 1))
        }
    }
}

#if os(Linux)
private let SOCK_STREAM_VALUE = Int32(SOCK_STREAM.rawValue)
#else
private let SOCK_STREAM_VALUE = SOCK_STREAM
#endif

@Suite struct ProcessFactsTests {
    @Test func selfExecutableIsAnAbsolutePathToAFile() throws {
        let p = try Platform.selfExecutable()
        #expect(p.hasPrefix("/"))
        #expect(access(p, X_OK) == 0)
    }

    @Test func aSignalArrivesAsAByte() throws {
        let fd = try Platform.signalPipe([SIGUSR1])
        // kill, not raise: raise targets this thread, which may block it.
        kill(getpid(), SIGUSR1)
        #expect(waitFor(fd, events: Int16(POLLIN), ms: 2000) & Int16(POLLIN) != 0)
        var b: UInt8 = 0
        #expect(read(fd, &b, 1) == 1)
        #expect(Int32(b) == SIGUSR1)
    }

    @Test func realtimeIsRefusedOrGrantedNeverCrashes() {
        do { try Platform.requestRealtime(priority: 31) } catch { #expect(error.errno == EPERM || error.errno == EINVAL) }
        #expect(throws: SystemError.self) { try Platform.requestRealtime(priority: 99) }
    }
}
