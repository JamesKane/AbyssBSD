// SPDX-License-Identifier: BSD-2-Clause
//
// The C test clients build and run: each answers `--help` with its usage
// without connecting to anything. `tools/dev test` builds them first
// (`swift build`); `swift test` alone does not build executables.

import Foundation
import Testing

private let buildDir = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent(".build/debug")

@Suite struct TestClientTests {
    @Test(arguments: ["oto-present", "oto-adversary", "oto-vpointer", "oto-vkeyboard", "oto-lockclient", "oto-livescene", "oto-shellwatch"])
    func answersHelp(_ name: String) throws {
        let exe = buildDir.appendingPathComponent(name)
        try #require(FileManager.default.isExecutableFile(atPath: exe.path),
                     "\(name) is not built; run `swift build` (tools/dev test does)")
        let p = Process()
        p.executableURL = exe
        p.arguments = ["--help"]
        var env = ProcessInfo.processInfo.environment
        env["WAYLAND_DISPLAY"] = "oto-no-such-display"   // must not connect anywhere
        p.environment = env
        let out = Pipe()
        p.standardOutput = out
        try p.run()
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        #expect(p.terminationStatus == 0)
        #expect(data.starts(with: Array("usage: \(name)".utf8)))
    }
}
