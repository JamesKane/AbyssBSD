// SPDX-License-Identifier: BSD-2-Clause
//
// org_kde_kwin_appmenu_manager (PHASE4 S7.Q) with real clients: the global
// exists only while a menu bar runs, a Qt window's dbusmenu address reaches
// dbus-bridge (here a recorder standing in for the sender) as a `dbusmenu`
// set and its address reaches the shell, and whatever a client sends costs
// nobody else anything.

import Testing
import CWlroots
import CWaylandTestClient
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) @testable import WindowServerCore

#if canImport(Glibc)
import Glibc
#endif

extension Wlroots {
@Suite struct KdeAppMenuTests {
    private static let global = "org_kde_kwin_appmenu_manager"

    private func setUp() throws -> (Harness, GtkShellTests.Bridge, shell: OpaquePointer, app: OpaquePointer) {
        let h = try Harness(privileged: true)
        let bridge = GtkShellTests.Bridge()
        h.compositor.bridgeSink = { bridge.messages.append($0) }
        let shell = try h.connectPrivileged()
        #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
        tc_shell_take_key_equivalents(shell)
        h.spin(frames: 3)
        let app = try h.connect()
        #expect(h.spin { tc_has_global(app, Self.global) } && tc_kde_bind(app))
        return (h, bridge, shell, app)
    }

    private func told(_ shell: OpaquePointer) -> String { String(cString: tc_shell_focused_address(shell)) }

    private func kcalc(_ a: OpaquePointer?, service: String = ":1.42", path: String = "/MenuBar/1") {
        tc_kde_set_address(a, service, path)
    }

    // MARK: The global follows the menu bar

    @Test func theGlobalIsOfferedOnlyWhileAMenuBarRuns() throws {
        let h = try Harness(privileged: true)
        #expect(!h.compositor.kdeAppMenuOffered)
        let none = try h.connect()
        #expect(!tc_has_global(none, Self.global), "a Qt application started without a bar keeps its menus")

        let shell = try h.connectPrivileged()
        #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
        // A shell that doesn't take key equivalents (the Dock) changes nothing.
        h.spin(frames: 3)
        #expect(!h.compositor.kdeAppMenuOffered)
        tc_shell_take_key_equivalents(shell)
        #expect(h.spin { h.compositor.kdeAppMenuOffered })
        let with = try h.connect()
        #expect(tc_has_global(with, Self.global), "started with a bar running")

        h.drop(shell)
        #expect(h.spin { !h.compositor.kdeAppMenuOffered })
        let after = try h.connect()
        #expect(!tc_has_global(after, Self.global))
        #expect(tc_pump(with), "a client that had bound it is not disturbed")
    }

    // MARK: Menus

    @Test func aQtWindowsMenusReachTheBridgeAndTheShell() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w, t) = try h.window(app, title: "kcalc", app: "org.kde.kcalc")
        let a = try #require(tc_kde_appmenu(w))
        kcalc(a)
        #expect(h.spin { bridge.messages.count == 1 })
        let expected = ForeignMenuWire.Properties(
            window: UInt64(t.id), pid: getpid(), appID: "org.kde.kcalc", uniqueName: ":1.42",
            menuBarPath: "/MenuBar/1", kind: .dbusmenu)
        #expect(bridge.sets == [expected])
        #expect(h.spin { told(shell) == expected.address })
        #expect(h.compositor.kdeMenuCount == 1 && h.compositor.kdeObjectCount == 1)

        kcalc(a)
        h.spin(frames: 5)
        #expect(bridge.messages.count == 1, "the same again is no news")
        // Another address for the same window replaces the first.
        kcalc(a, path: "/MenuBar/2")
        #expect(h.spin { bridge.sets.last?.menuBarPath == "/MenuBar/2" })
        // Withdrawn: cleared, and the bar shows none.
        kcalc(a, service: "", path: "")
        #expect(h.spin { told(shell) == "" })
        #expect(bridge.clears == [UInt64(t.id)])
        #expect(h.compositor.kdeMenuCount == 0)
        #expect(tc_pump(app))
    }

    @Test func gtksAddressWinsOverQtsAndOwnWinsOverBoth() throws {
        let (h, bridge, shell, app) = try setUp()
        #expect(tc_gtk_bind(app, 5))
        let (w, _) = try h.window(app, title: "x", app: "org.example.x")
        kcalc(try #require(tc_kde_appmenu(w)))
        #expect(h.spin { told(shell).hasPrefix("menus.org.example.x") })
        let qt = told(shell)
        let g = try #require(tc_gtk_surface(w))
        tc_gtk_set_dbus_properties(g, "org.gtk.y", nil, "/m", "/w", "/a", ":1.7")
        #expect(h.spin { told(shell).hasPrefix("menus.org.gtk.y") && bridge.sets.count == 2 })
        #expect(told(shell) != qt)
        let gtk = told(shell)
        #expect(tc_menu_set_address(w, "menus.org.otorongo.own.1"))
        #expect(h.spin { told(shell) == "menus.org.otorongo.own.1" })
        #expect(tc_menu_set_address(w, ""))
        #expect(h.spin { told(shell) == gtk })
    }

    @Test func clearedOnceWhenTheWindowGoes() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w1, t1) = try h.window(app, title: "one", app: "org.kde.kcalc")
        let a = try #require(tc_kde_appmenu(w1))
        kcalc(a)
        #expect(h.spin { !told(shell).isEmpty })
        _ = try h.window(app, title: "two", app: "org.kde.kcalc")
        h.compositor.activate(window: t1)
        tc_window_destroy(w1)
        #expect(h.spin { bridge.clears == [UInt64(t1.id)] })
        #expect(h.spin { told(shell) == "" }, "a Qt window's address doesn't outlive it")
        tc_kde_release(a)
        h.spin(frames: 5)
        #expect(bridge.clears.count == 1 && bridge.sets.count == 1, "one clear per set")
        #expect(h.compositor.kdeObjectCount == 0 && h.compositor.kdeMenuCount == 0)
    }

    @Test func clearedWhenReleasedOrTheClientGoes() throws {
        let (h, bridge, _, app) = try setUp()
        let (w, t) = try h.window(app, title: "kcalc", app: "org.kde.kcalc")
        let a = try #require(tc_kde_appmenu(w))
        kcalc(a)
        #expect(h.spin { bridge.sets.count == 1 })
        tc_kde_release(a)
        #expect(h.spin { bridge.clears == [UInt64(t.id)] })
        let again = try #require(tc_kde_appmenu(w))
        kcalc(again)
        #expect(h.spin { bridge.sets.count == 2 })
        h.drop(app)
        #expect(h.spin { bridge.clears.count == 2 })
        #expect(h.compositor.kdeObjectCount == 0 && h.compositor.kdeMenuCount == 0)
    }

    @Test func aNewObjectForTheSameSurfaceReplacesTheOld() throws {
        let (h, bridge, _, app) = try setUp()
        let (w, t) = try h.window(app, title: "kcalc", app: "org.kde.kcalc")
        let first = try #require(tc_kde_appmenu(w))
        kcalc(first)
        #expect(h.spin { bridge.sets.count == 1 })
        let second = try #require(tc_kde_appmenu(w))
        #expect(h.spin { bridge.clears == [UInt64(t.id)] }, "the first one stopped speaking for it")
        kcalc(second, path: "/MenuBar/9")
        #expect(h.spin { bridge.sets.count == 2 })
        // The old one speaks to nobody.
        kcalc(first, path: "/MenuBar/evil")
        h.spin(frames: 5)
        #expect(bridge.sets.count == 2)
        #expect(tc_pump(app))
    }

    // MARK: What a client may get wrong

    @Test func hostileStringsCostOnlyTheirWindowsMenus() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w, t) = try h.window(app, title: "kcalc", app: "org.kde.kcalc")
        let a = try #require(tc_kde_appmenu(w))
        kcalc(a)
        #expect(h.spin { bridge.sets.count == 1 })
        let long = "/" + String(repeating: "a", count: ForeignMenuWire.stringBytes)
        let bad: [(String, String)] = [(":1.1", long), (":1.1", "no-slash"), (":1.1", "/with space"),
                                        (":1.\u{E9}", "/x"), ("", "/x"), (long, "/x"), (":1.1", "/tab\there")]
        for (service, path) in bad {
            kcalc(a)
            #expect(h.spin { !told(shell).isEmpty })
            kcalc(a, service: service, path: path)
            #expect(h.spin { told(shell) == "" }, "\(path.prefix(20)): withdrawn")
        }
        #expect(tc_pump(app), "not a protocol error")
        #expect(bridge.sets.count == bad.count && bridge.clears.count == bad.count)
        #expect(bridge.clears.allSatisfy { $0 == UInt64(t.id) })
        let atLimit = "/" + String(repeating: "a", count: ForeignMenuWire.stringBytes - 1)
        kcalc(a, path: atLimit)
        #expect(h.spin { bridge.sets.last?.menuBarPath == atLimit })
    }
}
}
