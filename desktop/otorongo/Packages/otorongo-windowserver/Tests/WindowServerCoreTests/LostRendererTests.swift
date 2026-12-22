// SPDX-License-Identifier: BSD-2-Clause
//
// A GPU reset kills the renderer's context: it takes every call and draws
// nothing, so a compositor that carries on shows its last frame for ever.
// Found on the X870E's Radeon (D5): the session lived, the screen did not.
// The headless renderer has no GPU, so the test says what wlroots says; the
// replacement, and what must be drawn again, are the same.
//
// Run once under `swift test --sanitize=address`: a texture kept from the
// old renderer is freed memory.

import Testing
import CWlroots
import CWaylandTestClient
@testable import WindowServerCore

extension Wlroots {
@Suite struct LostRendererTests {
    private func harness() throws -> Harness {
        let h = try Harness(width: 640, height: 480)
        h.server.outputs[0].keepPresented = true
        return h
    }

    /// Reset the GPU, and give the server the frame that finds out and one more.
    private func reset(_ h: Harness) {
        h.server.session.standInGPUReset()
        #expect(h.server.session.rendererLost)
        h.server.frame(); h.server.frame()
        #expect(!h.server.session.rendererLost)
    }

    @Test func theDesktopIsDrawnAgainAsItWas() throws {
        let h = try harness()
        let c = try h.connect()
        let (w, t) = try h.window(c, width: 200, height: 120, argb: 0xFFFF_0000)
        _ = try #require(tc_subsurface_create(w, 180, 40, 60, 40, 0xFF00_FF00))
        _ = try h.window(c, width: 150, height: 100, argb: 0xFF00_00FF)
        _ = try #require(tc_popup_create(w, 20, 20, 60, 40, 0xFFFF_FF00))
        #expect(h.spin { h.compositor.popups.first?.mapped == true })
        h.move(to: Double(t.x) + 20, Double(t.y) + 20)
        h.spin(frames: 4)
        let before = try #require(h.server.outputs[0].capturePresentedRGB())
        reset(h)
        #expect(h.server.session.renderersReplaced == 1)
        #expect(h.server.outputs[0].scene?.renderer == h.server.session.renderer)
        #expect(h.server.session.outputs[0].pointee.renderer == h.server.session.renderer)
        let after = try #require(h.server.outputs[0].capturePresentedRGB())
        #expect(before.rgb == after.rgb, "windows, frames, shadows and pointer as they were")
    }

    /// Clients carry on: a commit after the reset is drawn, a window closes,
    /// and a second reset is survived like the first.
    @Test func clientsCarryOnAndItCanHappenAgain() throws {
        let h = try harness()
        let c = try h.connect()
        let (w, t) = try h.window(c, width: 200, height: 120, argb: 0xFFFF_0000)
        reset(h)
        tc_surface_recolor(w, 0xFF00_FF00)
        h.spin(frames: 4)
        let shot = try #require(h.server.outputs[0].capturePresentedRGB())
        let i = ((Int(t.y) + 60) * shot.width + Int(t.x) + 100) * 3
        #expect(Array(shot.rgb[i..<i + 3]) == [0, 255, 0])
        reset(h)
        #expect(h.server.session.renderersReplaced == 2)
        let again = try #require(h.server.outputs[0].capturePresentedRGB())
        #expect(again.rgb == shot.rgb)
    }
}
}
