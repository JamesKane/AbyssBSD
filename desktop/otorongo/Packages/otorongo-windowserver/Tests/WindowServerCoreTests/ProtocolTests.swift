// SPDX-License-Identifier: BSD-2-Clause
//
// The standard protocols of P2.7 and the privileged socket and shell
// protocol of P2.8, each with a real client: a headless WindowServer at
// 1000 Hz and the C test client, in turn on the test's thread.

import Foundation
import Testing
import CWlroots
import CWaylandTestClient
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) @testable import WindowServerCore

#if canImport(Glibc)
import Glibc
#endif

private let red: UInt32 = 0xFFFF_0000, blue: UInt32 = 0xFF00_00FF, grey: UInt32 = 0xFF80_8080

/// What only the shell may bind (WINDOWSERVER-AND-SHELL §4.2).
private let privilegedInterfaces = [
    "zwlr_layer_shell_v1", "zwlr_screencopy_manager_v1", "zwlr_foreign_toplevel_manager_v1",
    "ext_foreign_toplevel_list_v1", "zwlr_output_manager_v1", "ext_session_lock_manager_v1", "otorongo_shell_v1",
    "ext_data_control_manager_v1",
]

extension Wlroots {
@Suite struct PrivilegedTests {
    @Test func onlyThePrivilegedSocketOffersTheShellsGlobals() throws {
        let h = try Harness(privileged: true)
        let ordinary = try h.connect()
        let shell = try h.connectPrivileged()
        for i in privilegedInterfaces {
            #expect(!tc_has_global(ordinary, i), "\(i) offered to an ordinary client")
            #expect(tc_has_global(shell, i), "\(i) not offered to the shell")
        }
        // Everyone gets the ordinary ones.
        for i in ["xdg_wm_base", "wl_seat", "zwp_pointer_gestures_v1", "zwp_tablet_manager_v2", "xdg_activation_v1"] {
            #expect(tc_has_global(ordinary, i) && tc_has_global(shell, i), "\(i)")
        }
        // The socket is the user's alone.
        var st = stat()
        #expect(stat(h.dir + "/p", &st) == 0 && st.st_mode & 0o777 == 0o600)
        #expect(h.compositor.privilegedSocketPath == h.dir + "/p")
    }

    @Test func anOrdinaryClientThatBindsTheShellByNameIsRefused() throws {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        let name = tc_global_name(shell, "otorongo_shell_v1")
        try #require(name != 0)
        let ordinary = try h.connect()
        #expect(tc_shell_bind(ordinary, name))
        // The server answers with a protocol error: the connection dies.
        #expect(h.spin(frames: 20) { !tc_pump(ordinary) })
        // The shell is unaffected.
        #expect(tc_pump(shell))
    }

    /// Offered exactly when the renderer and the backend both take
    /// timelines: never under pixman (the default for headless), and under
    /// GLES when the driver has syncobj timelines (WLR_RENDERER=gles2).
    @Test func explicitSyncOnlyWhereTimelinesWork() throws {
        let h = try Harness()
        let c = try h.connect()
        let s = h.server.session
        let both = s.renderer.pointee.features.timeline && s.backend.pointee.features.timeline
        if s.rendererName == "pixman" { #expect(!both, "pixman takes no timelines") }
        #expect((h.compositor.explicitSync != nil) == both)
        #expect(tc_has_global(c, "wp_linux_drm_syncobj_manager_v1") == both)
    }
}

@Suite struct ShellProtocolTests {
    /// A shell bound to otorongo_shell_v1, and two applications.
    private func setUp() throws -> (Harness, shell: OpaquePointer, a: OpaquePointer, b: OpaquePointer) {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
        let a = try h.connect(), b = try h.connect()
        return (h, shell, a, b)
    }

    @Test func theShellIsToldWhoIsInFrontAndCanListEverything() throws {
        let (h, shell, a, b) = try setUp()
        let (_, ta) = try h.window(a, title: "A1", app: "org.otorongo.a")
        _ = try h.window(a, title: "A2", app: "org.otorongo.a")
        let (_, tb) = try h.window(b, title: "B1", app: "org.otorongo.b")
        #expect(ta.app != tb.app && ta.app != 0)
        #expect(h.spin { tc_shell_focused(shell) == tb.app }, "the last window mapped is in front")
        h.compositor.activate(app: ta.app)
        #expect(h.spin { tc_shell_focused(shell) == ta.app })
        tc_shell_list(shell)
        #expect(h.spin { tc_shell_dones(shell) == 1 })
        #expect(tc_shell_applications(shell) == 2 && tc_shell_windows(shell) == 3)
    }

    // MARK: otorongo-menu-v1 (PHASE3 P3.7)

    /// An application says where its menus live; the shell hears the front
    /// application's address, and only that, and follows it as it changes.
    @Test func theShellHearsTheFrontApplicationsMenuAddress() throws {
        let (h, shell, a, b) = try setUp()
        let (wa, ta) = try h.window(a, title: "A", app: "org.otorongo.a")
        let (wb, tb) = try h.window(b, title: "B", app: "org.otorongo.b")
        func told() -> String { String(cString: tc_shell_focused_address(shell)) }
        #expect(h.spin { tc_shell_focused(shell) == tb.app })
        #expect(told() == "", "no address set yet")

        #expect(tc_menu_set_address(wb, "menus.org.otorongo.b.2"))
        #expect(h.spin { told() == "menus.org.otorongo.b.2" })
        #expect(tc_menu_set_address(wa, "menus.org.otorongo.a.1"))
        h.spin(frames: 5)
        #expect(told() == "menus.org.otorongo.b.2", "a window behind does not change what the bar shows")

        h.compositor.activate(app: ta.app)
        #expect(h.spin { tc_shell_focused(shell) == ta.app && told() == "menus.org.otorongo.a.1" })

        #expect(tc_menu_set_address(wa, ""))
        #expect(h.spin { told() == "" }, "withdrawn")
        #expect(h.compositor.menuAddressCount == 1)
        tc_window_destroy(wb)
        #expect(h.spin { h.compositor.menuAddressCount == 0 }, "forgotten with its surface")
    }

    /// Any window of the application may carry the address: menus are the
    /// application's, as in Jaguar.
    @Test func anotherWindowOfTheSameApplicationSpeaksForIt() throws {
        let (h, shell, a, _) = try setUp()
        let (w1, _) = try h.window(a, title: "One", app: "org.otorongo.a")
        let (_, t2) = try h.window(a, title: "Two", app: "org.otorongo.a")
        #expect(h.spin { tc_shell_focused(shell) == t2.app })
        #expect(tc_menu_set_address(w1, "menus.org.otorongo.a.1"))
        #expect(h.spin { String(cString: tc_shell_focused_address(shell)) == "menus.org.otorongo.a.1" })
    }

    @Test func aBadAddressIsAProtocolError() throws {
        let (h, _, a, _) = try setUp()
        let (w, _) = try h.window(a, title: "A", app: "org.otorongo.a")
        #expect(tc_menu_set_address(w, "menus/../etc"))
        #expect(h.spin { !tc_pump(a) }, "the client is disconnected")
        #expect(h.compositor.menuAddressCount == 0)
    }

    @Test func hideHideOthersAndShowAll() throws {
        let (h, shell, a, b) = try setUp()
        let (_, ta) = try h.window(a, title: "A", app: "org.otorongo.a")
        let (_, tb) = try h.window(b, title: "B", app: "org.otorongo.b")
        tc_shell_hide_app(shell, tb.app)
        #expect(h.spin { tb.hidden && !tb.visible })
        #expect(h.seat.focused === ta, "the next application in front gets the keyboard")
        tc_shell_hide_others(shell, tb.app)
        #expect(h.spin { ta.hidden })
        tc_shell_show_all(shell)
        #expect(h.spin { !ta.hidden && !tb.hidden && ta.visible && tb.visible })
        tc_shell_hide_app(shell, ta.app)
        h.spin(frames: 2)
        tc_shell_activate_app(shell, ta.app)
        #expect(h.spin { !ta.hidden && h.seat.focused === ta }, "activating shows a hidden application")
    }

    /// ⌘-Tab goes to the shell that took switching, which hears when ⌘ is
    /// let go, or that Esc called it off; with none taking it the
    /// WindowServer cycles.
    @Test func switchingBelongsToTheShellThatTakesIt() throws {
        let (h, shell, a, b) = try setUp()
        let (_, ta) = try h.window(a, app: "org.otorongo.a")
        let (_, tb) = try h.window(b, app: "org.otorongo.b")
        #expect(h.compositor.frontApplication == tb.app)
        h.key(125, true); h.tap(15); h.key(125, false)
        #expect(h.spin { h.compositor.frontApplication == ta.app }, "nobody took it")
        #expect(tc_shell_switches(shell) == 0)

        tc_shell_take_switching(shell)
        h.spin(frames: 2)
        h.key(125, true); h.tap(15); h.tap(15)
        #expect(h.spin { tc_shell_switches(shell) == 2 })
        #expect(tc_shell_switch_ends(shell) == 0 && h.compositor.frontApplication == ta.app)
        h.key(125, false)
        #expect(h.spin { tc_shell_switch_ends(shell) == 1 && tc_shell_switch_cancelled(shell) == 0 })

        h.key(125, true); h.tap(15); h.tap(1); h.key(125, false)
        #expect(h.spin { tc_shell_switch_ends(shell) == 2 && tc_shell_switch_cancelled(shell) == 1 })
        h.spin(frames: 4)
        #expect(tc_shell_switch_ends(shell) == 2, "once for each")
        // ⌘ let go with no switching under way says nothing.
        h.key(125, true); h.key(125, false)
        h.spin(frames: 4)
        #expect(tc_shell_switch_ends(shell) == 2)
        _ = tb
    }

    @Test func theWindowServersKeysGoToTheShell() throws {
        let (h, shell, a, b) = try setUp()
        let (_, ta) = try h.window(a, app: "org.otorongo.a")
        _ = try h.window(b, app: "org.otorongo.b")
        h.compositor.activate(app: ta.app)
        tc_shell_take_switching(shell)
        h.spin(frames: 2)
        h.key(56, true); h.key(125, true)   // ⌥ ⌘
        h.tap(1)                            // Esc: Force Quit
        h.key(56, false)
        h.tap(15)                           // ⌘-Tab
        h.key(125, false)
        #expect(h.spin { tc_shell_force_quit_requests(shell) == 1 && tc_shell_switches(shell) == 1 })
        #expect(tc_shell_force_quit_app(shell) == ta.app, "the application in front is selected")
        #expect(h.seat.focused === ta, "with a shell listening, ⌘-Tab is its to draw")
    }

    @Test func forceQuitNeverKillsTheWindowServer() throws {
        let (h, shell, a, _) = try setUp()
        let (_, ta) = try h.window(a, app: "org.otorongo.a")
        tc_shell_force_quit(shell, ta.app)
        h.spin(frames: 4)
        // The test client is this process, which is the WindowServer's own.
        #expect(h.compositor.forceQuits == 0)
    }

    /// An application behind can't put itself in front by asking; the one in
    /// front can let another come (PHASE4 S3.0).
    @Test func onlyTheApplicationInFrontCanHandOverTheFront() throws {
        let h = try Harness()
        let back = try h.connect(), front = try h.connect()
        let (bw, tb) = try h.window(back, app: "org.otorongo.back")
        let (fw, tf) = try h.window(front, app: "org.otorongo.front")
        #expect(h.compositor.frontApplication == tf.app)
        // Its own token, with no input behind it.
        #expect(tc_request_token(bw, "org.otorongo.back"))
        #expect(h.spin { tc_token(back) != nil })
        #expect(tc_activate(bw, try #require(tc_token(back))))
        #expect(h.spin { h.compositor.activationsRefused == 1 })
        #expect(h.seat.focused === tf && h.compositor.frontApplication == tf.app)
        // The front one's token, handed to the other.
        #expect(tc_request_token(fw, "org.otorongo.back"))
        #expect(h.spin { tc_token(front) != nil })
        #expect(tc_activate(bw, try #require(tc_token(front))))
        #expect(h.spin { h.seat.focused === tb })
        #expect(h.compositor.activationsRefused == 1)
    }

    @Test func aWindowActivatedWithAnotherApplicationsTokenJoinsIt() throws {
        let h = try Harness()
        let launcher = try h.connect(), child = try h.connect()
        let (lw, tl) = try h.window(launcher, title: "Launcher", app: "org.otorongo.app")
        #expect(tc_request_token(lw, "org.otorongo.app"))
        let token = try #require(h.spin { tc_token(launcher) != nil } ? tc_token(launcher) : nil)
        let (cw, tc) = try h.window(child, title: "Second process", app: "org.otorongo.app")
        #expect(tc.app != tl.app)
        #expect(tc_activate(cw, token))
        #expect(h.spin { tc.app == tl.app })
        #expect(h.compositor.applicationsJoined == 1)
        #expect(h.compositor.windows(ofApp: tl.app).count == 2)
    }
}

@Suite struct LayerShellTests {
    @Test func aTopStripReservesSpaceForWindowsAndZoom() throws {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        // Anchored top, left and right: a menu bar 30 high with its zone.
        let bar = try #require(tc_layer_create(shell, 2, 1 | 4 | 8, 0, 30, 30, 0, grey))
        #expect(h.spin { h.compositor.layers.first?.mapped == true })
        let l = try #require(h.compositor.layers.first)
        #expect(l.rect == Rect(x: 0, y: 0, width: 1024, height: 30))
        #expect(tc_window_width(bar) == 1024, "told the width it spans")
        #expect(h.compositor.usableArea.y == 30 && h.compositor.usableArea.height == 738)
        let c = try h.connect()
        let (_, t) = try h.window(c)
        h.compositor.setMaximized(t, true)
        #expect(t.windowRect.y == 30, "zoom stays below the strip")
        // The strip goes: the space comes back.
        tc_window_destroy(bar)
        #expect(h.spin { h.compositor.layers.isEmpty })
        #expect(h.compositor.usableArea.y == Compositor.menuBarHeight)
    }

    /// A layer surface taller than what it takes the pointer in (the Dock
    /// above its shelf) lets the rest through to the window below.
    @Test func aClickOutsideALayersInputRegionReachesTheWindowUnderIt() throws {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        let c = try h.connect()
        let (_, t) = try h.window(c)
        _ = h.keyboard
        // 120 high at the bottom (y 648 to 768); only its lower 60 take input.
        let dock = try #require(tc_layer_create(shell, 2, 2 | 4 | 8, 0, 120, 0, 0, blue))
        #expect(h.spin { h.compositor.layers.first?.mapped == true })
        tc_window_set_input_region(dock, 0, 60, 1024, 60)
        h.spin(frames: 4)
        // A window under all of it.
        t.x = 100; t.y = 600
        h.compositor.relayout(t)
        h.spin(frames: 4)
        let before = tc_buttons(c)
        h.move(to: Double(t.x) + 20, 680)
        h.click()
        #expect(h.spin { tc_buttons(c) > before }, "above the region: the window's")
        let (windows, dockButtons) = (tc_buttons(c), tc_buttons(shell))
        h.move(to: Double(t.x) + 20, 740)
        h.click()
        #expect(h.spin { tc_buttons(shell) > dockButtons })
        #expect(tc_buttons(c) == windows)
    }

    @Test func aClickGivesAnOnDemandLayerTheKeyboard() throws {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        let c = try h.connect()
        let (w, _) = try h.window(c)
        _ = h.keyboard
        // On demand (2), bottom of the display.
        let dock = try #require(tc_layer_create(shell, 2, 2 | 4 | 8, 0, 48, 0, 2, blue))
        #expect(h.spin { h.compositor.layers.first?.mapped == true })
        #expect(h.spin { tc_keyboard_focus_is(c, w) })
        h.move(to: 500, 760)
        h.click()
        #expect(h.spin { tc_keyboard_focus_is(shell, dock) })
        tc_window_destroy(dock)
        #expect(h.spin { tc_keyboard_focus_is(c, w) }, "back to the active window")
    }
}

@Suite struct SessionLockTests {
    /// Jaguar made a new window key at once: it has the keyboard with no
    /// click. Under the lock a new window takes nothing.
    @Test func aNewWindowHasTheKeyboardAtOnceExceptUnderTheLock() throws {
        let h = try Harness(privileged: true)
        let c = try h.connect()
        _ = h.keyboard
        let (w, t) = try h.window(c, title: "New")
        #expect(h.seat.focused === t)
        #expect(h.spin { tc_keyboard_focus_is(c, w) && tc_window_activated(w) })

        let locker = try h.connectPrivileged()
        #expect(tc_lock(locker))
        let surface = try #require(tc_lock_surface(locker, grey))
        #expect(h.spin { tc_locked(locker) == 1 })
        let (_, late) = try h.window(c, title: "Under the lock")
        #expect(h.seat.focused === t && h.seat.focused !== late)
        #expect(h.spin { tc_keyboard_focus_is(locker, surface) })
    }

    @Test func theLockHidesEverythingAndHoldsTheKeyboard() throws {
        let h = try Harness(privileged: true)
        let locker = try h.connectPrivileged()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        _ = h.keyboard
        #expect(h.spin { tc_keyboard_focus_is(c, w) })
        #expect(tc_lock(locker))
        let surface = try #require(tc_lock_surface(locker, grey))
        #expect(h.spin { tc_locked(locker) == 1 }, "locked is said after a frame")
        #expect(h.compositor.locked && h.server.scenes.allSatisfy(\.locked))
        #expect(tc_window_width(surface) == 1024 && tc_window_height(surface) == 768)
        #expect(h.spin { tc_keyboard_focus_is(locker, surface) })
        // Behind the lock: a click reaches nothing, focus does not move.
        h.move(to: Double(t.x) + 10, Double(t.y) + 10)
        h.click()
        #expect(tc_buttons(c) == 0 && !tc_keyboard_focus_is(c, w))
        // A second lock is refused.
        let other = try h.connectPrivileged()
        #expect(tc_lock(other))
        #expect(h.spin { tc_lock_finished(other) == 1 })
        // Unlocked: the window has the keyboard again.
        tc_unlock(locker)
        #expect(h.spin { !h.compositor.locked })
        #expect(h.spin { tc_keyboard_focus_is(c, w) })
    }

    @Test func aLockAbandonedByItsClientStaysLockedUntilAnotherTakesOver() throws {
        let h = try Harness(privileged: true)
        var locker: OpaquePointer? = try h.connectPrivileged()
        #expect(tc_lock(locker!))
        _ = try #require(tc_lock_surface(locker!, grey))
        #expect(h.spin { tc_locked(locker!) == 1 })
        // The lock client dies without unlocking.
        h.drop(locker!)
        locker = nil
        h.spin(frames: 4)
        let lock = try #require(h.compositor.lock)
        #expect(lock.locked && lock.abandoned && lock.abandonments == 1)
        let rescuer = try h.connectPrivileged()
        #expect(tc_lock(rescuer))
        _ = try #require(tc_lock_surface(rescuer, grey))
        #expect(h.spin { tc_locked(rescuer) == 1 })
        tc_unlock(rescuer)
        #expect(h.spin { !h.compositor.locked })
    }
}

@Suite struct InputProtocolTests {
    @Test func aLockedPointerStaysWhileDeltasArrive() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        h.move(to: Double(t.x) + 50, Double(t.y) + 50)
        #expect(h.spin { tc_pointer_focus_is(c, w) })
        #expect(tc_lock_pointer(w))
        #expect(h.spin { tc_pointer_locks(c) == 1 })
        let before = (h.seat.cursorX, h.seat.cursorY)
        tw_stand_in_pointer_move_relative(h.pointer, 40, 25, 5)
        #expect(h.spin { tc_relative_motions(c) >= 1 })
        #expect(h.seat.cursorX == before.0 && h.seat.cursorY == before.1, "the pointer did not move")
        #expect((h.compositor.constraints?.held ?? 0) >= 1)
    }

    @Test func aVisibleInhibitorHoldsIdleOff() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        #expect(tc_idle_inhibit(w))
        #expect(h.spin { h.compositor.idle?.inhibited == true })
        h.compositor.setMinimized(t, true)
        #expect(h.compositor.idle?.inhibited == false, "a hidden window cannot keep the session awake")
        h.compositor.setMinimized(t, false)
        #expect(h.compositor.idle?.inhibited == true)
    }

    @Test func aTextInputIsEnteredAndEnabledWithTheKeyboard() throws {
        let h = try Harness()
        let c = try h.connect()
        _ = h.keyboard
        #expect(tc_text_input(c))
        _ = try h.window(c)
        #expect(h.spin { tc_text_enters(c) >= 1 })
        #expect(h.spin { (h.compositor.textInput?.enables ?? 0) >= 1 })
    }
}

@Suite struct OutputAndListTests {
    @Test func outputManagementTestsAndAppliesWholeOrNotAtAll() throws {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        #expect(tc_output_manager_bind(shell))
        #expect(h.spin { tc_output_heads(shell) == 1 })
        h.spin(frames: 4)
        #expect(tc_output_configure(shell, false, 0, 1))
        #expect(h.spin { tc_output_succeeded(shell) == 1 })
        // A scale outside 0.5…4 is refused.
        #expect(tc_output_configure(shell, true, 0, 9))
        #expect(h.spin { tc_output_failed(shell) == 1 })
        #expect(h.compositor.layout.main?.width == 1024)
        // Scale 2: the display is 512 points wide.
        h.spin(frames: 4)
        #expect(tc_output_configure(shell, true, 0, 2))
        #expect(h.spin { tc_output_succeeded(shell) == 2 })
        #expect(h.compositor.layout.main?.width == 512 && h.compositor.layout.main?.scale == 2)
        #expect(h.server.scenes.first?.scale == 2)
    }

    @Test func theShellSeesEveryWindowInTheToplevelList() throws {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        #expect(tc_toplevel_list_bind(shell))
        let c = try h.connect()
        _ = try h.window(c, title: "One")
        _ = try h.window(c, title: "Two")
        #expect(h.spin { tc_foreign_toplevels(shell) == 2 })
    }
}
}
