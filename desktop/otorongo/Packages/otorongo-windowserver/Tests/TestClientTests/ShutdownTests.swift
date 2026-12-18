// SPDX-License-Identifier: BSD-2-Clause
//
// loginwindow ends a session with SIGTERM (Packages/otorongo-shell). The
// WindowServer must leave its loop, disconnect its clients and remove what
// it made in the runtime directory: both sockets and the lock file.

import Foundation
import Testing
#if canImport(Glibc)
import Glibc
#endif

private let buildDir = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent(".build/debug")

/// Whether a Unix socket at `path` accepts a connection.
private func accepts(_ path: String) -> Bool {
    #if os(Linux)
    let stream = Int32(SOCK_STREAM.rawValue)
    #else
    let stream = SOCK_STREAM
    #endif
    let fd = socket(AF_UNIX, stream, 0)
    guard fd >= 0 else { return false }
    defer { close(fd) }
    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(path.utf8)
    guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else { return false }
    withUnsafeMutableBytes(of: &addr.sun_path) { dst in
        for (i, b) in bytes.enumerated() { dst[i] = b }
    }
    return withUnsafePointer(to: &addr) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
            connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) == 0
        }
    }
}

@Suite struct ShutdownTests {
    @Test func sigtermEndsTheSessionAndRemovesItsSockets() throws {
        let exe = buildDir.appendingPathComponent("WindowServer")
        try #require(FileManager.default.isExecutableFile(atPath: exe.path),
                     "WindowServer is not built; run `swift build` (tools/dev test does)")
        // Short: a socket path must fit in sun_path.
        let dir = "\(scratchBase)/otows-\(getpid())"
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(atPath: dir) }
        let p = Process()
        p.executableURL = exe
        p.arguments = ["headless", "--socket", "\(dir)/w0", "--privileged-socket", "\(dir)/wp"]
        var env = ProcessInfo.processInfo.environment
        env["XDG_RUNTIME_DIR"] = dir
        p.environment = env
        p.standardError = FileHandle.nullDevice
        try p.run()
        // Ready, as loginwindow judges it: both sockets accept (at most 0.5 s).
        var ready = false
        for _ in 0..<100 {
            if accepts("\(dir)/w0") && accepts("\(dir)/wp") { ready = true; break }
            usleep(5_000)
        }
        #expect(ready)
        p.terminate()                      // SIGTERM
        p.waitUntilExit()
        #expect(p.terminationReason == .exit && p.terminationStatus == 0)
        let left = (try? FileManager.default.contentsOfDirectory(atPath: dir)) ?? []
        #expect(left.isEmpty, "left behind: \(left)")
    }
}
