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
        let ev = waitFor(child.descriptor, events: Int16(POLLIN | POLLHUP), ms: 500)
        #expect(ev & Int16(POLLIN | POLLHUP | POLLERR) != 0, "no exit event")
        let st = try child.reap()       // consumes the handle: a second reap does not compile
        #expect((st >> 8) & 0xff == 7)
    }

    @Test func aSignalEndsTheChild() throws {
        let child = try Spawn.supervised(["sleep", "30"])
        try child.signal(SIGTERM)
        _ = waitFor(child.descriptor, events: Int16(POLLIN | POLLHUP), ms: 500)
        let st = try child.reap()
        #expect(st & 0x7f == SIGTERM)
    }

    @Test func outputGoesToTheGivenDescriptor() throws {
        var p: [Int32] = [-1, -1]
        #expect(pipe(&p) == 0)
        let child = try Spawn.supervised(["sh", "-c", "echo to-out; echo to-err >&2"], output: p[1])
        close(p[1])
        let text = readAll(p[0], until: "to-err", ms: 500)
        close(p[0])
        try child.reap()
        #expect(text.contains("to-out") && text.contains("to-err"))
    }

    /// A passed descriptor arrives as 3; nothing else above 2 does.
    @Test func aPassedDescriptorArrivesAsThree() throws {
        var out: [Int32] = [-1, -1], given: [Int32] = [-1, -1], other: [Int32] = [-1, -1]
        #expect(pipe(&out) == 0 && pipe(&given) == 0 && pipe(&other) == 0)
        _ = fcntl(given[1], F_SETFD, FD_CLOEXEC)
        // The child writes into 3, and reports whether `other`'s write end reached it.
        let script = "echo passed >&3; if (: >&\(other[1])) 2>/dev/null; then echo leaked; else echo closed; fi"
        let child = try Spawn.supervised(["sh", "-c", script], output: out[1], passing: [given[1]])
        close(out[1]); close(given[1]); close(other[1])
        let reply = readAll(out[0], until: "\n", ms: 500)
        let passed = readAll(given[0], until: "passed", ms: 500)
        close(out[0]); close(given[0]); close(other[0])
        try child.reap()
        #expect(passed.contains("passed"))
        #expect(reply.contains("closed"), "\(reply)")
    }

    /// Several arrive as 3, 4, ... in the order given, even when a source
    /// sits where an earlier one must go. `FDCollider` sets that up: it puts
    /// pipes on 3...8 and passes them highest first (a test runner's low
    /// descriptors belong to whatever else is running, so it can't).
    @Test func severalDescriptorsArriveInOrderWhenSourcesAndTargetsCollide() throws {
        let helper = URL(fileURLWithPath: try Platform.selfExecutable())
            .deletingLastPathComponent().appendingPathComponent("FDCollider").path
        var out: [Int32] = [-1, -1]
        #expect(pipe(&out) == 0)
        _ = fcntl(out[0], F_SETFD, FD_CLOEXEC)
        let child = try Spawn.supervised([helper], output: out[1])
        close(out[1])
        let text = readAll(out[0], until: "fd3\n", ms: 600)
        close(out[0])
        try child.reap()
        #expect(text.split(separator: "\n").map(String.init) == ["fd8", "fd7", "fd6", "fd5", "fd4", "fd3"])
    }

    @Test func aDescriptorBelowThreeCannotBePassed() {
        #expect(throws: SystemError.self) { try Spawn.supervised(["true"], passing: [1]) }
    }

    @Test func moreThanEightDescriptorsCannotBePassed() {
        #expect(throws: SystemError.self) {
            try Spawn.supervised(["true"], passing: Array(repeating: 100, count: 9))
        }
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
        // descriptor closes; allow it half a second.
        var gone = false
        for _ in 0..<50 where !gone {
            gone = kill(pid, 0) == -1 && errno == ESRCH
            if !gone { usleep(10_000) }
        }
        #expect(gone, "the child is still running")
    }

    @Test func anUnknownProgramIsNotForked() {
        #expect(throws: SystemError.self) { _ = try Spawn.supervised(["no-such-program-\(getpid())"]) }
    }

    /// A descriptor some library opened without close-on-exec does not reach
    /// the child: every child closes everything above 2.
    @Test func aDescriptorWithoutCloseOnExecDoesNotLeak() throws {
        var p: [Int32] = [-1, -1]
        #expect(pipe(&p) == 0)          // deliberately not close-on-exec
        defer { close(p[0]); close(p[1]) }
        var q: [Int32] = [-1, -1]
        #expect(pipe(&q) == 0)
        let child = try Spawn.supervised(["sh", "-c", "[ -e /dev/fd/\(p[1]) ] && echo leaked || echo closed"],
                                         output: q[1])
        close(q[1])
        let text = readAll(q[0], until: "\n", ms: 500)
        close(q[0])
        try child.reap()
        #expect(text == "closed\n")
    }
}

@Suite(.serialized) struct TerminalTests {
    @Test func aProgramRunsOnItsOwnTerminalAtTheGivenSize() throws {
        let t = try Spawn.onTerminal(["sh", "-c", "stty size; tty -s && echo has-tty"], rows: 33, columns: 101)
        let text = readAll(t.master.raw, until: "has-tty", ms: 500)
        #expect(text.contains("33 101"), "stty said: \(text)")
        #expect(text.contains("has-tty"))
        let st = try t.reap()     // a supervised child, like any other
        #expect((st >> 8) & 0xff == 0)
    }

    @Test func theDirectoryIsWhereItStarts() throws {
        let t = try Spawn.onTerminal(["sh", "-c", "pwd"], directory: "/tmp")
        let text = readAll(t.master.raw, until: "tmp", ms: 500)
        #expect(text.contains("/tmp"))
        try t.reap()
    }
}

/// The installed handler as an address, comparable on both systems.
private func handlerAddress(_ sa: sigaction) -> UInt {
    #if os(Linux)
    return unsafeBitCast(sa.__sigaction_handler.sa_handler, to: UInt.self)
    #else
    return unsafeBitCast(sa.__sigaction_u.__sa_handler, to: UInt.self)
    #endif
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

    @Test func onAStreamNothingPastTheCapacityIsTaken() throws {
        let (a, b) = socketPair(SOCK_STREAM_VALUE)
        defer { close(a); close(b) }
        try UnixSocket.sendAll(a, [1, 2, 3, 4, 5, 6])
        let got = try UnixSocket.receive(b, capacity: 4, detectOversize: false)
        #expect(got.bytes == [1, 2, 3, 4])
        #expect(!got.truncated)
        #expect(try UnixSocket.readExactly(b, 2) == [5, 6])
    }

    @Test func readExactlyResumesAndReportsAHangUp() throws {
        let (a, b) = socketPair(SOCK_STREAM_VALUE)
        try UnixSocket.sendAll(a, [9])
        close(a)
        #expect(throws: SystemError("read", errno: EPIPE)) { _ = try UnixSocket.readExactly(b, 2) }
        close(b)
    }

    @Test func anAcceptedSocketIsCloseOnExec() throws {
        let l = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        defer { close(l) }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let path = "\(scratchBase)/oto-accept-\(getpid()).sock"
        unlink(path)
        withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: Array(path.utf8) + [0]) }
        let len = socklen_t(MemoryLayout<sockaddr_un>.size)
        #expect(withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(l, $0, len) } } == 0)
        defer { unlink(path) }
        #expect(listen(l, 1) == 0)
        let c = socket(AF_UNIX, SOCK_STREAM_VALUE, 0)
        defer { close(c) }
        #expect(withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(c, $0, len) } } == 0)
        let s = try UnixSocket.accept(l)
        #expect(fcntl(s.raw, F_GETFD) & FD_CLOEXEC != 0)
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
        #expect(waitFor(fd, events: Int16(POLLIN), ms: 500) & Int16(POLLIN) != 0)
        var b: UInt8 = 0
        #expect(read(fd, &b, 1) == 1)
        #expect(Int32(b) == SIGUSR1)

        // A second call adds to the same pipe: the first read end must stay
        // valid (it used to be closed and replaced under its owner).
        let again = try Platform.signalPipe([SIGUSR2])
        #expect(again == fd)
        kill(getpid(), SIGUSR2)
        #expect(waitFor(fd, events: Int16(POLLIN), ms: 500) & Int16(POLLIN) != 0)
        #expect(read(fd, &b, 1) == 1)
        #expect(Int32(b) == SIGUSR2)
    }

    @Test func aFailedSignalPipeChangesNothing() {
        // SIGKILL cannot be caught: the call fails, and SIGHUP's handler,
        // installed by the same call before it, is put back.
        var before = sigaction()
        sigaction(SIGHUP, nil, &before)
        #expect(throws: SystemError.self) { _ = try Platform.signalPipe([SIGHUP, SIGKILL]) }
        var after = sigaction()
        sigaction(SIGHUP, nil, &after)
        #expect(handlerAddress(before) == handlerAddress(after))
    }

    @Test func realtimeIsRefusedOrGrantedNeverCrashes() {
        do { try Platform.requestRealtime(priority: 31) } catch { #expect(error.errno == EPERM || error.errno == EINVAL) }
        #expect(throws: SystemError.self) { try Platform.requestRealtime(priority: 99) }
    }
}

@Suite struct MountTests {
    /// The root is always mounted.
    @Test func theMountedVolumesIncludeTheRoot() {
        let mounts = Platform.mountPoints()
        #expect(mounts.contains(Array("/".utf8)))
        #expect(mounts.allSatisfy { $0.first == UInt8(ascii: "/") && !$0.contains(0) })
    }
}

@Suite struct ProcessListTests {
    private func parse(_ stat: String, uid: String = "1000\t1000\t1001\t1000", uptime: UInt64 = 0) -> ProcessRecord? {
        Platform.parseProc(stat: Array(stat.utf8), status: Array("Name:\tx\nUmask:\t0022\nUid:\t\(uid)\nGid:\t1\t1\t1\t1\n".utf8),
                           uptimeMilliseconds: uptime, ticksPerSecond: 100, pageSize: 4096)
    }
    // pid (comm) state ppid pgrp session tty tpgid flags minflt cminflt majflt cmajflt utime stime
    // cutime cstime priority nice threads itrealvalue starttime vsize rss
    private let fields = "S 1 171 171 0 -1 4194560 100 0 0 0 300 200 0 0 20 0 1 0 1000 54740000 2735"

    @Test func aLinuxStatLineIsRead() throws {
        let p = try #require(parse("171 (Window Manager) \(fields) 18446744073709551615 0 0", uptime: 20_000))
        #expect(p.pid == 171 && p.parent == 1 && p.group == 171)
        #expect(p.name == "Window Manager" && p.state == .sleeping)
        #expect(p.user == 1000 && p.savedUser == 1001)
        #expect(p.cpuMilliseconds == 5000, "300 + 200 ticks at 100 a second")
        #expect(p.virtualBytes == 54_740_000 && p.residentBytes == 2735 * 4096)
        // Up 20 s, started at tick 1000 (10 s): 5 s of CPU in 10 s.
        #expect(abs(p.cpuFraction - 0.5) < 1e-9)
    }

    @Test func aNameWithParenthesesAndSpacesIsKeptWhole() throws {
        let p = try #require(parse("42 (a) b) (c) \(fields)"))
        #expect(p.name == "a) b) (c")
        #expect(p.pid == 42 && p.state == .sleeping && p.parent == 1)
    }

    @Test func aLongNameIsCutNotOverrun() throws {
        let p = try #require(parse("7 (\(String(repeating: "n", count: 200))) \(fields)"))
        #expect(p.name.utf8.count == 63)
    }

    @Test func whatIsNotAStatLineIsRefused() {
        #expect(parse("") == nil)
        #expect(parse("12 no parentheses at all") == nil)
        #expect(parse("12 (x) S 1 2") == nil, "too few fields")
        #expect(parse("x (y) \(fields)") == nil, "no pid")
        #expect(parse("1 (x) \(fields)", uid: "nope") == nil)
    }

    @Test func theProcessesIncludeThisOne() throws {
        let all = try #require(Platform.processes())
        let me = try #require(all.first { $0.pid == getpid() })
        #expect(me.user == getuid() && me.parent == getppid())
        #expect(me.residentBytes > 0 && me.virtualBytes >= me.residentBytes)
        #expect(!me.name.isEmpty)
        #expect(Platform.physicalMemory() > me.residentBytes)
        #expect(!Platform.userName(getuid()).isEmpty)
    }
}
