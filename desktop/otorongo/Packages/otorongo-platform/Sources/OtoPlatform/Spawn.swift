// SPDX-License-Identifier: BSD-2-Clause
//
// Spawn: the one way Otorongo starts programs.
//
// **After `fork` a child may only make async-signal-safe calls** until it
// execs (ADE HANDOFF §2.25). So nothing here forks in Swift:
//  - `run` (for a program's output) uses `posix_spawn`, whose child is libc's;
//  - `detached`, `supervised` and `onTerminal` build everything they need
//    here (the absolute path, argv, envp) and hand it to COtoPlatform, whose
//    children call only async-signal-safe functions.
//
// Every child starts with every signal at its default and none blocked, and
// with no descriptors but 0, 1 and 2: an ignored or blocked signal survives
// exec (found in P1.2: a child that could not be terminated), and so does a
// descriptor some library opened without close-on-exec.
//
// Imported from ADE's de/spawn (e329b0c2^, BACKLOG S.2 and S.3). Changes:
// detached spawning moved into C; supervised children (from ADE's cproc)
// and pseudo-terminal spawning (from ADE's cplatform) added here, so that
// all six of ADE's fork paths are now these four.

internal import COtoPlatform
#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum Spawn {
    /// Turn a command into an absolute executable path: a command with a
    /// slash names a file (relative to the current directory unless it
    /// starts with one), otherwise it is searched along `path` (default
    /// `$PATH`). nil when nothing executable is found. Called in the parent,
    /// so a child never searches (and never needs `execvpe`, which FreeBSD
    /// lacks).
    public static func resolveExecutable(_ command: String, path: String? = nil) -> String? {
        guard !command.isEmpty else { return nil }
        if command.contains("/") { return isExecutableFile(command) ? absolute(command) : nil }
        let search = unsafe path ?? getenv("PATH").map { unsafe String(cString: $0) } ?? "/usr/bin:/bin"
        for dir in search.split(separator: ":", omittingEmptySubsequences: true) {
            let candidate = dir.hasSuffix("/") ? "\(dir)\(command)" : "\(dir)/\(command)"
            if isExecutableFile(candidate) { return absolute(candidate) }
        }
        return nil
    }

    /// The pieces a C spawner needs, built before any fork.
    private struct Prepared: ~Copyable {
        let path: CStringArray     // one element: the absolute path
        let argv: CStringArray
        let envp: CStringArray
    }

    private static func prepare(_ argv: [String], environment: [String: String],
                                removing: Set<String> = []) throws(SystemError) -> Prepared {
        guard let first = argv.first, let exe = resolveExecutable(first) else {
            throw SystemError("spawn \(argv.first ?? "")", errno: ENOENT)
        }
        guard let path = CStringArray([exe]), let args = CStringArray(argv),
              let env = CStringArray(environmentBlock(adding: environment, removing: removing)) else {
            throw SystemError("spawn \(first): a NUL in an argument or the environment", errno: EINVAL)
        }
        return Prepared(path: path, argv: args, envp: env)
    }

    private static func withPrepared<R>(_ p: borrowing Prepared,
                                        _ body: (UnsafeMutablePointer<CChar>, UnsafePointer<UnsafeMutablePointer<CChar>?>,
                                                 UnsafePointer<UnsafeMutablePointer<CChar>?>) -> R) -> R {
        unsafe p.path.withPointer { path in
            unsafe p.argv.withPointer { a in
                unsafe p.envp.withPointer { e in unsafe body(path[0]!, a, e) }
            }
        }
    }

    // MARK: - Detached

    /// Run `argv` detached: in a new session, reparented to init, never ours
    /// to reap. (A compositor that collected a zombie every time someone
    /// pressed a volume key would leak slowly.) Returns its pid once it has
    /// exec'd. Throws when the program cannot be found (ENOENT), or the fork,
    /// the change of directory or the exec fails. It gets our environment
    /// without the variables in `removing`, with `environment` over it, and
    /// starts in `directory` (ours when nil).
    @discardableResult
    public static func detached(_ argv: [String], environment: [String: String] = [:], removing: Set<String> = [],
                                directory: String? = nil) throws(SystemError) -> Int32 {
        let p = try prepare(argv, environment: environment, removing: removing)
        var pid: Int32 = -1
        let rc: Int32
        if let directory {
            guard let cwd = CStringArray([directory]) else { throw SystemError("spawn \(argv[0])", errno: EINVAL) }
            rc = unsafe withPrepared(p) { path, a, e in
                unsafe cwd.withPointer { d in unsafe oto_spawn_detached(path, a, e, d[0], &pid) }
            }
        } else {
            rc = unsafe withPrepared(p) { path, a, e in unsafe oto_spawn_detached(path, a, e, nil, &pid) }
        }
        guard rc == 0 else { throw SystemError.last("spawn \(argv[0])") }
        return pid
    }

    // MARK: - Supervised

    /// A child whose exit is a readable descriptor, for a run loop to watch.
    /// FreeBSD: a pdfork process descriptor. Linux: a pidfd.
    ///
    /// Noncopyable: there is one handle, and `reap()` consumes it. A handle
    /// dropped without reaping kills a running child and leaves no zombie.
    public struct Child: ~Copyable {
        /// Poll this for `exitEvents` (or any of POLLIN|POLLHUP|POLLERR).
        /// Never close it: it belongs to the handle.
        public let descriptor: Int32
        public let pid: Int32

        fileprivate init(_ c: oto_child) {
            descriptor = c.fd
            pid = c.pid
        }

        private var handle: oto_child { oto_child(fd: descriptor, pid: pid) }

        /// The poll(2) event this platform raises on exit.
        public static var exitEvents: Int16 { Int16(oto_child_exit_events()) }

        public func signal(_ sig: Int32) throws(SystemError) {
            var c = handle
            guard unsafe oto_child_signal(&c, sig) == 0 else { throw SystemError.last("signal") }
        }

        /// Wait for the child to exit, then release the handle. Returns the
        /// raw `waitpid` status. Blocks while the child runs, so signal it
        /// first to stop it.
        @discardableResult
        public consuming func reap() throws(SystemError) -> Int32 {
            var c = handle, status: Int32 = 0
            let rc = unsafe oto_child_reap(&c, &status)
            let e = errno
            discard self            // reaped or not, the descriptor is closed
            guard rc == 0 else { throw SystemError("waitpid", errno: e) }
            return status
        }

        deinit {
            // Never leave a zombie or a descriptor behind; a child still
            // running is killed.
            var c = handle
            unsafe oto_child_release(&c)
        }
    }

    /// Start `argv` as a supervised child. When `output` is given, the
    /// child's stdout and stderr go there. The child has the descriptors in
    /// `passing` (each 3 or more, at most 8) as 3, 4, ... in that order;
    /// every other descriptor above 2 is closed in the child, as always.
    public static func supervised(_ argv: [String], environment: [String: String] = [:],
                                  output: Int32? = nil, passing: [Int32] = []) throws(SystemError) -> Child {
        let p = try prepare(argv, environment: environment)
        var c = oto_child(fd: -1, pid: -1)
        let rc = unsafe withPrepared(p) { path, a, e in
            unsafe passing.withUnsafeBufferPointer { fds in
                unsafe oto_child_spawn(path, a, e, output ?? -1, fds.baseAddress, Int32(fds.count), &c)
            }
        }
        guard rc == 0 else { throw SystemError.last("spawn") }
        return Child(c)
    }

    // MARK: - On a pseudo-terminal

    /// A program on a new pseudo-terminal: what Terminal runs a shell on.
    /// Both parts are owned: `master` is closed when the value goes, and the
    /// program is a supervised `Child` (reap it with `child.reap()`).
    public struct TerminalProcess: ~Copyable {
        /// Close-on-exec and non-blocking.
        public let master: OwnedFD
        public let child: Child
        public var pid: Int32 { child.pid }

        /// Wait for the program to exit, then close the master. Returns the
        /// raw `waitpid` status. Read the master to its end first: a program
        /// blocked writing to a full terminal never exits.
        @discardableResult
        public consuming func reap() throws(SystemError) -> Int32 {
            try child.reap()
        }
    }

    public static func onTerminal(_ argv: [String], environment: [String: String] = [:],
                                  directory: String? = nil, rows: UInt16 = 24,
                                  columns: UInt16 = 80) throws(SystemError) -> TerminalProcess {
        let p = try prepare(argv, environment: environment)
        var master: Int32 = -1
        var c = oto_child(fd: -1, pid: -1)
        let rc: Int32
        if let directory {
            guard let cwd = CStringArray([directory]) else { throw SystemError("pty spawn", errno: EINVAL) }
            rc = unsafe withPrepared(p) { path, a, e in
                unsafe cwd.withPointer { d in unsafe oto_pty_spawn(path, a, e, d[0], rows, columns, &master, &c) }
            }
        } else {
            rc = unsafe withPrepared(p) { path, a, e in unsafe oto_pty_spawn(path, a, e, nil, rows, columns, &master, &c) }
        }
        guard rc == 0 else { throw SystemError.last("pty spawn") }
        return TerminalProcess(master: OwnedFD(master), child: Child(c))
    }

    /// The name of a terminal's slave side (`/dev/pts/3`), for a title; nil if the system won't say.
    public static func terminalName(_ master: Int32) -> String? {
        var buffer = [CChar](repeating: 0, count: 128)
        guard unsafe oto_pty_name(master, &buffer, buffer.count) == 0 else { return nil }
        return unsafe String(cString: buffer)
    }

    /// Tell a terminal its new size; the kernel sends SIGWINCH.
    public static func resizeTerminal(_ master: Int32, rows: UInt16, columns: UInt16) throws(SystemError) {
        guard oto_pty_resize(master, rows, columns) == 0 else { throw SystemError.last("TIOCSWINSZ") }
    }

    // MARK: - Running a program for its output

    /// Where a child's stderr goes.
    public enum ErrorOutput: Sendable {
        /// Captured on its own, in `Result.stderr` — to quote, never to parse.
        case capture
        /// Into the same pipe as stdout, in order, in `Result.stdout`.
        case merge
        /// Left as ours.
        case inherit
    }

    /// Why `run` has no exit status to report.
    public enum Failure: Error, Equatable, Sendable, CustomStringConvertible {
        /// The command was not found (the shell's 127).
        case notFound(String)
        /// It could not be started: a pipe, the spawn itself, a bad argument.
        case notStarted(SystemError)
        /// It ran, but its status could not be collected (`waitpid` failed:
        /// SIGCHLD ignored, or another reaper took it). Its output is kept.
        case statusLost(SystemError)

        public var description: String {
            switch self {
            case .notFound(let c): "\(c): not found"
            case .notStarted(let e): e.description
            case .statusLost(let e): e.description
            }
        }
    }

    /// What a finished program left behind.
    public struct Result: Sendable {
        /// The raw `waitpid` status, or nil when there is none (`failure`).
        public let rawStatus: Int32?
        public let stdout: [UInt8]
        public let stderr: [UInt8]
        /// Why there is no status, when there is none.
        public let failure: Failure?

        /// Its exit code, if it exited rather than being killed.
        public var exitCode: Int32? {
            guard let s = rawStatus, s & 0x7f == 0 else { return nil }
            return (s >> 8) & 0xff
        }
        /// The signal that killed it, if one did.
        public var signal: Int32? {
            guard let s = rawStatus, s & 0x7f != 0 else { return nil }
            return s & 0x7f
        }
        /// One number, the shell's convention: the exit code, 128 + a
        /// signal, 127 when the program was not found, -1 otherwise.
        public var code: Int32 {
            if let e = exitCode { return e }
            if let g = signal { return 128 + g }
            if case .notFound = failure { return 127 }
            return -1
        }
        public var succeeded: Bool { exitCode == 0 }
        public var stdoutText: String { String(decoding: stdout, as: UTF8.self) }
        public var stderrText: String { String(decoding: stderr, as: UTF8.self) }
    }

    /// Run `argv` to completion and collect what it printed.
    ///
    /// - stdin is `input` when given, `/dev/null` otherwise — a program that
    ///   decides to ask a question must not hang its caller on a terminal
    ///   nobody is looking at;
    /// - input, stdout and stderr are serviced by **one `poll` loop**, and
    ///   the input is written without blocking, so a child that fills one
    ///   pipe while its parent waits on another cannot deadlock them both
    ///   (`fathom` read stdout to the end before stderr);
    /// - the first `limit` bytes of each stream are kept and **the rest is
    ///   read and dropped**, so a chatty program runs to its real end rather
    ///   than dying of SIGPIPE with a misleading status (the installer closed
    ///   the pipe at 8 KiB);
    /// - SIGPIPE is blocked while writing input, so a child that exits
    ///   without reading cannot kill the caller.
    public static func run(_ argv: [String], input: [UInt8]? = nil,
                           stderr errors: ErrorOutput = .capture,
                           environment: [String: String] = [:],
                           limit: Int = 1 << 20) -> Result {
        func never(_ why: Failure) -> Result {
            Result(rawStatus: nil, stdout: [], stderr: [], failure: why)
        }
        guard let first = argv.first else { return never(.notStarted(SystemError("spawn", errno: EINVAL))) }
        guard let exe = resolveExecutable(first) else { return never(.notFound(first)) }
        guard let args = CStringArray(argv), let env = CStringArray(environmentBlock(adding: environment)) else {
            return never(.notStarted(SystemError("spawn \(first)", errno: EINVAL)))
        }

        // Close-on-exec from birth, so they leak into nothing else we start
        // meanwhile; dup2 clears the flag on the child's copies.
        var outP: [Int32] = [-1, -1], errP: [Int32] = [-1, -1], inP: [Int32] = [-1, -1]
        func closeAll() { for fd in outP + errP + inP where fd >= 0 { close(fd) } }
        guard unsafe oto_pipe_cloexec(&outP) == 0 else { return never(.notStarted(.last("pipe"))) }
        if errors == .capture, unsafe oto_pipe_cloexec(&errP) != 0 { closeAll(); return never(.notStarted(.last("pipe"))) }
        if input != nil, unsafe oto_pipe_cloexec(&inP) != 0 { closeAll(); return never(.notStarted(.last("pipe"))) }
        // Our end of stdin is non-blocking: a write may only take what fits.
        if inP[1] >= 0 { _ = fcntl(inP[1], F_SETFL, fcntl(inP[1], F_GETFL) | O_NONBLOCK) }

        // A struct on Linux, a pointer on FreeBSD.
        #if os(Linux)
        var fa = unsafe posix_spawn_file_actions_t()
        var attr = posix_spawnattr_t()
        #else
        var fa: posix_spawn_file_actions_t? = nil
        var attr: posix_spawnattr_t? = nil
        #endif
        unsafe posix_spawn_file_actions_init(&fa)
        defer { unsafe posix_spawn_file_actions_destroy(&fa) }
        if inP[0] >= 0 {
            unsafe posix_spawn_file_actions_adddup2(&fa, inP[0], 0)
        } else {
            unsafe posix_spawn_file_actions_addopen(&fa, 0, "/dev/null", O_RDONLY, 0)
        }
        unsafe posix_spawn_file_actions_adddup2(&fa, outP[1], 1)
        switch errors {
        case .capture: unsafe posix_spawn_file_actions_adddup2(&fa, errP[1], 2)
        case .merge:   unsafe posix_spawn_file_actions_adddup2(&fa, outP[1], 2)
        case .inherit: break
        }
        // Best effort: where the action is missing, our own descriptors are
        // close-on-exec anyway.
        _ = unsafe oto_spawn_file_actions_closefrom(&fa, 3)

        // Every signal at its default and none blocked, whatever the calling
        // thread has: the C spawners' child_default_signals, for posix_spawn.
        unsafe posix_spawnattr_init(&attr)
        defer { unsafe posix_spawnattr_destroy(&attr) }
        var none = sigset_t(), all = sigset_t()
        unsafe sigemptyset(&none)
        unsafe sigfillset(&all)
        unsafe sigdelset(&all, SIGKILL)
        unsafe sigdelset(&all, SIGSTOP)
        unsafe posix_spawnattr_setsigmask(&attr, &none)
        unsafe posix_spawnattr_setsigdefault(&attr, &all)
        unsafe posix_spawnattr_setflags(&attr, Int16(POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF))

        var pid: pid_t = 0
        // posix_spawn's argv is `char *const []`; the strings are ours and it
        // does not write them, so the const-ness is only in the spelling.
        let rc = unsafe args.withPointer { a in
            unsafe env.withPointer { e in
                unsafe posix_spawn(&pid, exe, &fa, &attr, a, e)
            }
        }
        // The child's ends are the child's now.
        for fd in [outP[1], errP[1], inP[0]] where fd >= 0 { close(fd) }
        guard rc == 0 else {
            for fd in [outP[0], errP[0], inP[1]] where fd >= 0 { close(fd) }
            return never(.notStarted(SystemError(exe, errno: rc)))
        }

        var out: [UInt8] = [], err: [UInt8] = []
        pump(read: outP[0], errP[0], into: &out, &err, limit: limit,
             write: inP[1], input: input ?? [])

        switch waitForExit(pid) {
        case .success(let status):
            return Result(rawStatus: status, stdout: out, stderr: err, failure: nil)
        case .failure(let e):
            return Result(rawStatus: nil, stdout: out, stderr: err, failure: .statusLost(e))
        }
    }

    /// `waitpid` for `pid`, resuming EINTR: its raw status, or why not.
    static func waitForExit(_ pid: pid_t) -> Swift.Result<Int32, SystemError> {
        var status: Int32 = 0
        while unsafe waitpid(pid, &status, 0) < 0 {
            if errno != EINTR { return .failure(.last("waitpid")) }
        }
        return .success(status)
    }

    /// The loop: write `input`, read both streams, until both are at EOF.
    /// Every descriptor passed in is closed by the time it returns. `inFd`
    /// must be non-blocking: after POLLOUT a pipe promises room for
    /// PIPE_BUF bytes, not for a whole chunk, and a blocking write that
    /// waits for the rest while the child waits for us to read is a
    /// deadlock.
    private static func pump(read outFd: Int32, _ errFd: Int32,
                             into out: inout [UInt8], _ err: inout [UInt8], limit: Int,
                             write inFd: Int32, input: [UInt8]) {
        var outFd = outFd, errFd = errFd, inFd = inFd
        var written = 0
        if inFd >= 0 && input.isEmpty { close(inFd); inFd = -1 }

        // SIGPIPE, blocked for this thread while we write; a pipe the child
        // closed early is then EPIPE, and any SIGPIPE it raised is consumed
        // before the old mask is put back.
        var block = sigset_t(), old = sigset_t()
        unsafe sigemptyset(&block); unsafe sigaddset(&block, SIGPIPE)
        var wasPending = sigset_t()
        unsafe sigpending(&wasPending)
        let pipeWasPending = unsafe sigismember(&wasPending, SIGPIPE) == 1
        unsafe pthread_sigmask(SIG_BLOCK, &block, &old)
        defer {
            var pending = sigset_t()
            unsafe sigpending(&pending)
            if unsafe !pipeWasPending && sigismember(&pending, SIGPIPE) == 1 {
                var zero = timespec(tv_sec: 0, tv_nsec: 0)
                _ = unsafe sigtimedwait(&block, nil, &zero)
            }
            unsafe pthread_sigmask(SIG_SETMASK, &old, nil)
        }

        let chunkSize = 16384
        func drain(_ fd: inout Int32, into buf: inout [UInt8]) {
            let room = max(0, limit - buf.count)
            if room == 0 {
                // Past the limit: read and drop, into a scratch buffer.
                let n = unsafe withUnsafeTemporaryAllocation(of: UInt8.self, capacity: chunkSize) {
                    unsafe read(fd, $0.baseAddress, $0.count)
                }
                if n == 0 || (n < 0 && errno != EINTR && errno != EAGAIN) { close(fd); fd = -1 }
                return
            }
            // Read straight into the array's spare capacity: no zero fill,
            // no copy.
            let want = min(chunkSize, room)
            var n = 0
            unsafe buf.append(contentsOf: [UInt8](unsafeUninitializedCapacity: want) { b, count in
                n = unsafe read(fd, b.baseAddress, want)
                count = max(n, 0)
            })
            if n == 0 || (n < 0 && errno != EINTR && errno != EAGAIN) { close(fd); fd = -1 }
        }

        while outFd >= 0 || errFd >= 0 {
            var fds: [pollfd] = []
            if outFd >= 0 { fds.append(pollfd(fd: outFd, events: Int16(POLLIN), revents: 0)) }
            if errFd >= 0 { fds.append(pollfd(fd: errFd, events: Int16(POLLIN), revents: 0)) }
            if inFd >= 0 { fds.append(pollfd(fd: inFd, events: Int16(POLLOUT), revents: 0)) }
            let r = unsafe fds.withUnsafeMutableBufferPointer { unsafe poll($0.baseAddress, nfds_t($0.count), -1) }
            if r < 0 { if errno == EINTR { continue }; break }
            for p in fds where p.revents != 0 {
                if p.fd == outFd { drain(&outFd, into: &out) }
                else if p.fd == errFd { drain(&errFd, into: &err) }
                else if p.fd == inFd {
                    let n = unsafe input.withUnsafeBytes {
                        unsafe write(inFd, $0.baseAddress! + written, min(input.count - written, chunkSize))
                    }
                    if n > 0 { written += n }
                    if n < 0 && (errno == EINTR || errno == EAGAIN) { continue }
                    if n <= 0 || written >= input.count { close(inFd); inFd = -1 }
                }
            }
        }
        for fd in [outFd, errFd, inFd] where fd >= 0 { close(fd) }
    }

    /// `environ` as `KEY=VALUE` byte strings, with `extra` added or
    /// overriding. Bytes, not `String`: a variable that is not UTF-8 is
    /// passed on unchanged rather than with U+FFFD in it.
    public static func environmentBlock(adding extra: [String: String] = [:],
                                        removing: Set<String> = []) -> [[UInt8]] {
        let overridden = Set(extra.keys.map { Array($0.utf8) }).union(removing.map { Array($0.utf8) })
        var out: [[UInt8]] = []
        var i = 0
        while let entry = unsafe environ[i] {
            let bytes = unsafe Array(UnsafeRawBufferPointer(start: entry, count: strlen(entry)))
            let key = bytes.prefix { $0 != UInt8(ascii: "=") }
            if !overridden.contains(Array(key)) { out.append(bytes) }
            i += 1
        }
        for k in extra.keys.sorted() { out.append(Array("\(k)=\(extra[k]!)".utf8)) }
        return out
    }

    private static func absolute(_ p: String) -> String? {
        if p.hasPrefix("/") { return p }
        guard let cwd = unsafe getcwd(nil, 0) else { return nil }
        defer { unsafe free(cwd) }
        let dir = unsafe String(cString: cwd)
        return dir.hasSuffix("/") ? dir + p : dir + "/" + p
    }

    private static func isExecutableFile(_ p: String) -> Bool {
        var st = stat()
        guard unsafe stat(p, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else { return false }
        return unsafe access(p, X_OK) == 0
    }
}
