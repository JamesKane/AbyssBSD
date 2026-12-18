// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock tells the WindowServer where a window's tile is (foreign-toplevel
// `set_rectangle`) and minimise aims there, else at the estimate. Driven over
// the wire by the in-process test client: the shell's connection binds the
// standard window list and names a rectangle of its own layer surface.

import Testing
import CWaylandTestClient
@testable import WindowServerCore

private let grey: UInt32 = 0xFF80_8080

extension Wlroots {
@Suite struct MinimiseTargetTests {
    private struct Rig {
        let h: Harness
        let shell: OpaquePointer, app: OpaquePointer
        let dock: OpaquePointer, window: OpaquePointer
        let t: Toplevel
        var c: Compositor { h.compositor }

        init() throws {
            h = try Harness(privileged: true)
            shell = try h.connectPrivileged()
            app = try h.connect()
            _ = h.keyboard
            #expect(tc_wlr_toplevels_bind(shell))
            // The Dock: a strip along the bottom, 400 × 80 (anchored to the bottom only: centred).
            dock = try #require(tc_layer_create(shell, 2, 2, 400, 80, 60, 0, grey))
            (window, t) = try h.window(app, width: 300, height: 200, title: "Window")
            c.effectSettings = EffectSettings(reduce: false, style: .scale)
            c.effectSettings.minimiseNs = 250_000_000
            let (h, shell) = (h, shell)
            #expect(h.spin { h.compositor.layers.contains { $0.mapped } && tc_wlr_toplevels(shell) == 1 })
        }

        // (The test client's layer is not named "dock", so the estimate sees no Dock.)
        var layer: LayerSurface { c.layers.first { $0.mapped }! }
    }

    @Test func theRectangleTheDockNamesIsWhereTheWindowFliesTo() throws {
        let r = try Rig()
        let (h, shell) = (r.h, r.shell)
        #expect(tc_wlr_set_rectangle(shell, 0, r.dock, 120, 14, 48, 48))
        #expect(h.spin { r.t.minimizeAnchor != nil })
        let at = r.layer.rect
        r.c.setMinimized(r.t, true)
        #expect(r.t.surfaceNode?.warp.to == Rect(x: at.x + 120, y: at.y + 14, width: 48, height: 48))
    }

    @Test func theTileFollowsTheDocksSurface() throws {
        let r = try Rig()
        let (h, shell) = (r.h, r.shell)
        #expect(tc_wlr_set_rectangle(shell, 0, r.dock, 10, 10, 40, 40))
        #expect(h.spin { r.t.minimizeAnchor != nil })
        // The Dock's surface moves (a display change, a larger shelf): the tile with it.
        r.layer.rect = Rect(x: r.layer.rect.x + 33, y: r.layer.rect.y - 7, width: r.layer.rect.width, height: r.layer.rect.height)
        let want = Rect(x: r.layer.rect.x + 10, y: r.layer.rect.y + 10, width: 40, height: 40)
        #expect(r.c.minimiseTarget(for: r.t) == want)
    }

    @Test func aZeroRectangleTakesItBackAndTheEstimateReturns() throws {
        let r = try Rig()
        let (h, shell) = (r.h, r.shell)
        #expect(tc_wlr_set_rectangle(shell, 0, r.dock, 120, 14, 48, 48))
        #expect(h.spin { r.t.minimizeAnchor != nil })
        #expect(tc_wlr_set_rectangle(shell, 0, r.dock, 0, 0, 0, 0))
        #expect(h.spin { r.t.minimizeAnchor == nil })
        let d = try #require(r.c.layout.main)
        let estimate = MinimiseTarget.estimate(dock: nil, display: d.rect)
        #expect(r.c.minimiseTarget(for: r.t) == estimate)
    }

    @Test func aDockThatHasGoneLeavesTheEstimateNotAStaleTile() throws {
        let r = try Rig()
        let (h, shell) = (r.h, r.shell)
        #expect(tc_wlr_set_rectangle(shell, 0, r.dock, 120, 14, 48, 48))
        #expect(h.spin { r.t.minimizeAnchor != nil })
        let d = try #require(r.c.layout.main)
        tc_window_destroy(r.dock)
        #expect(h.spin { !r.c.layers.contains { $0.mapped } })
        #expect(r.c.minimiseTarget(for: r.t) == MinimiseTarget.estimate(dock: nil, display: d.rect))
    }

    @Test func aWindowTheDockNeverNamedGoesToTheEstimate() throws {
        let r = try Rig()
        let d = try #require(r.c.layout.main)
        #expect(r.t.minimizeAnchor == nil)
        #expect(r.c.minimiseTarget(for: r.t) == MinimiseTarget.estimate(dock: nil, display: d.rect))
    }
}
}
