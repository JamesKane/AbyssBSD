// SPDX-License-Identifier: BSD-2-Clause
//
// gtk_shell1 (PHASE4 S6.2) with real clients: the capabilities follow the
// menu bar, a GTK window's D-Bus menus reach dbus-bridge (here a recorder
// standing in for the sender) and its address reaches the shell, and
// whatever a client sends costs nobody else anything.

import Testing
import CWlroots
import CWaylandTestClient
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) @testable import WindowServerCore

#if canImport(Glibc)
import Glibc
#endif

extension Wlroots {
@Suite struct GtkShellTests {
    /// What the compositor would have sent dbus-bridge.
    final class Bridge {
        var messages: [Msg] = []
        var sets: [ForeignMenuWire.Properties] { messages.compactMap(ForeignMenuWire.properties) }
        var clears: [UInt64] { messages.compactMap(ForeignMenuWire.cleared) }
    }

    private func setUp(bar: Bool = true) throws -> (Harness, Bridge, shell: OpaquePointer, app: OpaquePointer) {
        let h = try Harness(privileged: true)
        let bridge = Bridge()
        h.compositor.bridgeSink = { bridge.messages.append($0) }
        let shell = try h.connectPrivileged()
        #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
        if bar { tc_shell_take_key_equivalents(shell) }
        let app = try h.connect()
        #expect(tc_gtk_bind(app, 5))
        h.spin { tc_gtk_capability_events(app) > 0 }
        return (h, bridge, shell, app)
    }

    private func told(_ shell: OpaquePointer) -> String { String(cString: tc_shell_focused_address(shell)) }

    /// GTK's own values: what gedit would send.
    private func gedit(_ s: OpaquePointer?, menubar: String? = "/org/gnome/gedit/menus/menubar",
                       unique: String? = ":1.42") {
        tc_gtk_set_dbus_properties(s, "org.gnome.gedit", "/org/gnome/gedit/menus/appmenu", menubar,
                                   "/org/gnome/gedit/window/1", "/org/gnome/gedit", unique)
    }

    // MARK: Capabilities

    @Test func noMenuBarNoCapabilities() throws {
        let (h, _, _, app) = try setUp(bar: false)
        #expect(tc_has_global(app, "gtk_shell1"), "offered to an ordinary client")
        #expect(h.spin { tc_gtk_capability_events(app) == 1 })
        #expect(tc_gtk_capabilities(app) == 0, "GTK keeps its menus in its windows")
    }

    @Test func theCapabilitiesFollowTheMenuBar() throws {
        let (h, _, shell, app) = try setUp(bar: false)
        #expect(h.spin { tc_gtk_capability_events(app) == 1 } && tc_gtk_capabilities(app) == 0)

        // A shell that isn't the menu bar (the Dock) changes nothing.
        let dock = try h.connectPrivileged()
        #expect(tc_shell_bind(dock, tc_global_name(dock, "otorongo_shell_v1")))
        h.spin(frames: 5)
        #expect(tc_gtk_capability_events(app) == 1)

        tc_shell_take_key_equivalents(shell)
        #expect(h.spin { tc_gtk_capabilities(app) == Compositor.gtkGlobalMenuBar }, "the bar came")
        #expect(tc_gtk_capability_events(app) == 2)
        let later = try h.connect()
        #expect(tc_gtk_bind(later, 1))
        #expect(h.spin { tc_gtk_capability_events(later) == 1 } && tc_gtk_capabilities(later) == Compositor.gtkGlobalMenuBar,
                "a binding made while the bar runs hears it at once")

        h.drop(shell)
        #expect(h.spin { tc_gtk_capabilities(app) == 0 && tc_gtk_capabilities(later) == 0 }, "the bar went")
        #expect(tc_gtk_capability_events(app) == 3)
        h.drop(dock)
        h.spin(frames: 5)
        #expect(tc_gtk_capability_events(app) == 3, "said once per change")
    }

    // MARK: Menus

    @Test func aGtkWindowsMenusReachTheBridgeAndTheShell() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w, t) = try h.window(app, title: "gedit", app: "org.gnome.gedit")
        let s = try #require(tc_gtk_surface(w))
        gedit(s)
        #expect(h.spin { bridge.messages.count == 1 })
        let expected = ForeignMenuWire.Properties(
            window: UInt64(t.id), pid: getpid(), appID: "org.gnome.gedit", uniqueName: ":1.42",
            appMenuPath: "/org/gnome/gedit/menus/appmenu", menuBarPath: "/org/gnome/gedit/menus/menubar",
            windowPath: "/org/gnome/gedit/window/1", applicationPath: "/org/gnome/gedit")
        #expect(bridge.sets == [expected])
        #expect(h.spin { told(shell) == expected.address })
        #expect(h.compositor.gtkMenuCount == 1)

        // The same again is no news.
        gedit(s)
        h.spin(frames: 5)
        #expect(bridge.messages.count == 1)
        // Withdrawn (all null): cleared, and the bar shows none.
        tc_gtk_set_dbus_properties(s, nil, nil, nil, nil, nil, nil)
        #expect(h.spin { told(shell) == "" })
        #expect(bridge.clears == [UInt64(t.id)])
        #expect(h.compositor.gtkMenuCount == 0)
        #expect(tc_pump(app))
    }

    @Test func anAddressFromTheMenuProtocolWins() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w, _) = try h.window(app, title: "both", app: "org.gnome.gedit")
        let s = try #require(tc_gtk_surface(w))
        gedit(s)
        #expect(h.spin { told(shell).hasPrefix("menus.org.gnome.gedit") })
        let gtk = told(shell)
        #expect(tc_menu_set_address(w, "menus.org.otorongo.own.1"))
        #expect(h.spin { told(shell) == "menus.org.otorongo.own.1" }, "set after GTK's")
        #expect(tc_menu_set_address(w, ""))
        #expect(h.spin { told(shell) == gtk }, "withdrawn: GTK's again")

        // The other order.
        let (w2, _) = try h.window(app, title: "two", app: "org.gnome.gedit")
        #expect(tc_menu_set_address(w2, "menus.org.otorongo.own.1"))
        #expect(h.spin { told(shell) == "menus.org.otorongo.own.1" })
        let s2 = try #require(tc_gtk_surface(w2))
        gedit(s2)
        #expect(h.spin { bridge.sets.count == 2 })
        h.spin(frames: 5)
        #expect(told(shell) == "menus.org.otorongo.own.1", "set before GTK's")
    }

    @Test func clearedOnceWhenTheWindowGoes() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w1, t1) = try h.window(app, title: "one", app: "org.gnome.gedit")
        let s = try #require(tc_gtk_surface(w1))
        gedit(s)
        #expect(h.spin { !told(shell).isEmpty })
        _ = try h.window(app, title: "two", app: "org.gnome.gedit")
        h.compositor.activate(window: t1)
        tc_window_destroy(w1)
        #expect(h.spin { bridge.clears == [UInt64(t1.id)] })
        #expect(h.spin { told(shell) == "" }, "a GTK window's address doesn't outlive it")
        tc_gtk_release(s)
        h.spin(frames: 5)
        #expect(bridge.clears.count == 1 && bridge.sets.count == 1, "one clear per set")
        #expect(h.compositor.gtkSurfaceCount == 0 && h.compositor.gtkMenuCount == 0)
    }

    /// Unlike an Otorongo application's, a GTK window's address is not the
    /// application's: with its last window gone, it doesn't stay in front.
    @Test func aGtkAddressDoesntKeepItsApplicationInFront() throws {
        let (h, _, shell, app) = try setUp()
        let other = try h.connect()
        let (_, to) = try h.window(other, title: "other", app: "org.otorongo.other")
        let (w, t) = try h.window(app, title: "gedit", app: "org.gnome.gedit")
        let s = try #require(tc_gtk_surface(w))
        gedit(s)
        #expect(h.spin { !told(shell).isEmpty && tc_shell_focused(shell) == t.app })
        tc_window_destroy(w)
        #expect(h.spin { tc_shell_focused(shell) == to.app })
        #expect(told(shell) == "")
        #expect(tc_pump(app))
    }

    /// GTK's own order: the properties come before the window's first
    /// buffer, so the address is there when it maps (and so when the
    /// application is remembered), and still isn't the application's.
    @Test func propertiesBeforeTheWindowMaps() throws {
        let (h, bridge, shell, app) = try setUp()
        let other = try h.connect()
        let (_, to) = try h.window(other, title: "other", app: "org.otorongo.other")
        let before = Set(h.compositor.toplevels.map { ObjectIdentifier($0) })
        // Variables, not literals inside `#require(...)`: a C string made
        // there is not the one the call was given by the time it is sent
        // (the server saw a title that wasn't UTF-8, on FreeBSD).
        let title = "gedit", appID = "org.gnome.gedit"
        let created = tc_window_create(app, 300, 200, title, appID, TC_DECORATION_SERVER, 0xFFFF_0000)
        let w = try #require(created)
        let s = try #require(tc_gtk_surface(w))
        gedit(s)
        var t: Toplevel?
        #expect(h.spin {
            t = h.compositor.toplevels.first { !before.contains(ObjectIdentifier($0)) && $0.mapped }
            return t != nil
        })
        let mapped = try #require(t)
        #expect(bridge.sets.map(\.window) == [UInt64(mapped.id)])
        #expect(h.spin { tc_shell_focused(shell) == mapped.app && told(shell) == bridge.sets.first?.address })
        tc_window_destroy(w)
        #expect(h.spin { tc_shell_focused(shell) == to.app }, "it doesn't stay in front on its window's menus")
        #expect(told(shell) == "")
    }

    @Test func clearedWhenReleasedOrTheClientGoes() throws {
        let (h, bridge, _, app) = try setUp()
        let (w, t) = try h.window(app, title: "gedit", app: "org.gnome.gedit")
        let s = try #require(tc_gtk_surface(w))
        gedit(s)
        #expect(h.spin { bridge.sets.count == 1 })
        tc_gtk_release(s)
        #expect(h.spin { bridge.clears == [UInt64(t.id)] })
        // A new object for the same surface is fine once the old one went.
        let again = try #require(tc_gtk_surface(w))
        gedit(again)
        #expect(h.spin { bridge.sets.count == 2 })
        h.drop(app)
        #expect(h.spin { bridge.clears.count == 2 })
        #expect(h.compositor.gtkSurfaceCount == 0 && h.compositor.gtkMenuCount == 0)
    }

    // MARK: What a client may get wrong

    @Test func aSecondGtkSurfaceForOneSurfaceIsAProtocolError() throws {
        let (h, _, shell, app) = try setUp()
        let (w, _) = try h.window(app)
        _ = try #require(tc_gtk_surface(w))
        _ = try #require(tc_gtk_surface(w))
        #expect(h.spin { !tc_pump(app) }, "the client is disconnected")
        #expect(tc_pump(shell))
        #expect(h.spin { h.compositor.gtkSurfaceCount == 0 })
    }

    @Test func noMenuBarPathOrNoBusNameIsNoMenus() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w, _) = try h.window(app, title: "gedit", app: "org.gnome.gedit")
        let s = try #require(tc_gtk_surface(w))
        gedit(s, menubar: nil)
        gedit(s, unique: nil)
        gedit(s, menubar: "")
        h.spin(frames: 10)
        #expect(bridge.messages.isEmpty, "nothing to serve, so nothing sent")
        #expect(told(shell) == "")
        #expect(tc_pump(app))
    }

    @Test func hostileStringsCostOnlyTheirWindowsMenus() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w, t) = try h.window(app, title: "gedit", app: "org.gnome.gedit")
        let s = try #require(tc_gtk_surface(w))
        gedit(s)
        #expect(h.spin { bridge.sets.count == 1 })
        let long = "/" + String(repeating: "a", count: ForeignMenuWire.stringBytes)
        // Under libwayland's 4096-byte message, with the other five.
        let bad = [long, "/org/gnome/caf\u{E9}", "/with space", "/tab\there", String(repeating: "x", count: 3000)]
        for b in bad {
            gedit(s)
            #expect(h.spin { !told(shell).isEmpty })
            gedit(s, menubar: b)
            #expect(h.spin { told(shell) == "" }, "\(b.prefix(20)): withdrawn")
        }
        #expect(tc_pump(app), "not a protocol error")
        #expect(bridge.sets.count == bad.count && bridge.clears.count == bad.count)
        #expect(bridge.clears.allSatisfy { $0 == UInt64(t.id) })
        // Exactly at the limit is fine.
        let atLimit = "/" + String(repeating: "a", count: ForeignMenuWire.stringBytes - 1)
        gedit(s, menubar: atLimit)
        #expect(h.spin { bridge.sets.last?.menuBarPath == atLimit })
    }

    @Test func aGtkSurfaceWhoseSurfaceWentIsInert() throws {
        let (h, bridge, shell, app) = try setUp()
        let (w, _) = try h.window(app, title: "gedit", app: "org.gnome.gedit")
        let s = try #require(tc_gtk_surface(w))
        tc_gtk_ignored_requests(s)
        h.spin(frames: 5)
        #expect(tc_pump(app), "the requests Otorongo ignores are accepted")
        tc_window_destroy(w)
        #expect(h.spin { h.compositor.gtkSurfaceCount == 0 })
        gedit(s)
        tc_gtk_ignored_requests(s)
        h.spin(frames: 10)
        #expect(bridge.messages.isEmpty && told(shell) == "")
        #expect(tc_pump(app))
        tc_gtk_release(s)
        h.spin(frames: 5)
        #expect(tc_pump(app))
    }
}
}

/// The sender's one pass, without its thread or a bridge.
@Suite struct BridgeSenderPassTests {
    private func set(_ window: UInt64) -> Msg {
        ForeignMenuWire.message(set: .init(window: window, pid: 7, uniqueName: ":1.1", menuBarPath: "/m"))!
    }
    private func wanted(_ list: [(UInt64, UInt64, Msg)]) -> [UInt64: BridgeSender.Wanted] {
        Dictionary(uniqueKeysWithValues: list.map { ($0.0, BridgeSender.Wanted(sequence: $0.1, message: $0.2)) })
    }

    @Test func oldestFirstAndAClearForNothingIsNotSent() {
        var told: Set<UInt64> = [3]
        var sent: [Msg] = []
        let done = BridgeSender.pass(wanted([(1, 2, set(1)), (2, 1, ForeignMenuWire.message(clear: 2)),
                                             (3, 3, ForeignMenuWire.message(clear: 3))]),
                                     told: &told) { sent.append($0); return true }
        #expect(done.map(\.window) == [2, 1, 3])
        #expect(sent.map { ForeignMenuWire.properties($0)?.window ?? ForeignMenuWire.cleared($0) ?? 0 } == [1, 3],
                "window 2 was never told of, so its clear isn't sent")
        #expect(told == [1])
    }

    @Test func aFailedDeliveryLeavesTheRestForLater() {
        var told: Set<UInt64> = []
        var tries = 0
        let all = wanted([(1, 1, set(1)), (2, 2, set(2))])
        let done = BridgeSender.pass(all, told: &told) { _ in tries += 1; return false }
        #expect(done.isEmpty && told.isEmpty && tries == 1, "stops sending at the first failure")
        let later = BridgeSender.pass(all, told: &told) { _ in true }
        #expect(later.map(\.window) == [1, 2] && told == [1, 2])
    }

    /// A clear for a window never told of goes even while the bridge is away.
    @Test func clearsForNothingDontWaitForTheBridge() {
        var told: Set<UInt64> = []
        let all = wanted([(1, 1, set(1)), (2, 2, ForeignMenuWire.message(clear: 2))])
        let done = BridgeSender.pass(all, told: &told) { _ in false }
        #expect(done.map(\.window) == [2] && told.isEmpty)
    }
}
