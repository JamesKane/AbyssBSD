// SPDX-License-Identifier: BSD-2-Clause
//
// A desktop, a layer behind the windows that takes the keyboard when pressed
// (PHASE4 S5.6): it keeps it while its own client brings an application
// forward, and has it back after a menu.

import Testing
import CWaylandTestClient
@testable import WindowServerCore

private let blue: UInt32 = 0xFF00_00FF, grey: UInt32 = 0xFF80_8080

extension Wlroots {
@Suite struct DesktopKeyboardTests {
    private struct Desk {
        let h: Harness
        let shell: OpaquePointer, app: OpaquePointer
        let desktop: OpaquePointer, bar: OpaquePointer, window: OpaquePointer
        let top: Toplevel

        init() throws {
            h = try Harness(privileged: true)
            shell = try h.connectPrivileged()
            app = try h.connect()
            // Behind everything, on demand.
            desktop = try #require(tc_layer_create(shell, 0, 15, 0, 0, -1, 2, blue))
            bar = try #require(tc_layer_create(shell, 2, 1 | 4 | 8, 0, 22, 22, 0, grey))
            (window, top) = try h.window(app)
            _ = h.keyboard
            #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
            let (h, app, window) = (h, app, window)
            #expect(h.spin { h.compositor.layers.count { $0.mapped } == 2 && tc_keyboard_focus_is(app, window) })
        }

        /// A press where there is no window.
        func pressTheDesktop() {
            h.move(to: 5, 200)
            h.click()
            let (shell, desktop) = (shell, desktop)
            #expect(h.spin { tc_keyboard_focus_is(shell, desktop) })
        }
    }

    /// An application with menus and no window, brought forward: the desktop
    /// gives the keyboard up, and its ⌘ keys are that application's. Its own
    /// client asking to keep the desktop keeps it.
    @Test(arguments: [false, true])
    func anApplicationWithNoWindowBroughtForwardTakesTheKeys(keeping: Bool) throws {
        let d = try Desk()
        tc_shell_take_key_equivalents(d.shell)
        #expect(tc_menu_set_address(d.window, "menus.app.1"))
        d.h.spin(frames: 4)
        let app = d.top.app
        tc_window_destroy(d.window)
        d.h.spin(frames: 6)
        d.pressTheDesktop()
        if keeping { tc_shell_activate_keeping_desktop(d.shell, app) } else { tc_shell_activate_app(d.shell, app) }
        d.h.spin(frames: 4)
        #expect(d.h.compositor.frontApplication == app)
        #expect(tc_keyboard_focus_is(d.shell, d.desktop) == keeping)
        // ⌘N.
        d.h.key(125, true); d.h.tap(49); d.h.key(125, false)
        d.h.spin(frames: 4)
        #expect(tc_shell_key_equivalents(d.shell) == (keeping ? 0 : 1))
    }

    /// The active window closed or minimised while the desktop has the keys
    /// (⌘W after a press there): the application's next window is made
    /// active, and the keys stay on the desktop.
    @Test(arguments: [false, true])
    func theNextWindowOfAClosedOrMinimisedOneLeavesTheDesktopTheKeys(minimised: Bool) throws {
        let d = try Desk()
        let (second, top) = try d.h.window(d.app)
        let (h, app) = (d.h, d.app)
        #expect(h.spin { tc_keyboard_focus_is(app, second) })
        d.pressTheDesktop()
        let enters = tc_keyboard_enters(app)
        if minimised { h.compositor.setMinimized(top, true) } else { tc_window_destroy(second) }
        h.spin(frames: 6)
        #expect(h.seat.focused === d.top)
        #expect(tc_keyboard_focus_is(d.shell, d.desktop) && tc_keyboard_enters(app) == enters)
    }

    /// A client with two connections orders what its surfaces hear by the
    /// serials: they are one sequence for all the server's clients.
    @Test func keyboardEntersAreNumberedInOneSequence() throws {
        let d = try Desk()
        var serials = [tc_keyboard_enter_serial(d.app)]
        d.pressTheDesktop()
        serials.append(tc_keyboard_enter_serial(d.shell))
        d.h.move(to: Double(d.top.x) + 20, Double(d.top.y) + 20)
        d.h.click()
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) })
        serials.append(tc_keyboard_enter_serial(d.app))
        d.pressTheDesktop()
        serials.append(tc_keyboard_enter_serial(d.shell))
        #expect(zip(serials, serials.dropFirst()).allSatisfy { Int32(bitPattern: $1 &- $0) > 0 }, "\(serials)")
    }

    /// Close chosen from the bar's menu: the window may go while the menu is
    /// still open (the two are on separate connections). The desktop still
    /// has the keys back after.
    @Test func aWindowClosedUnderAMenuStillGivesTheKeyboardBackToTheDesktop() throws {
        let d = try Desk()
        let (second, _) = try d.h.window(d.app)
        let (h, app) = (d.h, d.app)
        #expect(h.spin { tc_keyboard_focus_is(app, second) })
        d.pressTheDesktop()
        h.move(to: 50, 10)
        h.click()
        let menu = try #require(tc_layer_popup_create(d.bar, 40, 22, 120, 80, grey))
        #expect(h.spin { tc_keyboard_focus_is(d.shell, d.bar) })
        let enters = tc_keyboard_enters(app)
        tc_window_destroy(second)
        h.spin(frames: 6)
        #expect(h.seat.focused === d.top && tc_keyboard_enters(app) == enters)
        tc_window_destroy(menu)
        #expect(h.spin { tc_keyboard_focus_is(d.shell, d.desktop) })
        #expect(tc_keyboard_enters(app) == enters)
    }

    @Test func aMenuClosedGivesTheKeyboardBackToTheDesktop() throws {
        let d = try Desk()
        d.pressTheDesktop()
        d.h.move(to: 50, 10)
        d.h.click()
        let menu = try #require(tc_layer_popup_create(d.bar, 40, 22, 120, 80, grey))
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, d.bar) })
        tc_window_destroy(menu)
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, d.desktop) })
        // A window chosen since then is where a later menu gives it back.
        d.h.compositor.activate(app: d.top.app)
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) })
        d.h.move(to: 50, 10)
        d.h.click()
        let second = try #require(tc_layer_popup_create(d.bar, 40, 22, 120, 80, grey))
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, d.bar) })
        tc_window_destroy(second)
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) })
    }

    /// As the Finder asks when it opens a document from its desktop: the
    /// application brought forward has the keys.
    @Test func anOrdinaryActivationTakesTheKeyboardFromTheDesktop() throws {
        let d = try Desk()
        d.pressTheDesktop()
        tc_shell_activate_app(d.shell, d.top.app)
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) })
    }

    @Test func itsOwnClientBringingAnApplicationForwardLeavesTheKeyboard() throws {
        let d = try Desk()
        d.pressTheDesktop()
        let enters = tc_keyboard_enters(d.app)
        tc_shell_activate_keeping_desktop(d.shell, d.top.app)
        d.h.spin(frames: 4)
        #expect(tc_keyboard_enters(d.app) == enters, "the keyboard passed through the window")
        #expect(tc_keyboard_focus_is(d.shell, d.desktop))
        #expect(d.h.seat.focused === d.top, "the window is the active one")
        // A press on the active window, and it has the keys.
        d.h.move(to: Double(d.top.x) + 20, Double(d.top.y) + 20)
        d.h.click()
        #expect(d.h.spin { tc_keyboard_focus_is(d.app, d.window) })
    }
}
}
