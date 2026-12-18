// SPDX-License-Identifier: BSD-2-Clause
//
// Which application is in front (PHASE4 S2.4). Jaguar keeps an application
// in front when its last window goes; here only one with menus stays.

import Testing
import CWaylandTestClient
@testable import WindowServerCore

private let grey: UInt32 = 0xFF80_8080

extension Wlroots {
@Suite struct FrontApplicationTests {
    /// A stand-in menu bar, an application behind and one in front.
    private struct Desk {
        let h: Harness
        let shell: OpaquePointer, back: OpaquePointer, front: OpaquePointer
        let backWindow: OpaquePointer, frontWindow: OpaquePointer
        let backTop: Toplevel, frontTop: Toplevel

        init(menus: Bool) throws {
            h = try Harness(privileged: true)
            shell = try h.connectPrivileged()
            #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
            back = try h.connect()
            front = try h.connect()
            (backWindow, backTop) = try h.window(back, app: "org.otorongo.back")
            (frontWindow, frontTop) = try h.window(front, app: "org.otorongo.front")
            _ = h.keyboard
            if menus { #expect(tc_menu_set_address(frontWindow, "menus.front.1")) }
            let (h, shell, app) = (h, shell, frontTop.app)
            #expect(h.spin {
                tc_shell_focused(shell) == app
                    && String(cString: tc_shell_focused_address(shell)) == (menus ? "menus.front.1" : "")
            })
        }

        var told: (app: UInt32, address: String) {
            (tc_shell_focused(shell), String(cString: tc_shell_focused_address(shell)))
        }
    }

    @Test func anApplicationWithMenusStaysInFrontWithNoWindow() throws {
        let d = try Desk(menus: true)
        tc_window_destroy(d.frontWindow)
        d.h.spin(frames: 6)
        #expect(d.told == (d.frontTop.app, "menus.front.1"))
        #expect(d.h.compositor.frontApplication == d.frontTop.app)
        #expect(d.h.seat.focused == nil && !tc_keyboard_focus_is(d.back, d.backWindow))
        // A click on the other window brings its application forward.
        d.h.move(to: Double(d.backTop.x) + 5, Double(d.backTop.y) + 5)
        d.h.click()
        #expect(d.h.spin { d.told.app == d.backTop.app })
    }

    /// Each application is told whether it is the one in front
    /// (otorongo-application-v1 version 2), also with no window.
    @Test func anApplicationHearsWhetherItIsInFront() throws {
        let d = try Desk(menus: true)
        #expect(tc_application_bind(d.back) && tc_application_bind(d.front))
        #expect(d.h.spin { tc_application_active(d.front) == 1 && tc_application_active(d.back) == 0 })
        tc_window_destroy(d.frontWindow)
        d.h.spin(frames: 6)
        #expect(tc_application_active(d.front) == 1, "no window, still in front")
        d.h.compositor.activate(app: d.backTop.app)
        #expect(d.h.spin { tc_application_active(d.front) == 0 && tc_application_active(d.back) == 1 })
        d.h.compositor.setHidden(app: d.backTop.app, true)
        #expect(d.h.spin { tc_application_active(d.back) == 0 })
    }

    /// Hide Others and Show All reach other applications, so only the one in
    /// front is heard.
    @Test func onlyTheApplicationInFrontMayHideTheOthersOrShowThem() throws {
        let d = try Desk(menus: false)
        #expect(tc_application_bind(d.back) && tc_application_bind(d.front))
        d.h.spin(frames: 4)
        tc_application_hide_others(d.back)
        d.h.spin(frames: 4)
        #expect(!d.frontTop.hidden && !d.backTop.hidden)
        tc_application_hide_others(d.front)
        #expect(d.h.spin { d.backTop.hidden })
        #expect(!d.frontTop.hidden)
        tc_application_unhide_all(d.back)
        d.h.spin(frames: 4)
        #expect(d.backTop.hidden)
        tc_application_unhide_all(d.front)
        #expect(d.h.spin { !d.backTop.hidden })
    }

    /// A click on the Dock tile of an application with no window brings it
    /// to the front (PHASE4 S3.6).
    @Test func anApplicationWithNoWindowCanBeActivatedByTheShell() throws {
        let d = try Desk(menus: true)
        tc_window_destroy(d.frontWindow)
        d.h.spin(frames: 6)
        d.h.compositor.activate(app: d.backTop.app)
        #expect(d.h.spin { d.told.app == d.backTop.app })
        tc_shell_activate_app(d.shell, d.frontTop.app)
        #expect(d.h.spin { d.told == (d.frontTop.app, "menus.front.1") })
        #expect(d.h.seat.focused == nil && !tc_keyboard_focus_is(d.back, d.backWindow))
        // One that can't be in front with no window stays where it was.
        tc_shell_activate_app(d.shell, 9999)
        d.h.spin(frames: 4)
        #expect(d.told.app == d.frontTop.app)
    }

    /// An application that never maps a window (the Finder with its desktop
    /// alone, or one without documents) registers its menus, is listed, and
    /// can be put in front (PHASE4 S3.0).
    @Test func anApplicationWithNoWindowIsAnApplication() throws {
        let d = try Desk(menus: false)
        tc_shell_watch(d.shell)
        #expect(d.h.spin { tc_shell_changes(d.shell) > 0 && tc_shell_pushed_applications(d.shell) == 2 })
        let bare = try d.h.connect()
        #expect(tc_application_bind(bare))
        tc_application_set_menu_address(bare, "menus.bare.1")
        #expect(d.h.spin { tc_shell_pushed_applications(d.shell) == 3 })
        #expect(tc_shell_pushed_windows(d.shell) == 2)
        let app = tc_shell_last_application(d.shell)
        // Asking from behind changes nothing; the shell's word does.
        tc_application_activate(bare)
        d.h.spin(frames: 4)
        #expect(d.told.app == d.frontTop.app && tc_application_active(bare) == 0)
        tc_shell_activate_app(d.shell, app)
        #expect(d.h.spin { d.told == (app, "menus.bare.1") && tc_application_active(bare) == 1 })
        #expect(d.h.seat.focused == nil)
        d.h.disconnect(bare)
        #expect(d.h.spin { tc_shell_pushed_applications(d.shell) == 2 && d.told.app != app })
    }

    /// With nothing in front, an application may put itself there.
    @Test func withNothingInFrontAnApplicationWithNoWindowMayComeForward() throws {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
        let bare = try h.connect()
        #expect(tc_application_bind(bare))
        // Without menus it has nothing to be in front with.
        tc_application_activate(bare)
        h.spin(frames: 4)
        #expect(h.compositor.frontApplication == 0)
        tc_application_set_menu_address(bare, "menus.bare.2")
        tc_application_activate(bare)
        #expect(h.spin { tc_application_active(bare) == 1 && String(cString: tc_shell_focused_address(shell)) == "menus.bare.2" })
    }

    /// With the front application windowless no client has the keyboard: its
    /// ⌘ keys go to the shell that takes them, and to nobody otherwise.
    @Test func aWindowlessApplicationsCommandKeysGoToTheShell() throws {
        let d = try Desk(menus: true)
        tc_shell_take_key_equivalents(d.shell)
        d.h.spin(frames: 2)
        // ⌘N with a window: the window's.
        d.h.key(125, true); d.h.tap(49); d.h.key(125, false)
        d.h.spin(frames: 4)
        #expect(tc_shell_key_equivalents(d.shell) == 0)
        tc_window_destroy(d.frontWindow)
        d.h.spin(frames: 6)
        d.h.key(125, true); d.h.tap(49); d.h.key(125, false)
        #expect(d.h.spin { tc_shell_key_equivalents(d.shell) == 1 })
        #expect(tc_shell_key_sym(d.shell) == 0x6E && tc_shell_key_modifiers(d.shell) == 8)
        d.h.key(42, true); d.h.key(125, true); d.h.tap(49); d.h.key(125, false); d.h.key(42, false)
        #expect(d.h.spin { tc_shell_key_equivalents(d.shell) == 2 })
        #expect(tc_shell_key_sym(d.shell) == 0x4E && tc_shell_key_modifiers(d.shell) == 9)
        // A key without ⌘, and ⌘ alone, are nobody's.
        d.h.tap(49)
        d.h.key(125, true); d.h.key(125, false)
        d.h.spin(frames: 4)
        #expect(tc_shell_key_equivalents(d.shell) == 2)
    }

    @Test func withoutMenusTheNextWindowComesForward() throws {
        let d = try Desk(menus: false)
        tc_window_destroy(d.frontWindow)
        #expect(d.h.spin { d.told.app == d.backTop.app })
        #expect(d.h.seat.focused === d.backTop)
    }

    @Test func theApplicationsOwnNextWindowComesFirst() throws {
        let d = try Desk(menus: false)
        // The front application's first window, then another's over it,
        // then a second of the front application.
        d.h.compositor.activate(window: d.backTop)
        let (second, _) = try d.h.window(d.front, title: "Second", app: "org.otorongo.front")
        tc_window_destroy(second)
        d.h.spin(frames: 6)
        #expect(d.h.seat.focused === d.frontTop, "not the other application's, though it is higher")
    }

    @Test func minimisingTheLastWindowKeepsItsApplicationInFront() throws {
        let d = try Desk(menus: true)
        d.h.compositor.setMinimized(d.frontTop, true)
        d.h.spin(frames: 4)
        #expect(d.told == (d.frontTop.app, "menus.front.1"))
        #expect(d.h.seat.focused == nil)
        // Hiding it moves on, windows or none.
        d.h.compositor.setHidden(app: d.frontTop.app, true)
        #expect(d.h.spin { d.told.app == d.backTop.app })
    }

    @Test func aQuitApplicationLeavesTheFrontAndIsForgotten() throws {
        let d = try Desk(menus: true)
        tc_window_destroy(d.frontWindow)
        d.h.spin(frames: 6)
        #expect(d.told.app == d.frontTop.app)
        let known = d.h.compositor.knownClients
        d.h.drop(d.front)
        #expect(d.h.spin { d.told.app == d.backTop.app })
        #expect(d.h.compositor.knownClients == known - 1, "its client's number is dropped")
    }

    // The shell's own windows (a menu bar's About panel) have the keyboard
    // but are never the application in front (PHASE4 S2.5, proposed).

    @Test func aShellWindowTakesTheKeysAndNotTheFront() throws {
        let d = try Desk(menus: true)
        let events = tc_shell_focus_events(d.shell)
        let (panel, top) = try d.h.window(d.shell, app: "org.otorongo.panel")
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, panel) })
        d.h.spin(frames: 4)
        #expect(d.told == (d.frontTop.app, "menus.front.1") && tc_shell_focus_events(d.shell) == events)
        #expect(d.h.compositor.frontApplication == d.frontTop.app)
        // Hide Others, from the front application, leaves the shell's window.
        d.h.compositor.hideOthers(than: d.frontTop.app)
        #expect(top.visible && !d.backTop.visible)
        tc_window_destroy(panel)
        #expect(d.h.spin { d.h.seat.focused === d.frontTop })
        #expect(d.told == (d.frontTop.app, "menus.front.1"))
    }

    @Test func aShellWindowLeavesAWindowlessApplicationInFront() throws {
        let d = try Desk(menus: true)
        tc_window_destroy(d.frontWindow)
        d.h.spin(frames: 6)
        let (first, _) = try d.h.window(d.shell, app: "org.otorongo.panel")
        let (second, _) = try d.h.window(d.shell, title: "Second", app: "org.otorongo.panel")
        d.h.spin(frames: 4)
        #expect(d.told == (d.frontTop.app, "menus.front.1"))
        tc_window_destroy(second)
        #expect(d.h.spin { tc_keyboard_focus_is(d.shell, first) })
        #expect(d.told.app == d.frontTop.app)
        tc_window_destroy(first)
        d.h.spin(frames: 6)
        #expect(d.h.seat.focused == nil && d.told == (d.frontTop.app, "menus.front.1"),
                "not the other application, though it has a window")
    }

    @Test func theApplicationBehindAShellWindowCanStillGo() throws {
        let d = try Desk(menus: true)
        let (panel, _) = try d.h.window(d.shell, app: "org.otorongo.panel")
        d.h.spin(frames: 4)
        d.h.drop(d.front)
        #expect(d.h.spin { d.told.app == d.backTop.app }, "the next application, not the shell")
        tc_window_destroy(panel)
        #expect(d.h.spin { d.h.seat.focused === d.backTop })
    }

    @Test func itsLastWindowClosingBehindTheShellsMovesTheFront() throws {
        let d = try Desk(menus: false)
        _ = try d.h.window(d.shell, app: "org.otorongo.panel")
        d.h.spin(frames: 4)
        #expect(d.told.app == d.frontTop.app)
        tc_window_destroy(d.frontWindow)
        #expect(d.h.spin { d.told.app == d.backTop.app })
    }

    /// One that quits with its window open goes the same way.
    @Test func aClientThatDiesWithAWindowOpenDoesNotStay() throws {
        let d = try Desk(menus: true)
        d.h.drop(d.front)
        #expect(d.h.spin { d.told.app == d.backTop.app })
        #expect(d.h.seat.focused === d.backTop)
    }
}
}
