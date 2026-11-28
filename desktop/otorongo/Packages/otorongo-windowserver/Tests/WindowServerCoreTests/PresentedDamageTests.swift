// SPDX-License-Identifier: BSD-2-Clause
//
// Damage-limited drawing at the compositor level (P2.13): after each event a
// person can cause, the buffer the WindowServer presented (drawn only where
// the scene said something changed, over whatever that buffer held before)
// must equal the same scene drawn whole. `DamageTests` checks the scene's
// arithmetic; this checks that every event really reaches it.

import Foundation
import Testing
import CWlroots
import CWaylandTestClient
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
@_spi(Otorongo) @testable import WindowServerCore

private let red: UInt32 = 0xFFFF_0000, green: UInt32 = 0xFF00_FF00, blue: UInt32 = 0xFF00_00FF
private let yellow: UInt32 = 0xFFFF_FF00

extension Wlroots {
@Suite struct PresentedDamageTests {
    /// A small screen keeps every comparison cheap.
    private func harness(privileged: Bool = false) throws -> Harness {
        let h = try Harness(width: 640, height: 480, privileged: privileged)
        h.server.outputs[0].keepPresented = true
        return h
    }

    /// One more frame, then: what was presented is what the scene is.
    private func expectPresentedIsWhole(_ h: Harness, _ what: String,
                                        sourceLocation: SourceLocation = #_sourceLocation) {
        h.server.frame()
        guard let shown = h.server.outputs[0].capturePresentedRGB(),
              let whole = h.server.outputs[0].renderWholeRGB() else {
            Issue.record("\(what): no capture", sourceLocation: sourceLocation)
            return
        }
        var differing = 0, first = -1
        for i in 0..<min(shown.rgb.count, whole.rgb.count) where shown.rgb[i] != whole.rgb[i] {
            differing += 1
            if first < 0 { first = i / 3 }
        }
        let at = first < 0 ? "" : " (first at \(first % shown.width), \(first / shown.width))"
        #expect(shown.width == whole.width && shown.height == whole.height && differing == 0,
                "\(what): \(differing) channel values differ from a whole redraw\(at)",
                sourceLocation: sourceLocation)
    }

    private func centre(_ r: CGRect, in t: Toplevel) -> (Double, Double) {
        let w = t.windowRect
        return (Double(w.x) + Double(r.midX), Double(w.y) + Double(r.midY))
    }

    @Test func aSubsurfaceCommitAloneIsDrawn() throws {
        let h = try harness()
        let c = try h.connect()
        let (w, t) = try h.window(c, width: 200, height: 120, argb: red)
        // Half outside its parent, so only its own commit can damage that half.
        let sub = try #require(tc_subsurface_create(w, 180, 40, 60, 40, green))
        h.spin(frames: 4)
        expectPresentedIsWhole(h, "subsurface mapped")
        tc_surface_recolor(sub, blue)
        h.spin(frames: 4)
        expectPresentedIsWhole(h, "subsurface recoloured")
        // And the half beyond the window really shows blue.
        let cap = try #require(h.server.outputs[0].capturePresentedRGB())
        let x = Int(t.contentRect.x) + 230, y = Int(t.contentRect.y) + 60
        let i = (y * cap.width + x) * 3
        #expect(cap.rgb[i] == 0 && cap.rgb[i + 1] == 0 && cap.rgb[i + 2] == 255, "the subsurface beyond its parent")
    }

    @Test func theLightsHoverAndPress() throws {
        let h = try harness()
        let c = try h.connect()
        let (_, t) = try h.window(c)
        expectPresentedIsWhole(h, "mapped")
        let (x, y) = centre(FrameMetrics.closeBox, in: t)
        h.move(to: x, y)
        #expect(t.lights == .hover)
        expectPresentedIsWhole(h, "lights hovered")
        h.press()
        #expect(t.lights == .pressed(.close))
        expectPresentedIsWhole(h, "close pressed")
        h.move(to: x + 200, y + 100)
        expectPresentedIsWhole(h, "pointer left the lights")
        h.release()
        expectPresentedIsWhole(h, "released elsewhere")
    }

    @Test func thePointerMoves() throws {
        let h = try harness()
        let c = try h.connect()
        _ = try h.window(c)
        h.move(to: 500, 400)
        expectPresentedIsWhole(h, "pointer at (500, 400)")
        h.move(to: 30, 450)
        expectPresentedIsWhole(h, "pointer at (30, 450)")
        h.move(to: 31, 450)
        expectPresentedIsWhole(h, "pointer moved one point")
    }

    @Test func aWindowMovesAndResizes() throws {
        let h = try harness()
        let c = try h.connect()
        let (w, t) = try h.window(c, width: 200, height: 120)
        expectPresentedIsWhole(h, "mapped")
        h.move(to: Double(t.x) + 100, Double(t.y) - 10)
        h.press()
        h.move(to: Double(t.x) + 160, Double(t.y) + 30)
        h.release()
        expectPresentedIsWhole(h, "moved by its title bar")
        let r = t.contentRect
        h.move(to: Double(r.x + r.width) - 4, Double(r.y + r.height) - 4)
        h.press()
        h.move(to: Double(r.x + r.width) + 36, Double(r.y + r.height) + 26)
        h.release()
        #expect(h.spin { tc_window_width(w) == r.width + 40 && t.width == r.width + 40 })
        h.spin(frames: 4)
        expectPresentedIsWhole(h, "grown from the grow box")
        // The grow box is now 40 right and 30 down.
        h.move(to: Double(r.x + r.width) + 36, Double(r.y + r.height) + 26)
        h.press()
        h.move(to: Double(r.x + r.width) - 24, Double(r.y + r.height) - 14)
        h.release()
        #expect(h.spin { t.width == r.width - 20 })
        h.spin(frames: 4)
        expectPresentedIsWhole(h, "shrunk from the grow box")
    }

    @Test func aWindowUnmaps() throws {
        let h = try harness()
        let c = try h.connect()
        let (w, _) = try h.window(c)
        let (w2, _) = try h.window(c, argb: blue)
        expectPresentedIsWhole(h, "two windows")
        tc_window_destroy(w2)
        #expect(h.spin { h.compositor.toplevels.filter(\.mapped).count == 1 })
        h.spin(frames: 2)
        expectPresentedIsWhole(h, "the front window gone")
        tc_window_destroy(w)
        #expect(h.spin { h.compositor.toplevels.filter(\.mapped).isEmpty })
        h.spin(frames: 2)
        expectPresentedIsWhole(h, "no windows")
    }

    @Test func aPopupUnmaps() throws {
        let h = try harness()
        let c = try h.connect()
        let (w, _) = try h.window(c, argb: red)
        let p = try #require(tc_popup_create(w, 20, 20, 60, 40, green))
        #expect(h.spin { h.compositor.popups.first?.mapped == true })
        expectPresentedIsWhole(h, "popup shown")
        tc_window_destroy(p)
        #expect(h.spin { h.compositor.popups.isEmpty || h.compositor.popups.allSatisfy { !$0.mapped } })
        h.spin(frames: 2)
        expectPresentedIsWhole(h, "popup gone")
    }

    @Test func aLayerSurfaceUnmaps() throws {
        let h = try harness(privileged: true)
        let shell = try h.connectPrivileged()
        let c = try h.connect()
        _ = try h.window(c)
        let bar = try #require(tc_layer_create(shell, 2, 1 | 4 | 8, 0, 22, 22, 0, yellow))
        #expect(h.spin { h.compositor.layers.first?.mapped == true })
        h.spin(frames: 2)
        expectPresentedIsWhole(h, "layer shown")
        tc_window_destroy(bar)
        #expect(h.spin { h.compositor.layers.allSatisfy { !$0.mapped } })
        h.spin(frames: 2)
        expectPresentedIsWhole(h, "layer gone")
    }

    @Test func theTitleChanges() throws {
        let h = try harness()
        let c = try h.connect()
        let (w, t) = try h.window(c, title: "Before")
        expectPresentedIsWhole(h, "mapped")
        tc_window_set_title(w, "A rather different title")
        #expect(h.spin { t.title == "A rather different title" })
        h.spin(frames: 2)
        expectPresentedIsWhole(h, "retitled")
    }

    @Test func focusMovesBetweenWindows() throws {
        let h = try harness()
        let c = try h.connect()
        let (_, a) = try h.window(c, argb: red)
        let (_, b) = try h.window(c, argb: blue)
        expectPresentedIsWhole(h, "two windows, the second active")
        // Click the first window's visible title bar.
        let ar = a.windowRect
        h.move(to: Double(ar.x) + 100, Double(ar.y) + 10)
        h.click()
        #expect(h.seat.focused === a && h.seat.focused !== b)
        h.spin(frames: 2)
        expectPresentedIsWhole(h, "the first window active, raised")
    }
}
}
