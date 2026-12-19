// SPDX-License-Identifier: BSD-2-Clause
//
// A headless WindowServer and an AppKit app, each its own process, with
// virtual input and the WindowServer's capture. The binaries come from the
// sibling packages' builds; a test that can't find one skips and says so.

import Foundation
#if canImport(Glibc)
import Glibc
#endif

import Testing

/// One session at a time: each test here starts its own window server and applications, and their frame-rate and
/// focus waits miss their bounds when nine suites do that at once (a debug build on 12 cores: about half the runs
/// failed four tests). The suites sit in this one; swift-testing runs a serialized suite's tests, nested suites
/// included, one after the other.
@Suite(.serialized) enum Sessions {}

enum Binaries {
    static let packages = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent()

    static func find(_ package: String, _ name: String) -> String? {
        for config in ["debug", "release"] {
            let p = packages.appendingPathComponent("\(package)/.build/\(config)/\(name)").path
            if FileManager.default.isExecutableFile(atPath: p) { return p }
        }
        return nil
    }

    static let windowServer = find("otorongo-windowserver", "WindowServer")
    static let vpointer = find("otorongo-windowserver", "oto-vpointer")
    static let vkeyboard = find("otorongo-windowserver", "oto-vkeyboard")
    static let app = find("otorongo-integration", "IntegrationApp")
    static let currencyConverter = find("otorongo-samples", "CurrencyConverter")
    static let shellWatch = find("otorongo-windowserver", "oto-shellwatch")
    static let menuBar = find("otorongo-shell", "SystemUIServer")
    static let notifyd = find("otorongo-services", "notifyd")
    static let lsd = find("otorongo-services", "lsd")
    /// A small C client with one window, quick to start.
    static let present = find("otorongo-windowserver", "oto-present")

    /// Why the tests can't run, or nil when they can.
    static var missing: String? {
        let need = [("WindowServer", windowServer), ("oto-vpointer", vpointer), ("oto-vkeyboard", vkeyboard),
                    ("IntegrationApp", app)]
        let gone = need.filter { $0.1 == nil }.map(\.0)
        return gone.isEmpty ? nil : "not built: \(gone.joined(separator: ", ")) (build otorongo-windowserver first)"
    }
}

/// The one thread these tests start processes on, and `awaitExit` is how they
/// wait for them. On FreeBSD (swift6 6.4.0) the test runner now and then ends,
/// trapped in Foundation as it makes a thread's run loop (`__CFRunLoopCreate`),
/// which `Process.run()` and `waitUntilExit()` each do for the calling thread;
/// tests run on many, and starting one at a time did not stop it. This thread
/// makes its run loop once.
private final class Starter: @unchecked Sendable {
    static let shared = Starter()
    private let lock = NSLock()
    private let asked = DispatchSemaphore(value: 0), done = DispatchSemaphore(value: 0)
    private var process: Process?
    private var failure: (any Error)?

    private init() {
        Thread.detachNewThread { [self] in
            _ = RunLoop.current
            while true {
                asked.wait()
                do { try process!.run() } catch { failure = error }
                done.signal()
            }
        }
    }

    func start(_ p: Process) throws {
        lock.lock()
        defer { lock.unlock() }
        process = p
        failure = nil
        asked.signal()
        done.wait()
        process = nil
        if let failure { throw failure }
    }
}

extension Session {
    /// Where the helper processes' standard error goes: nowhere, or appended to the file named by `OTO_IT_STDERR`
    /// (to see why a window server, application or service ended).
    static let errorSink: FileHandle = {
        guard let path = ProcessInfo.processInfo.environment["OTO_IT_STDERR"],
              let handle = FileHandle(forWritingAtPath: path) ?? (FileManager.default.createFile(atPath: path, contents: nil)
                ? FileHandle(forWritingAtPath: path) : nil) else { return FileHandle.nullDevice }
        _ = try? handle.seekToEnd()
        return handle
    }()
}

extension Process {
    /// `run()`, on `Starter`'s thread: use this in these tests.
    func start() throws { try Starter.shared.start(self) }

    /// Wait for it to end, for no more than half a minute (a debug build on a slow core needs seconds), with no run loop.
    func awaitExit() {
        for _ in 0..<30_000 where isRunning { usleep(1000) }
    }
}

/// A capture: packed RGB, top-left origin.
struct Capture {
    let width: Int, height: Int
    let rgb: [UInt8]

    init?(ppm data: Data) {
        let bytes = [UInt8](data)
        // "P6\n<w> <h>\n255\n" then the pixels.
        var fields: [Int] = [], i = 2, current = 0, inNumber = false
        while fields.count < 3, i < bytes.count {
            let b = bytes[i]
            if b >= 0x30, b <= 0x39 { current = current * 10 + Int(b - 0x30); inNumber = true }
            else if inNumber { fields.append(current); current = 0; inNumber = false }
            i += 1
        }
        guard bytes.starts(with: [0x50, 0x36]), fields.count == 3 else { return nil }
        width = fields[0]; height = fields[1]
        rgb = Array(bytes[i...])
        guard rgb.count >= width * height * 3 else { return nil }
    }

    func pixel(_ x: Int, _ y: Int) -> (r: Int, g: Int, b: Int) {
        let o = (y * width + x) * 3
        return (Int(rgb[o]), Int(rgb[o + 1]), Int(rgb[o + 2]))
    }
}

/// One WindowServer, one app, and the input devices, in a private runtime
/// directory short enough for a Unix socket path.
/// `@unchecked Sendable`: a test may run two sessions at once, but each is
/// only ever used by one thread.
final class Session: @unchecked Sendable {
    let dir: String
    let socket: String
    private let server = Process()
    private let app = Process()
    private let appOut = Pipe()
    private var appText = ""
    private var pointer: (Process, FileHandle)?
    private var keyboard: (Process, FileHandle)?
    private var watcher: Process?
    private var watcherCommands: FileHandle?
    /// Ordinary applications started beside the first (`launch`).
    private var launched: [Process] = []
    private var environment: [String: String] = [:]
    private let watcherOut = Pipe()
    private var watcherText = ""
    /// The privileged Wayland socket, when the session has one.
    let privilegedSocket: String?

    /// Where the WindowServer places the first window's top-left: the
    /// cascade origin below the menu bar strip (Compositor.cascadeOrigin).
    static let windowOrigin = (x: 20, y: 22 + 8)

    /// This process's environment, for a program a test starts. Not
    /// `OTO_RUNTIME_DIR`: a test sets it for this process's own client for a
    /// moment, and a program started then would look for its sockets in
    /// another session's directory, which is removed when that one ends (the
    /// menu bar then stopped at once, "mkdir …: No such file or directory").
    static func inheritedEnvironment() -> [String: String] {
        var env = ProcessInfo.processInfo.environment
        env.removeValue(forKey: "OTO_RUNTIME_DIR")
        return env
    }

    /// With `privileged`, the WindowServer also serves its privileged
    /// socket, which only this process (its parent) may connect to (P2.8).
    /// With `shellApp`, the app is a shell process: its connection is one
    /// this process made to the privileged socket, handed over as standard
    /// input and named by `WAYLAND_SOCKET`, as loginwindow does it.
    /// `services` are started, with the session's environment, before the
    /// app; each claims a name, which is waited for as its socket.
    /// `sessionEnvironment` is every process's; `appEnvironment` the app's.
    init(_ ws: String, _ appPath: String, appEnvironment: [String: String] = [:], privileged: Bool = false,
         shellApp: Bool = false, services: [(path: String, name: String)] = [],
         sessionEnvironment: [String: String] = [:]) throws {
        let base = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"].flatMap { $0.utf8.count < 40 ? $0 : nil } ?? "/tmp"
        dir = "\(base)/oto-it-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: dir + "/home", withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        socket = dir + "/w0"
        privilegedSocket = privileged ? dir + "/wp" : nil
        // HOME and XDG_CONFIG_HOME are private, so the WindowServer's
        // remembered window places never touch the person's own.
        var env = Session.inheritedEnvironment()
        env["XDG_RUNTIME_DIR"] = dir
        env["HOME"] = dir + "/home"
        env["XDG_CONFIG_HOME"] = dir + "/home"
        env.removeValue(forKey: "WAYLAND_DISPLAY")
        env.merge(sessionEnvironment) { _, new in new }
        server.executableURL = URL(fileURLWithPath: ws)
        server.arguments = ["headless", "--hz", "240", "--socket", socket, "--capture", dir + "/cap.ppm"]
            + (privilegedSocket.map { ["--privileged-socket", $0] } ?? [])
        server.environment = env
        server.standardOutput = FileHandle.nullDevice
        server.standardError = Session.errorSink
        try server.start()
        guard Self.wait(1.0, { Self.accepts(self.socket) }) else { throw SessionError("the WindowServer never listened") }
        if let p = privilegedSocket, !Self.wait(1.0, { FileManager.default.fileExists(atPath: p) }) {
            throw SessionError("the WindowServer never made its privileged socket")
        }

        env["WAYLAND_DISPLAY"] = socket
        env["OTO_APPKIT_BACKEND"] = "wayland"
        environment = env
        for service in services {
            try launch(service.path)
            let socket = "\(dir)/otorongo/\(service.name).sock"
            guard Self.wait(0.6, { FileManager.default.fileExists(atPath: socket) }) else {
                throw SessionError("\(service.name) never listened")
            }
        }
        env.merge(appEnvironment) { _, new in new }
        app.executableURL = URL(fileURLWithPath: appPath)
        if shellApp {
            guard let path = privilegedSocket else { throw SessionError("a shell app needs a privileged session") }
            let fd = Self.connect(path)
            guard fd >= 0 else { throw SessionError("the privileged socket refused this process") }
            env["WAYLAND_SOCKET"] = "0"
            app.standardInput = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        }
        app.environment = env
        app.standardOutput = appOut
        app.standardError = Session.errorSink
        try app.start()
        let flags = fcntl(appOut.fileHandleForReading.fileDescriptor, F_GETFL)
        _ = fcntl(appOut.fileHandleForReading.fileDescriptor, F_SETFL, flags | O_NONBLOCK)
    }

    deinit {
        // SIGKILL: children of the test runner may inherit a blocked
        // SIGTERM (Foundation's Process doesn't reset the signal mask), and
        // nothing here needs a clean exit.
        for p in [pointer?.0, keyboard?.0, watcher].compactMap({ $0 }) + launched + [app, server] where p.isRunning {
            kill(p.processIdentifier, SIGKILL); p.awaitExit()
        }
        try? FileManager.default.removeItem(atPath: dir)
    }

    /// Start another application on the ordinary socket. Its output is
    /// dropped.
    @discardableResult
    func launch(_ path: String, _ arguments: [String] = [], with more: [String: String] = [:]) throws -> Process {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: path)
        p.arguments = arguments
        p.environment = environment.merging(more) { _, new in new }
        p.standardOutput = FileHandle.nullDevice
        p.standardError = Session.errorSink
        try p.start()
        launched.append(p)
        return p
    }

    /// As `launch`, keeping what it writes: the lines it has written by the
    /// time `line` is one of them, or `seconds` have gone.
    func launchHeard(_ path: String, with more: [String: String]) throws -> (_ line: String, _ seconds: Double) -> [String] {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: path)
        p.environment = environment.merging(more) { _, new in new }
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = Session.errorSink
        try p.start()
        launched.append(p)
        let fd = pipe.fileHandleForReading.fileDescriptor
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK)
        var text = ""
        return { line, seconds in
            var lines: [String] = []
            _ = Self.wait(seconds) {
                _ = pipe   // held for its descriptor
                var buffer = [UInt8](repeating: 0, count: 4096)
                while true {
                    let n = read(fd, &buffer, buffer.count)
                    guard n > 0 else { break }
                    text += String(decoding: buffer[0..<n], as: UTF8.self)
                }
                lines = text.split(separator: "\n").map(String.init)
                return lines.contains { $0.hasPrefix(line) }
            }
            return lines
        }
    }

    /// Wait until the app has written `line`, whole, `times` times over.
    func said(_ line: String, times: Int = 1, within seconds: Double = 10) -> Bool {
        Self.wait(seconds) { self.appLines.filter { $0 == line }.count >= times }
    }

    // MARK: The app's reports

    /// Wait up to `seconds` for a line starting with `prefix`; the line.
    func line(_ prefix: String, within seconds: Double = 10) -> String? {
        var found: String?
        _ = Self.wait(seconds) {
            self.readApp()
            found = self.appText.split(separator: "\n").map(String.init).first { $0.hasPrefix(prefix) }
            return found != nil
        }
        return found
    }

    var appLines: [String] { readApp(); return appText.split(separator: "\n").map(String.init) }

    private func readApp() {
        var buf = [UInt8](repeating: 0, count: 4096)
        while true {
            let n = read(appOut.fileHandleForReading.fileDescriptor, &buf, buf.count)
            guard n > 0 else { return }
            appText += String(decoding: buf[0..<n], as: UTF8.self)
        }
    }

    var appExited: Bool { !app.isRunning }
    var appPID: Int32 { app.processIdentifier }

    // MARK: A stand-in menu bar

    /// Start `oto-shellwatch` on a privileged connection this process makes
    /// (the WindowServer accepts only its parent's) and hands over as the
    /// watcher's standard input, as loginwindow hands shell processes theirs.
    func watchShell() throws {
        guard let path = privilegedSocket else { throw SessionError("no privileged socket in this session") }
        let fd = Self.connect(path)
        guard fd >= 0 else { throw SessionError("the privileged socket refused this process") }
        let fifo = dir + "/watch-commands"
        guard mkfifo(fifo, 0o600) == 0 else { throw SessionError("no command FIFO") }
        // Read and write, so that neither this open nor the watcher's waits.
        let commands = open(fifo, O_RDWR)
        guard commands >= 0 else { throw SessionError("the command FIFO won't open") }
        watcherCommands = FileHandle(fileDescriptor: commands, closeOnDealloc: true)
        let p = Process()
        p.executableURL = URL(fileURLWithPath: Binaries.shellWatch!)
        p.arguments = ["--fd", "0", "--commands", fifo]
        p.standardInput = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        p.standardOutput = watcherOut
        p.standardError = Session.errorSink
        try p.start()
        watcher = p
        let flags = fcntl(watcherOut.fileHandleForReading.fileDescriptor, F_GETFL)
        _ = fcntl(watcherOut.fileHandleForReading.fileDescriptor, F_SETFL, flags | O_NONBLOCK)
    }

    /// The watcher's last line starting with `prefix`, waiting up to
    /// `seconds` for one to appear.
    func watcherLine(_ prefix: String, within seconds: Double = 10) -> String? {
        var found: String?
        _ = Self.wait(seconds) {
            var buf = [UInt8](repeating: 0, count: 4096)
            while true {
                let n = read(self.watcherOut.fileHandleForReading.fileDescriptor, &buf, buf.count)
                guard n > 0 else { break }
                self.watcherText += String(decoding: buf[0..<n], as: UTF8.self)
            }
            found = self.watcherText.split(separator: "\n").map(String.init).last { $0.hasPrefix(prefix) }
            return found != nil
        }
        return found
    }

    /// Send the watcher a command: `list` or `showall`.
    func tellWatcher(_ command: String) {
        watcherCommands?.write(Data((command + "\n").utf8))
    }

    /// Wait until the watcher's last line starting with `prefix` satisfies
    /// `condition`; that line, or the last one there was.
    func watcherLine(_ prefix: String, within seconds: Double = 10, where condition: (String) -> Bool) -> String? {
        var last: String?
        _ = Self.wait(seconds) {
            last = self.watcherLine(prefix, within: 0)
            return last.map(condition) == true
        }
        return last
    }

    var watcherLines: [String] { watcherText.split(separator: "\n").map(String.init) }

    /// Wait until the app's window is on screen and has the keyboard: the
    /// WindowServer tells the stand-in menu bar `focused` when it maps and
    /// focuses a window (Compositor.mapped). Input sent before that lands
    /// nowhere: a click on the empty desktop, keys with no focused surface.
    /// Needs `watchShell()`.
    func waitForAppWindow(within seconds: Double = 10) throws {
        // `focused 0 …` means no application (it is also what a watcher is
        // told when it binds): wait for a real one.
        let focused = Self.wait(seconds) {
            _ = self.watcherLine("focused ", within: 0)
            return self.watcherLines.contains { l in
                l.hasPrefix("focused ") && l.split(separator: " ").dropFirst().first.map { $0 != "0" } == true
            }
        }
        guard focused else {
            throw SessionError("the app's window was never focused; watcher said \(watcherLines)")
        }
    }

    /// The window's frame size the app reported once shown.
    func shownFrame() -> (w: Int, h: Int)? {
        guard let l = line("frame ", within: 10) else { return nil }
        let p = l.split(separator: " ").compactMap { Int($0) }
        return p.count == 2 ? (p[0], p[1]) : nil
    }

    // MARK: Input

    /// Send pointer commands (oto-vpointer's: `m x y`, `p`, `r`), each
    /// after a short pause so the app and the WindowServer act on the one
    /// before (a press starts a move or resize request round trip).
    func pointer(_ commands: [String], pause: Double = 0.03) throws {
        if pointer == nil { pointer = try start(Binaries.vpointer!, ["1024", "768"]) }
        for c in commands {
            pointer!.1.write(Data((c + "\n").utf8))
            usleep(UInt32(pause * 1_000_000))
        }
    }

    /// Press and release raw evdev keys (oto-vkeyboard's `k`: Down 108,
    /// Return 28, Escape 1).
    func keys(_ codes: [Int]) throws {
        try startKeyboard()
        keyboard!.1.write(Data("k \(codes.map(String.init).joined(separator: " "))\n".utf8))
    }

    /// Start the virtual keyboard and wait until it says it is ready: its
    /// device and keymap are registered with the WindowServer (it makes a
    /// round trip first), so the keys that follow are ordered after them.
    private func startKeyboard() throws {
        guard keyboard == nil else { return }
        let err = Pipe()
        keyboard = try start(Binaries.vkeyboard!, [], standardError: err)
        let fd = err.fileHandleForReading.fileDescriptor
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK)
        var said = ""
        let ready = Self.wait(1.0) {
            var buf = [UInt8](repeating: 0, count: 256)
            while true {
                let n = read(fd, &buf, buf.count)
                guard n > 0 else { break }
                said += String(decoding: buf[0..<n], as: UTF8.self)
            }
            return said.contains("vkeyboard: ready")
        }
        guard ready else { throw SessionError("the virtual keyboard never became ready: \(said)") }
    }

    /// Press and release `codes` with the xkb modifier `mask` held
    /// (oto-vkeyboard's `c`: Shift 1, Control 4, Alt 8, Command 64).
    func keys(_ codes: [Int], modifiers mask: Int) throws {
        try startKeyboard()
        keyboard!.1.write(Data("c \(mask) \(codes.map(String.init).joined(separator: " "))\n".utf8))
    }

    func type(_ text: String) throws {
        try startKeyboard()
        keyboard!.1.write(Data("t \(text)\n".utf8))
    }

    private func start(_ path: String, _ args: [String], standardError: Pipe? = nil) throws -> (Process, FileHandle) {
        let p = Process(), input = Pipe()
        p.executableURL = URL(fileURLWithPath: path)
        p.arguments = args
        var env = Session.inheritedEnvironment()
        env["XDG_RUNTIME_DIR"] = dir
        env["WAYLAND_DISPLAY"] = socket
        p.environment = env
        p.standardInput = input
        p.standardOutput = FileHandle.nullDevice
        p.standardError = standardError ?? FileHandle.nullDevice
        try p.start()
        return (p, input.fileHandleForWriting)
    }

    // MARK: The screen

    /// End the WindowServer and read the capture it writes as it goes.
    /// `holdingInput` leaves the input devices as they are: closing the
    /// pointer lets go of its button, which ends a drag.
    func capture(holdingInput: Bool = false) throws -> Capture {
        if !holdingInput { for h in [pointer?.1, keyboard?.1].compactMap({ $0 }) { try? h.close() } }
        server.terminate()
        server.awaitExit()
        let data = try Data(contentsOf: URL(fileURLWithPath: dir + "/cap.ppm"))
        guard let c = Capture(ppm: data) else { throw SessionError("the capture is not a PPM") }
        return c
    }

    // MARK: Helpers

    static func wait(_ seconds: Double, _ condition: () -> Bool) -> Bool {
        let deadline = Date().addingTimeInterval(seconds)
        while Date() < deadline {
            if condition() { return true }
            usleep(2_000)
        }
        return condition()
    }

    static func accepts(_ path: String) -> Bool {
        let fd = connect(path)
        guard fd >= 0 else { return false }
        close(fd)
        return true
    }

    /// A connected stream socket to `path`, or -1.
    static func connect(_ path: String) -> Int32 {
        let fd = Glibc.socket(AF_UNIX, streamSocketType, 0)
        guard fd >= 0 else { return -1 }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else { close(fd); return -1 }
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in for (i, b) in bytes.enumerated() { raw[i] = b } }
        let ok = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Glibc.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) == 0
            }
        }
        if ok { return fd }
        close(fd)
        return -1
    }
}

struct SessionError: Error, CustomStringConvertible {
    let description: String
    init(_ d: String) { description = d }
}

/// SOCK_STREAM: an enum on glibc, a plain integer on FreeBSD.
#if os(Linux)
private let streamSocketType = Int32(SOCK_STREAM.rawValue)
#else
private let streamSocketType = SOCK_STREAM
#endif
