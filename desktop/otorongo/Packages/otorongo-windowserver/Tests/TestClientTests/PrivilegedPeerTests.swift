// SPDX-License-Identifier: BSD-2-Clause
//
// Who may use the privileged socket (P2.8): mode 0600 stops other users,
// and the peer check stops this user's applications. Only the
// WindowServer's parent (loginwindow, which connects for each shell process)
// keeps a connection; anyone else connecting by path is closed at once.
// Here the test is the WindowServer's parent, and one of the test clients,
// started by the test, plays an application.

import Foundation
import Testing
#if canImport(Glibc)
import Glibc
#endif

private let buildDir = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent(".build/debug")

private func unixConnect(_ path: String) -> Int32 {
    #if os(Linux)
    let stream = Int32(SOCK_STREAM.rawValue)
    #else
    let stream = SOCK_STREAM
    #endif
    let fd = socket(AF_UNIX, stream, 0)
    guard fd >= 0 else { return -1 }
    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(path.utf8)
    guard bytes.count < MemoryLayout.size(ofValue: addr.sun_path) else { close(fd); return -1 }
    withUnsafeMutableBytes(of: &addr.sun_path) { dst in
        for (i, b) in bytes.enumerated() { dst[i] = b }
    }
    let ok = withUnsafePointer(to: &addr) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
            connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) == 0
        }
    }
    if !ok { close(fd); return -1 }
    return fd
}

/// One Wayland round trip on a raw connection: `wl_display.sync` (object 1,
/// opcode 0, 12 bytes, new id 2), then wait up to 0.5 s for anything back.
/// A refused connection is closed instead, and reads as end of file.
private func roundTrips(_ path: String) -> Bool {
    let fd = unixConnect(path)
    guard fd >= 0 else { return false }
    defer { close(fd) }
    let sync: [UInt8] = [1, 0, 0, 0, 0, 0, 12, 0, 2, 0, 0, 0]   // little-endian words
    guard sync.withUnsafeBytes({ write(fd, $0.baseAddress, $0.count) }) == sync.count else { return false }
    var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
    guard poll(&p, 1, 500) == 1 else { return false }
    var buf = [UInt8](repeating: 0, count: 64)
    return buf.withUnsafeMutableBytes { read(fd, $0.baseAddress, $0.count) } > 0
}

@Suite struct PrivilegedPeerTests {
    @Test func onlyTheParentKeepsAPrivilegedConnection() throws {
        let exe = buildDir.appendingPathComponent("WindowServer")
        let probe = buildDir.appendingPathComponent("oto-present")
        try #require(FileManager.default.isExecutableFile(atPath: exe.path)
                     && FileManager.default.isExecutableFile(atPath: probe.path),
                     "WindowServer and oto-present are not built; run `swift build` (tools/dev test does)")
        let dir = "\(scratchBase)/otopp-\(getpid())"
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(atPath: dir) }
        let ws = Process()
        ws.executableURL = exe
        ws.arguments = ["headless", "--socket", "\(dir)/w0", "--privileged-socket", "\(dir)/wp"]
        var env = ProcessInfo.processInfo.environment
        env["XDG_RUNTIME_DIR"] = dir
        ws.environment = env
        ws.standardError = FileHandle.nullDevice
        try ws.run()
        defer { ws.terminate(); ws.waitUntilExit() }

        // The parent (loginwindow's place) gets answers on both sockets.
        var ready = false
        for _ in 0..<100 where !ready {
            ready = roundTrips("\(dir)/w0") && roundTrips("\(dir)/wp")
            if !ready { usleep(5_000) }
        }
        #expect(ready, "the parent's privileged connection is served")

        // An application, connecting by path, is served on the ordinary
        // socket and refused on the privileged one.
        func probeExit(_ socket: String) throws -> Int32 {
            let p = Process()
            p.executableURL = probe
            p.arguments = ["--probe"]
            var e = env
            e["WAYLAND_DISPLAY"] = socket
            p.environment = e
            p.standardError = FileHandle.nullDevice
            try p.run()
            p.waitUntilExit()
            return p.terminationStatus
        }
        #expect(try probeExit("\(dir)/w0") == 0, "an application on the ordinary socket")
        #expect(try probeExit("\(dir)/wp") != 0, "an application on the privileged socket is refused")
        #expect(roundTrips("\(dir)/wp"), "and the parent still is not")
    }
}
