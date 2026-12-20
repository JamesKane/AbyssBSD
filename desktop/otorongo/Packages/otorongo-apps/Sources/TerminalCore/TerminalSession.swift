// SPDX-License-Identifier: BSD-2-Clause
//
// A shell on a pseudo-terminal, and the screen its output draws (PHASE5 T5).
//
// The session owns the emulator's `Screen`, the program on its pty and the
// run loop's interest in it: a read source on the pty's master, on the main
// queue, feeds what the program writes to the screen; keys and pastes go the
// other way through `send`. Nothing here draws: the view watches
// `onChange`, which fires once per batch of output however many reads made it.
//
// The end of the program is the master's: Linux reports EIO and FreeBSD zero
// bytes once the last descriptor on the tty's far side is closed, and either
// ends the session. Closing a session drops its process handle, which kills a
// program still running (`Spawn.Child`).

@_spi(Otorongo) import OtoPlatform
import Foundation
import TerminalEngine
#if canImport(Glibc)
import Glibc
#endif

/// A dispatch source's handler may not capture the session itself without keeping
/// it alive; this holds it weakly and is only read on the main thread.
private final class Weak: @unchecked Sendable {
    weak var session: TerminalSession?
    init(_ s: TerminalSession) { session = s }
}

@MainActor
public final class TerminalSession {
    public private(set) var screen: Screen
    public private(set) var isRunning = false
    /// The program's `waitpid` status, once it has ended.
    public private(set) var exitStatus: Int32?
    /// The tty's name as the system gives it (`/dev/pts/3`), for a title.
    public private(set) var ttyName = ""
    /// What the program was started as, and where (the inspector's Shell pane).
    public private(set) var command: [String] = []
    public private(set) var directory: String?
    /// The program's process ID while it runs.
    public var processID: Int32? { isRunning ? process?.pid : nil }
    /// Output arrived, or the screen's size changed.
    public var onChange: (() -> Void)?
    /// The program ended.
    public var onExit: ((Int32) -> Void)?

    private var process: Spawn.TerminalProcess?
    private var master: Int32 = -1
    private var reader: (any DispatchSourceRead)?
    private var writer: (any DispatchSourceWrite)?
    private var pending: [UInt8] = []

    public init(rows: Int = 24, columns: Int = 80) {
        screen = Screen(rows: rows, cols: columns)
    }

    /// What a program on this terminal is told it talks to.
    public static let environment = ["TERM": "xterm-256color", "COLORTERM": "truecolor"]

    /// Run `command` on a new pty at the screen's size.
    public func start(command: [String], environment: [String: String] = [:], directory: String? = nil) throws {
        precondition(!isRunning && process == nil, "a session runs one program")
        self.command = command
        self.directory = directory
        var env = Self.environment
        env.merge(environment) { _, new in new }
        let p = try Spawn.onTerminal(command, environment: env, directory: directory,
                                     rows: UInt16(clamping: screen.rows), columns: UInt16(clamping: screen.cols))
        master = p.master.raw
        ttyName = Spawn.terminalName(master) ?? ""
        process = consume p
        isRunning = true
        guard let source = TerminalSession.readSource(master: master) else { return }
        let box = Weak(self)
        source.setEventHandler { MainActor.assumeIsolated { _ = box.session?.pump() } }
        source.resume()
        reader = source
    }

    /// A dispatch source on a descriptor of its own (a duplicate of the master), closed when its cancel has run: cancelling is
    /// asynchronous, the master is closed at once when the session ends, and libdispatch complains ("BUG in libdispatch
    /// client: kevent delete: Bad file descriptor", seen in the AbyssBSD guest) when a source outlives its descriptor.
    private static func readSource(master: Int32) -> DispatchSourceRead? {
        let own = fcntl(master, F_DUPFD_CLOEXEC, 0)
        guard own >= 0 else { return nil }
        let source = DispatchSource.makeReadSource(fileDescriptor: own, queue: .main)
        source.setCancelHandler { closeDescriptor(own) }
        return source
    }

    private static func writeSource(master: Int32) -> DispatchSourceWrite? {
        let own = fcntl(master, F_DUPFD_CLOEXEC, 0)
        guard own >= 0 else { return nil }
        let source = DispatchSource.makeWriteSource(fileDescriptor: own, queue: .main)
        source.setCancelHandler { closeDescriptor(own) }
        return source
    }

    /// The user's shell as a login shell, or `/bin/sh`.
    public static func defaultShell() -> [String] {
        let shell = ProcessInfo.processInfo.environment["SHELL"] ?? ""
        let usable = shell.hasPrefix("/") && (unsafe access(shell, X_OK)) == 0
        return [usable ? shell : "/bin/sh", "-l"]
    }

    // MARK: Output

    /// Read what the program has written, feed it to the screen and answer
    /// what it asked (cursor position, device attributes). `timeout`
    /// milliseconds: wait that long for the first bytes (a test's; the run
    /// loop passes 0). Returns whether anything arrived.
    @discardableResult
    public func pump(timeout: Int32 = 0) -> Bool {
        guard master >= 0 else { return false }
        if timeout > 0 {
            var p = pollfd(fd: master, events: Int16(POLLIN), revents: 0)
            guard unsafe poll(&p, 1, timeout) > 0 else { return false }
        }
        var got = false
        var buffer = [UInt8](repeating: 0, count: 65536)
        readLoop: while true {
            let n = unsafe buffer.withUnsafeMutableBytes { unsafe read(master, $0.baseAddress, $0.count) }
            if n > 0 {
                screen.feed(buffer[0..<n])
                got = true
                // Read on to EAGAIN or the hang-up: the source reports an edge, so stopping at a short read can
                // swallow the hang-up that arrived with the last bytes, and the shell would never be reaped.
            } else if n == 0 || (n < 0 && errno == EIO) {
                finish(); break readLoop
            } else {
                break readLoop                                       // EAGAIN, or an error we cannot mend
            }
        }
        if !screen.responses.isEmpty {
            let reply = screen.responses
            screen.responses = []
            send(reply)
        }
        if got { onChange?() }
        return got
    }

    /// Show `bytes` as if the program had written them (the scene's, and
    /// "[Process completed]").
    public func display(_ bytes: [UInt8]) {
        screen.feed(bytes)
        onChange?()
    }

    private func finish() {
        guard isRunning else { return }
        isRunning = false
        reader?.cancel(); reader = nil
        writer?.cancel(); writer = nil
        var status: Int32 = 0
        if let p = process.take() {
            try? p.child.signal(SIGHUP)
            status = (try? p.reap()) ?? 0
        }
        master = -1
        exitStatus = status
        onExit?(status)
    }

    // MARK: Input

    /// Send bytes to the program: keys, a paste, the terminal's replies.
    public func send(_ bytes: [UInt8]) {
        guard isRunning, !bytes.isEmpty else { return }
        if !pending.isEmpty { pending.append(contentsOf: bytes); return }
        let n = unsafe bytes.withUnsafeBytes { unsafe write(master, $0.baseAddress, $0.count) }
        let written = max(0, n)
        if written < bytes.count {
            pending.append(contentsOf: bytes[written...])
            armWriter()
        }
    }

    private func armWriter() {
        guard writer == nil, master >= 0 else { return }
        guard let source = TerminalSession.writeSource(master: master) else { return }
        let box = Weak(self)
        source.setEventHandler { MainActor.assumeIsolated { box.session?.flush() } }
        source.resume()
        writer = source
    }

    private func flush() {
        guard master >= 0 else { return }
        let n = unsafe pending.withUnsafeBytes { unsafe write(master, $0.baseAddress, $0.count) }
        if n > 0 { pending.removeFirst(n) }
        if pending.isEmpty || (n < 0 && errno != EAGAIN) {
            pending.removeAll()
            writer?.cancel(); writer = nil
        }
    }

    // MARK: Size and history

    public func resize(rows: Int, columns: Int) {
        guard rows != screen.rows || columns != screen.cols else { return }
        screen.resize(rows: rows, cols: columns)
        if master >= 0 { try? Spawn.resizeTerminal(master, rows: UInt16(clamping: rows), columns: UInt16(clamping: columns)) }
        onChange?()
    }

    /// How many lines of history to keep (the inspector's Buffer pane).
    public var scrollbackLimit: Int {
        get { screen.scrollbackLimit }
        set { screen.setScrollbackLimit(newValue); onChange?() }
    }

    public func clearScrollback() {
        screen.clearScrollback()
        onChange?()
    }

    /// End the session now: a program still running is killed.
    public func close() {
        reader?.cancel(); reader = nil
        writer?.cancel(); writer = nil
        process = nil
        master = -1
        isRunning = false
    }
}

/// `close(2)`, from outside `TerminalSession`, whose own `close()` hides it.
private func closeDescriptor(_ fd: Int32) { _ = close(fd) }
