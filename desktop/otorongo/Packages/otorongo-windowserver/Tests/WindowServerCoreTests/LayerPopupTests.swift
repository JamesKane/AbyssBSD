// SPDX-License-Identifier: BSD-2-Clause
//
// Menus hanging from a layer surface, as the menu bar's do (PHASE4 S2.4):
// where they go, who has the keys, and what dismisses them.

import Testing
import CWaylandTestClient
@testable import WindowServerCore

private let red: UInt32 = 0xFFFF_0000, blue: UInt32 = 0xFF00_00FF, grey: UInt32 = 0xFF80_8080

extension Wlroots {
@Suite struct LayerPopupTests {
    /// A bar that never asks for the keyboard (interactivity none), and an
    /// application's window with it.
    private struct Desk {
        let h: Harness
        let shell: OpaquePointer, app: OpaquePointer
        let bar: OpaquePointer, window: OpaquePointer
        let top: Toplevel

        init() throws {
            h = try Harness(privileged: true)
            shell = try h.connectPrivileged()
            app = try h.connect()
            bar = try #require(tc_layer_create(shell, 2, 1 | 4 | 8, 0, 22, 22, 0, grey))
            (window, top) = try h.window(app)
            _ = h.keyboard
            let (h, app, window) = (h, app, window)
            #expect(h.spin { h.compositor.layers.first?.mapped == true && tc_keyboard_focus_is(app, window) })
        }

        func openMenu(at x: Int32) throws -> OpaquePointer {
            let menu = try #require(tc_layer_popup_create(bar, x, 22, 120, 80, blue))
            #expect(h.spin { h.compositor.popups.contains { $0.mapped } })
            return menu
        }

        func pressTheBar(at x: Double) {
            h.move(to: x, 10)
            h.click()
        }
    }

    @Test func aPressOnTheBarLeavesTheKeyboard() throws {
        let d = try Desk()
        d.pressTheBar(at: 400)
        #expect(tc_keyboard_focus_is(d.app, d.window))
    }

    @Test func theBarHasTheKeyboardWhileItsMenuIsOpen() throws {
        let d = try Desk()
        d.pressTheBar(at: 50)
        let first = try d.openMenu(at: 40)
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, d.bar) })
        let keys = tc_keys(d.shell)
        d.h.tap(30)
        #expect(d.h.spin { tc_keys(d.shell) > keys })
        #expect(tc_keys(d.app) == 0)
        // The next title's menu replaces it.
        tc_window_destroy(first)
        let second = try d.openMenu(at: 200)
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, d.bar) })
        tc_window_destroy(second)
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) }, "back to the window")
        d.h.tap(30)
        #expect(d.h.spin { tc_keys(d.app) > 0 })
    }

    @Test func aPressOnAWindowFrameDismissesTheMenu() throws {
        let d = try Desk()
        d.pressTheBar(at: 50)
        let menu = try d.openMenu(at: 40)
        let before = (d.top.x, d.top.y)
        d.h.move(to: Double(d.top.x) + 150, Double(d.top.y) - 10)
        d.h.click()
        #expect(d.h.spin { tc_window_popup_done(menu) == 1 })
        #expect((d.top.x, d.top.y) == before, "the press only dismisses")
    }

    @Test func aMenuNearTheRightEdgeSlidesOntoTheDisplay() throws {
        let d = try Desk()
        d.pressTheBar(at: 1000)
        _ = try d.openMenu(at: 990)
        let p = try #require(d.h.compositor.popups.first { $0.mapped })
        let o = try #require(p.origin)
        #expect(o.x == 1024 - 120 && o.y == 22, "at \(o)")
    }
}
}
