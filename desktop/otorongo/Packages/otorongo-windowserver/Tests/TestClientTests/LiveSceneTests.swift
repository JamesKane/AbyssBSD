// SPDX-License-Identifier: BSD-2-Clause
//
// oto-livescene (PHASE2 P2.12) makes a screen with the real WindowServer:
// two windows over a white desktop, one active. The pixels say the frame,
// the shadow and the active/inactive lights are where they should be. No
// reference image is needed; refcheck's live scenes compare with those.

import Foundation
import Testing
@_spi(Otorongo) import CoreGraphics

private let buildDir = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent(".build/debug")

@Suite struct LiveSceneTests {
    @Test func twoWindowsOverTheDesktop() throws {
        let exe = buildDir.appendingPathComponent("oto-livescene")
        try #require(FileManager.default.isExecutableFile(atPath: exe.path),
                     "oto-livescene is not built; run `swift build` (tools/dev test does)")
        let out = FileManager.default.temporaryDirectory.appendingPathComponent("ols-test-\(getpid()).png")
        defer { try? FileManager.default.removeItem(at: out) }
        let p = Process()
        p.executableURL = exe
        p.arguments = ["--width", "260", "--height", "220", "--out", out.path,
                       "--window", "14,0,200,150,#ff0000,Back", "--window", "60,60,150,100,#0000ff,Front",
                       "--active", "1"]
        try p.run()
        p.waitUntilExit()
        try #require(p.terminationStatus == 0)
        let img = try #require(CGImage.decodePNG(try Data(contentsOf: out)))
        #expect(img.width == 260 && img.height == 220)
        func px(_ x: Int, _ y: Int) -> (r: Int, g: Int, b: Int) {
            let v = img.pixel(x: x, y: y)
            return (Int(v.r), Int(v.g), Int(v.b))
        }
        // The desktop, far from both shadows.
        #expect(px(2, 215) == (255, 255, 255))
        // The back window's content, and its shadow beside it (METRICS.md:
        // #9f next to an active window; this one is inactive, so lighter).
        #expect(px(30, 100) == (255, 0, 0))
        let beside = px(13, 40)
        #expect(beside.r == beside.g && beside.r > 0x9f && beside.r < 0xff, "inactive side shadow \(beside)")
        // The front window: content, and the active shadow under it.
        #expect(px(120, 120) == (0, 0, 255))
        let under = px(130, 160)
        #expect(abs(under.r - 0x51) <= 6, "active foot shadow \(under)")
        // Lights: the active window's close light is red; the inactive
        // window's is grey.
        let frontClose = px(60 + 8 + 7, 60 + 3 + 7), backClose = px(14 + 8 + 7, 3 + 7)
        #expect(frontClose.r > frontClose.g + 60, "active close light \(frontClose)")
        #expect(abs(backClose.r - backClose.g) < 16 && abs(backClose.g - backClose.b) < 16, "inactive close light \(backClose)")
    }
}
