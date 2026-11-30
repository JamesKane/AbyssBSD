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

    /// One menu replaced by the next, the requests arriving together as a
    /// menu bar sends them: the application never has the keyboard in
    /// between, so no key typed then can reach it.
    @Test func theKeyboardStaysWithTheBarBetweenItsMenus() throws {
        let d = try Desk()
        d.pressTheBar(at: 50)
        let first = try d.openMenu(at: 40)
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, d.bar) })
        let enters = tc_keyboard_enters(d.app)
        tc_window_destroy(first)
        let second = try #require(tc_layer_popup_create(d.bar, 200, 22, 120, 80, blue))
        #expect(d.h.spin { d.h.compositor.popups.count == 1 && d.h.compositor.popups[0].mapped })
        d.h.spin(frames: 4)
        #expect(tc_keyboard_enters(d.app) == enters, "the application was given the keyboard in between")
        #expect(tc_keyboard_focus_is(d.shell, d.bar))
        tc_window_destroy(second)
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) })
    }

    /// A replacement that goes before it ever shows leaves the keyboard with
    /// the window again.
    @Test func aSecondMenuThatNeverShowsDoesNotKeepTheKeyboard() throws {
        let d = try Desk()
        d.pressTheBar(at: 50)
        let first = try d.openMenu(at: 40)
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, d.bar) })
        tc_window_destroy(first)
        let second = try #require(tc_layer_popup_create(d.bar, 200, 22, 120, 80, blue))
        tc_window_destroy(second)
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) })
    }

    /// C6 (PHASE4 S2.8): a menu the person asked for is followed from the
    /// press or key to the flip showing its first content; a menu that opens
    /// with no new input is not.
    @Test func aMenuAskedForIsTimedOnceAndOthersNotAtAll() throws {
        let d = try Desk()
        let watch = d.h.compositor.stage.replyWatch
        let before = d.h.server.replyLatency.count
        d.pressTheBar(at: 50)
        let first = try d.openMenu(at: 40)
        #expect(d.h.spin { d.h.server.replyLatency.count == before + 1 })
        #expect(!watch.isArmed)
        // The next title's, reached by pointing.
        tc_window_destroy(first)
        let second = try d.openMenu(at: 200)
        d.h.spin(frames: 6)
        #expect(!watch.isArmed && d.h.server.replyLatency.count == before + 1)
        // And one reached by a key.
        d.h.tap(106)
        tc_window_destroy(second)
        _ = try d.openMenu(at: 40)
        #expect(d.h.spin { d.h.server.replyLatency.count == before + 2 })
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

    @Test func aPressInAnotherApplicationOnlyDismissesTheMenu() throws {
        let d = try Desk()
        let other = try d.h.connect()
        let (_, otherTop) = try d.h.window(other, title: "Other", app: "org.otorongo.other")
        d.h.compositor.activate(window: d.top)
        d.h.spin(frames: 4)
        d.pressTheBar(at: 50)
        let menu = try d.openMenu(at: 40)
        // The other window's content at its right, clear of the one over it
        // and of the grow box.
        d.h.move(to: Double(otherTop.x) + 295, Double(otherTop.y) + 100)
        d.h.click()
        // wlroots may say popup_done more than once ending a grab this way.
        #expect(d.h.spin { tc_window_popup_done(menu) >= 1 })
        #expect(tc_buttons(other) == 0)
        #expect(d.h.seat.focused === d.top, "neither raised nor activated")
        tc_window_destroy(menu)
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) }, "back to the window")
    }

    /// The lock closes menus; unlocking gives the keys back to the window,
    /// not to the bar.
    @Test func aLockWithAMenuOpenLeavesTheBarNoKeyboard() throws {
        let d = try Desk()
        let locker = try d.h.connectPrivileged()
        d.pressTheBar(at: 50)
        _ = try d.openMenu(at: 40)
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, d.bar) })
        #expect(tc_lock(locker))
        _ = try #require(tc_lock_surface(locker, red))
        #expect(d.h.spin { tc_locked(locker) == 1 })
        tc_unlock(locker)
        #expect(d.h.spin { !d.h.compositor.locked })
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) })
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
