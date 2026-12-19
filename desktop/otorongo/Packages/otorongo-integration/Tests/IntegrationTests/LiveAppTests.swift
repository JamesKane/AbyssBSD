// SPDX-License-Identifier: BSD-2-Clause
//
// The live reference-check path for AppKit windows (PHASE3 P3.10):
// `oto-livescene --app` starts RefCheckApp against its in-process WindowServer,
// places the window at the reference's frame and captures. The reference
// check itself is `otorongo-refcheck scene refcheck/scenes/aboutgui-appkit.plist`
// (it needs the cached references); this proves the path and the panel's
// window state without them.

import Foundation
import Testing
@_spi(Otorongo) import CoreGraphics

extension Sessions {
@Suite struct LiveAppTests {
    static let livescene = Binaries.find("otorongo-windowserver", "oto-livescene")
    static let refcheckApp = Binaries.find("otorongo-integration", "RefCheckApp")

    @Test func theAboutPanelIsCapturedAtItsReferenceFrame() throws {
        guard let exe = Self.livescene, let app = Self.refcheckApp else {
            print("LiveAppTests: skipped: oto-livescene or RefCheckApp not built")
            return
        }
        let out = FileManager.default.temporaryDirectory.appendingPathComponent("oto-la-\(getpid()).png")
        defer { try? FileManager.default.removeItem(at: out) }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: exe)
        p.arguments = ["--width", "315", "--height", "360", "--out", out.path, "--desktop", "#ffffff",
                       "--window", "14,0,287,337,#ffffff,About This Mac", "--app", app, "--scene", "aboutgui"]
        try p.start()
        p.awaitExit()
        #expect(p.terminationStatus == 0)
        let image = try #require(CGImage.decodePNG(try Data(contentsOf: out)))
        #expect(image.width == 315 && image.height == 360)
        func px(_ x: Int, _ y: Int) -> (r: Int, g: Int, b: Int) {
            let v = image.pixel(x: x, y: y)
            return (Int(v.r), Int(v.g), Int(v.b))
        }
        // The close light is live (red), minimise and zoom disabled (grey):
        // the style mask, not an accepted difference.
        let close = px(29, 10), minimize = px(51, 10), zoom = px(73, 10)
        #expect(close.r > close.g + 60, "close light \(close)")
        #expect(abs(minimize.r - minimize.b) < 12 && abs(zoom.r - zoom.b) < 12, "disabled lights \(minimize) \(zoom)")
        // No grow box: the corner is the panel's pinstripe, as the row above it.
        #expect(abs(px(294, 330).r - px(294, 320).r) < 24, "grow-box corner \(px(294, 330))")
        // The More Info… button's white gel body, and the server's shadow.
        #expect(px(157, 289).r > 200)
        #expect(px(157, 345).r < 250, "shadow under the panel \(px(157, 345))")
    }

    /// PHASE5 T3: an alert as a sheet under the real WindowServer hangs centred under the
    /// parent's title bar (`otorongo-window-v1`), in front of it. Without the protocol it
    /// would be placed by the cascade, elsewhere, and the parent's white would show here.
    @Test func aSheetHangsUnderItsParentsTitleBar() throws {
        guard let exe = Self.livescene, let app = Self.refcheckApp else {
            print("LiveAppTests: skipped: oto-livescene or RefCheckApp not built")
            return
        }
        let out = FileManager.default.temporaryDirectory.appendingPathComponent("oto-sh-\(getpid()).png")
        defer { try? FileManager.default.removeItem(at: out) }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: exe)
        p.arguments = ["--width", "560", "--height", "400", "--out", out.path, "--desktop", "#808080",
                       "--window", "14,0,500,323,#ffffff,Document", "--app", app, "--scene", "sheet"]
        try p.start()
        p.awaitExit()
        #expect(p.terminationStatus == 0)
        let image = try #require(CGImage.decodePNG(try Data(contentsOf: out)))
        func px(_ x: Int, _ y: Int) -> (r: Int, g: Int, b: Int) {
            let v = image.pixel(x: x, y: y)
            return (Int(v.r), Int(v.g), Int(v.b))
        }
        // The Save button's blue, at the sheet's right, just under the title bar's foot.
        let save = px(407, 121)
        #expect(save.b > save.r + 40, "the sheet's default button \(save)")
        // The sheet's width is 417 centred in 500: white parent beside it, pinstripe in it.
        #expect(px(30, 100) == (255, 255, 255), "parent beside the sheet \(px(30, 100))")
        #expect(min(px(260, 140).r, px(260, 141).r, px(260, 142).r, px(260, 143).r) < 250, "the sheet's body")
        #expect(px(260, 200) == (255, 255, 255), "parent below the sheet \(px(260, 200))")
    }
}
}
