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

    /// One that quits with its window open goes the same way.
    @Test func aClientThatDiesWithAWindowOpenDoesNotStay() throws {
        let d = try Desk(menus: true)
        d.h.drop(d.front)
        #expect(d.h.spin { d.told.app == d.backTop.app })
        #expect(d.h.seat.focused === d.backTop)
    }
}
}
