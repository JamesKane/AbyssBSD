// SPDX-License-Identifier: BSD-2-Clause
//
// The listing pushed to a shell that watches (PHASE4 S3.4, D6).

import Testing
import CWaylandTestClient
@testable import WindowServerCore

extension Wlroots {
@Suite struct ShellWatchTests {
    private struct Desk {
        let h: Harness
        let shell: OpaquePointer

        init() throws {
            h = try Harness(privileged: true)
            shell = try h.connectPrivileged()
            #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
        }

        var last: (apps: Int, windows: Int) {
            (Int(tc_shell_pushed_applications(shell)), Int(tc_shell_pushed_windows(shell)))
        }

        /// Wait for a pushed listing that says this.
        func told(_ apps: Int, _ windows: Int) -> Bool {
            h.spin { tc_shell_changes(shell) > 0 && last == (apps, windows) }
        }
    }

    @Test func aWatchingShellIsSentTheListingAtOnceAndAfterEachChange() throws {
        let d = try Desk()
        tc_shell_watch(d.shell)
        #expect(d.told(0, 0), "at once, with nothing there")
        let app = try d.h.connect()
        let (first, top) = try d.h.window(app, app: "org.otorongo.one")
        #expect(d.told(1, 1))
        let (second, _) = try d.h.window(app, title: "Two", app: "org.otorongo.one")
        #expect(d.told(1, 2))

        for (what, change) in [("minimise", { d.h.compositor.setMinimized(top, true) }),
                               ("hide", { d.h.compositor.setHidden(app: top.app, true) }),
                               ("show", { d.h.compositor.setHidden(app: top.app, false) }),
                               ("retitle", { tc_window_set_title(second, "Renamed") })] {
            let before = tc_shell_changes(d.shell)
            change()
            #expect(d.h.spin { tc_shell_changes(d.shell) > before }, "\(what)")
        }
        tc_window_destroy(second)
        #expect(d.told(1, 1))
        tc_window_destroy(first)
        #expect(d.told(0, 0), "with no menus it is gone")
    }

    @Test func changesMadeTogetherAreSentAsOne() throws {
        let d = try Desk()
        let app = try d.h.connect()
        let (_, top) = try d.h.window(app, app: "org.otorongo.one")
        tc_shell_watch(d.shell)
        #expect(d.told(1, 1))
        d.h.spin(frames: 4)
        let before = d.h.compositor.listingsPushed
        d.h.compositor.setMinimized(top, true)
        d.h.compositor.setHidden(app: top.app, true)
        d.h.compositor.setHidden(app: top.app, false)
        d.h.spin(frames: 4)
        #expect(d.h.compositor.listingsPushed == before + 1)
    }

    /// An application that has menus runs on with no window: a pushed
    /// listing has it, until it quits. `list` is as it was.
    @Test func anApplicationWithNoWindowAndMenusIsStillListed() throws {
        let d = try Desk()
        let app = try d.h.connect()
        let (window, _) = try d.h.window(app, app: "org.otorongo.menus")
        #expect(tc_menu_set_address(window, "menus.watch.1"))
        tc_shell_watch(d.shell)
        #expect(d.told(1, 1))
        tc_window_destroy(window)
        #expect(d.told(1, 0))
        let (dones, apps) = (tc_shell_dones(d.shell), tc_shell_applications(d.shell))
        tc_shell_list(d.shell)
        #expect(d.h.spin { tc_shell_dones(d.shell) > dones })
        #expect(tc_shell_applications(d.shell) == apps, "list names only applications with windows")
        d.h.disconnect(app)
        #expect(d.told(0, 0))
    }

    /// The shell's own windows (the menu bar's About panel) are not an
    /// application's: no Dock or switcher should show them.
    @Test func theShellsOwnWindowsAreNotListed() throws {
        let d = try Desk()
        let app = try d.h.connect()
        _ = try d.h.window(app, app: "org.otorongo.one")
        tc_shell_watch(d.shell)
        #expect(d.told(1, 1))
        let before = tc_shell_changes(d.shell)
        _ = try d.h.window(d.shell, app: "org.otorongo.bar")
        #expect(d.h.spin { tc_shell_changes(d.shell) > before })
        d.h.spin(frames: 4)
        #expect(d.last == (1, 1))
    }

    /// A title and an app id as long as an application can send them don't
    /// cost the shell its connection.
    @Test func aVeryLongTitleDoesNotEndTheShellsConnection() throws {
        let d = try Desk()
        tc_shell_watch(d.shell)
        #expect(d.told(0, 0))
        let app = try d.h.connect()
        let long = String(repeating: "x", count: 4076)
        _ = try d.h.window(app, title: long, app: long)
        #expect(d.told(1, 1))
        _ = try d.h.window(app, title: "Two", app: long)
        #expect(d.told(1, 2))
    }

    @Test func aShellThatDidNotAskIsSentNothing() throws {
        let d = try Desk()
        let app = try d.h.connect()
        _ = try d.h.window(app, app: "org.otorongo.one")
        d.h.spin(frames: 4)
        #expect(tc_shell_changes(d.shell) == 0 && d.h.compositor.listingsPushed == 0)
    }
}
}
