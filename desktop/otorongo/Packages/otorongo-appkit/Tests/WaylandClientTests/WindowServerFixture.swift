// SPDX-License-Identifier: BSD-2-Clause
//
// A headless WindowServer, run as a process, for the live tests. WaylandClient
// never depends on the WindowServer package: the tests find its built binary
// next door and skip (visibly) when there is none.

import Foundation

enum WindowServerFixture {
    /// The package directory (…/Packages/otorongo-appkit).
    static let packageDir = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()

    /// The WindowServer binary built in the windowserver package, if any.
    static let binary: String? = {
        let ws = packageDir.deletingLastPathComponent().appendingPathComponent("otorongo-windowserver/.build")
        for config in ["debug", "release"] {
            let p = ws.appendingPathComponent(config).appendingPathComponent("WindowServer").path
            if FileManager.default.isExecutableFile(atPath: p) { return p }
        }
        return nil
    }()

    static var available: Bool { binary != nil }

    /// This package's own built executable `name` (the run-loop probe).
    static func ownExecutable(_ name: String) -> String? {
        let build = packageDir.appendingPathComponent(".build")
        for config in ["debug", "release"] {
            let p = build.appendingPathComponent(config).appendingPathComponent(name).path
            if FileManager.default.isExecutableFile(atPath: p) { return p }
        }
        return nil
    }
}

/// One headless WindowServer on a private socket. Unix socket paths are
/// limited to about 108 bytes, so the directory is short: under
/// $XDG_RUNTIME_DIR when it is short enough, else /tmp.
final class RunningWindowServer {
    let dir: String
    let socketPath: String
    /// The shell's socket, which only this process (the WindowServer's
    /// parent) may connect to.
    var privilegedPath: String { "\(dir)/wp" }
    private let process = Process()

    init?(privileged: Bool = false) {
        guard let bin = WindowServerFixture.binary else { return nil }
        let base = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"].flatMap { $0.utf8.count < 40 ? $0 : nil } ?? "/tmp"
        dir = "\(base)/oto-wc-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        guard mkdir(dir, 0o700) == 0 else { return nil }
        socketPath = "\(dir)/w0"
        process.executableURL = URL(fileURLWithPath: bin)
        process.arguments = ["headless", "--socket", socketPath, "--hz", "240"]
            + (privileged ? ["--privileged-socket", "\(dir)/wp"] : [])
        var env = ProcessInfo.processInfo.environment
        env["XDG_RUNTIME_DIR"] = dir
        process.environment = env
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch { rmdir(dir); return nil }
        // Ready when the socket accepts a connection, never when it exists.
        let deadline = Date().addingTimeInterval(2)
        while Date() < deadline {
            if Self.accepts(socketPath), !privileged || FileManager.default.fileExists(atPath: privilegedPath) {
                return
            }
            usleep(2_000)
        }
        stop()
        return nil
    }

    deinit { stop() }

    func stop() {
        if process.isRunning {
            process.terminate()
            process.waitUntilExit()
        }
        try? FileManager.default.removeItem(atPath: dir)
    }

    private static func accepts(_ path: String) -> Bool {
        let fd = socket(AF_UNIX, streamSocketType, 0)
        guard fd >= 0 else { return false }
        defer { close(fd) }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else { return false }
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            for (i, b) in bytes.enumerated() { raw[i] = b }
        }
        return withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) == 0
            }
        }
    }
}

/// SOCK_STREAM: an enum on glibc, a plain integer on FreeBSD.
#if os(Linux)
private let streamSocketType = Int32(SOCK_STREAM.rawValue)
#else
private let streamSocketType = SOCK_STREAM
#endif
