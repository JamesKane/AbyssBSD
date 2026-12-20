// SPDX-License-Identifier: BSD-2-Clause
//
// The compositor and the seat with real clients (PHASE2 P2.5, P2.6): a
// headless WindowServer at 1000 Hz, and the C test client speaking Wayland
// as an application does. Both run on the test's thread, in turn, so no
// test waits on a roundtrip; each takes milliseconds.

import Foundation
import Testing
import CWlroots
import CWaylandTestClient
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) @testable import WindowServerCore

#if canImport(Glibc)
import Glibc
@_spi(Otorongo) import Appearance
#endif

private let red: UInt32 = 0xFFFF_0000, green: UInt32 = 0xFF00_FF00, blue: UInt32 = 0xFF00_00FF

/// A headless WindowServer on a private socket, and the clients connected
/// to it.
final class Harness {
    nonisolated(unsafe) private static var counter = 0
    let dir: String
    let server: Server
    private(set) var clients: [OpaquePointer] = []
    let places = MemoryPlaces()

    init(width: Int32 = 1024, height: Int32 = 768, privileged: Bool = false, outputs: [WlrootsSession.HeadlessSize]? = nil) throws {
        Self.counter += 1
        // Short: a Unix socket's path has room for about 100 bytes.
        dir = "\(scratchBase)/ows-\(getpid())-\(Self.counter)"
        mkdir(dir, 0o700)
        server = try Server(.headless(sizes: outputs ?? [.init(width, height)], refreshMilliHz: 1_000_000),
                            socket: dir + "/w", privilegedSocket: privileged ? dir + "/p" : nil, places: places)
    }

    deinit {
        for c in clients { tc_disconnect(c) }
        // As the WindowServer ends: clients gone before the seat is, or a
        // popup still grabbing is destroyed after it (wlroots crashes).
        server.shutdown()
        unlink(dir + "/w"); unlink(dir + "/w.lock"); unlink(dir + "/p")
        rmdir(dir)
    }

    var compositor: Compositor { server.compositor }
    var seat: Seat { server.seat }

    /// The client goes, as one that quit.
    func disconnect(_ c: OpaquePointer) {
        clients.removeAll { $0 == c }
        tc_disconnect(c)
    }

    func connect() throws -> OpaquePointer {
        let c = try #require(tc_connect(dir + "/w"))
        clients.append(c)
        _ = spin { tc_has_global(c, "xdg_wm_base") }
        return c
    }

    /// A shell client, as loginwindow makes one: a connection to the
    /// privileged socket, handed over as a descriptor (WAYLAND_SOCKET).
    func connectPrivileged() throws -> OpaquePointer {
        #if os(Linux)
        let stream = Int32(SOCK_STREAM.rawValue)
        #else
        let stream = SOCK_STREAM
        #endif
        let fd = socket(AF_UNIX, stream, 0)
        try #require(fd >= 0)
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let path = dir + "/p"
        withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for (i, b) in path.utf8.enumerated() where i < buf.count - 1 { buf[i] = b }
        }
        let ok = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Glibc.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        try #require(ok == 0, "connect to the privileged socket")
        // The server accepts it on its next dispatch.
        spin(frames: 2)
        let c = try #require(tc_connect_fd(fd))
        clients.append(c)
        _ = spin { tc_has_global(c, "xdg_wm_base") }
        return c
    }

    /// Disconnect a client, as one that dies does.
    func drop(_ c: OpaquePointer) {
        clients.removeAll { $0 == c }
        tc_disconnect(c)
    }

    /// Run client and server in turn until `done`, or `frames` frames (the default is generous: a wait for something that
    /// never comes costs time, but one that comes late on a loaded or fast machine must not be missed).
    @discardableResult
    func spin(frames: Int = 1200, until done: () -> Bool = { false }) -> Bool {
        for _ in 0..<frames {
            for c in clients { _ = tc_pump(c) }
            server.frame()
            for c in clients { _ = tc_pump(c) }
            if done() { return true }
        }
        return false
    }

    /// A mapped toplevel from `client`: the window made and drawn.
    func window(_ c: OpaquePointer, width: Int32 = 300, height: Int32 = 200, title: String = "Window",
                app: String = "org.otorongo.test", decoration: tc_decoration = TC_DECORATION_SERVER,
                argb: UInt32 = red) throws -> (OpaquePointer, Toplevel) {
        let w = try #require(tc_window_create(c, width, height, title, app, decoration, argb))
        let before = Set(compositor.toplevels.map { ObjectIdentifier($0) })
        var found: Toplevel?
        spin {
            found = compositor.toplevels.first { !before.contains(ObjectIdentifier($0)) && $0.mapped }
            return found != nil
        }
        return (w, try #require(found))
    }

    // MARK: Input

    private(set) lazy var pointer: UnsafeMutablePointer<wlr_pointer> = seat.addStandInPointer()!
    private(set) lazy var keyboard: UnsafeMutablePointer<wlr_keyboard> = seat.addStandInKeyboard()!

    func move(to x: Double, _ y: Double) {
        let b = compositor.layout.bounds
        tw_stand_in_pointer_move(pointer, (x - Double(b.x)) / Double(b.width), (y - Double(b.y)) / Double(b.height), 1)
        spin(frames: 2)
    }

    /// Press and release the left button where the pointer is.
    func click() { press(); release() }
    func press() { tw_stand_in_pointer_button(pointer, 0x110, true, 2); spin(frames: 2) }
    func release() { tw_stand_in_pointer_button(pointer, 0x110, false, 3); spin(frames: 2) }

    func key(_ code: UInt32, _ down: Bool) { tw_stand_in_keyboard_key(keyboard, code, down, 4); spin(frames: 2) }
    func tap(_ code: UInt32) { key(code, true); key(code, false) }
}

/// The middle of a frame part, in layout points.
private func centre(_ r: CGRect, in t: Toplevel) -> (Double, Double) {
    let w = t.windowRect
    return (Double(w.x) + Double(r.midX), Double(w.y) + Double(r.midY))
}

extension Wlroots {
@Suite struct CompositorTests {
    @Test func aWindowMapsInAServerFrameWhereTheCascadeStarts() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        #expect(t.decorated)
        #expect(tc_window_decoration(w) == 2, "configured server-side")
        let area = h.compositor.usableArea
        let first = (x: area.x + Compositor.cascadeOrigin.x, y: area.y + Compositor.cascadeOrigin.y)
        #expect(t.windowRect.x == first.x && t.windowRect.y == first.y, "the frame starts the cascade")
        #expect(t.y == first.y + Int32(FrameMetrics.titleBarHeight), "the content sits a title bar lower")
        let title = try #require(t.titleNode)
        #expect(title.width == 300 && title.height == Int32(FrameMetrics.titleBarHeight))
        #expect(title.x == t.x && title.y == t.y - 23 && t.titleTexture != nil)
        #expect(t.gripNode != nil)
        // The next window is a step down and to the right.
        let (_, t2) = try h.window(c, title: "Second")
        #expect(t2.windowRect.x == first.x + Compositor.cascadeStep)
        #expect(t2.windowRect.y == first.y + Compositor.cascadeStep)
    }

    @Test func serverDecorationsAreOfferedBothWays() throws {
        let h = try Harness()
        let c = try h.connect()
        #expect(tc_has_global(c, "zxdg_decoration_manager_v1"))
        #expect(tc_has_global(c, "org_kde_kwin_server_decoration_manager"))
        let kde = try #require(h.compositor.kdeDecorationManager)
        #expect(kde.pointee.default_mode == UInt32(WLR_SERVER_DECORATION_MANAGER_MODE_SERVER.rawValue))
        // xdg-decoration: asked for server-side, answered server-side.
        let (w, t) = try h.window(c, decoration: TC_DECORATION_SERVER)
        #expect(t.decorated && tc_window_decoration(w) == 2)
        // Asked for client-side (an AppKit app draws its own Aqua frame):
        // answered client-side, no server frame, the shadow from geometry.
        let (cw, own) = try h.window(c, title: "Own frame", decoration: TC_DECORATION_CLIENT)
        #expect(!own.decorated && own.titleNode == nil && tc_window_decoration(cw) == 1)
        // A client that asks nothing draws its own frame.
        let (_, plain) = try h.window(c, title: "Plain", decoration: TC_DECORATION_DONT_ASK)
        #expect(!plain.decorated && plain.titleNode == nil)
        #expect(plain.windowRect == plain.contentRect)
    }

    /// GTK's order: the first commit, a zoom, and only then a server frame
    /// (before any buffer: xdg-decoration refuses one later). The zoomed
    /// size is fitted again, leaving room for the title bar.
    @Test func aWindowZoomedBeforeItAskedForAFrameIsRefitted() throws {
        let h = try Harness()
        let c = try h.connect()
        // Variables: C strings made from literals inside `#require(...)` reach
        // the server garbled on FreeBSD (a title of "tc_window_create(").
        let title = "Zoomed", appID = "org.otorongo.test"
        let w = try #require(tc_window_create(c, 300, 200, title, appID, TC_DECORATION_DONT_ASK, red))
        tc_window_request_maximized(w, true)
        tc_window_request_decoration(w, TC_DECORATION_SERVER)
        var found: Toplevel?
        #expect(h.spin { found = h.compositor.toplevels.first { $0.mapped }; return found != nil })
        let t = try #require(found)
        let area = h.compositor.usableArea
        #expect(t.decorated && tc_window_maximized(w))
        #expect(h.spin { tc_window_height(w) == area.height - 23 && t.height == area.height - 23 })
        #expect(t.windowRect.y == area.y && t.titleNode?.y == area.y)
    }

    @Test func aClickOnATitleBarFocusesAndRaisesThatWindow() throws {
        let h = try Harness()
        let c = try h.connect()
        let (wa, a) = try h.window(c, title: "A")
        let (wb, b) = try h.window(c, title: "B")
        #expect(h.seat.focused === b && h.compositor.toplevels.last === b)
        h.spin { tc_window_activated(wb) }
        // A's title bar, clear of the lights and of B.
        let (x, y) = (Double(a.windowRect.x) + 120, Double(a.windowRect.y) + 10)
        h.move(to: x, y)
        h.click()
        #expect(h.seat.focused === a)
        #expect(h.compositor.toplevels.last === a)
        #expect(h.spin { tc_window_activated(wa) && !tc_window_activated(wb) })
        #expect(h.server.stage.order(in: .windows).last === a.gripNode, "A's nodes are on top")
    }

    @Test func theCloseLightClosesOnReleaseInsideIt() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        let (x, y) = centre(FrameMetrics.closeBox, in: t)
        h.move(to: x, y)
        #expect(t.lights == .hover, "hovering a light shows the symbols")
        h.press()
        #expect(t.lights == .pressed(.close))
        // Dragged off before release: nothing happens.
        h.move(to: x + 200, y + 60)
        h.release()
        #expect(tc_window_closes(w) == 0)
        h.move(to: x, y)
        h.click()
        #expect(h.spin { tc_window_closes(w) == 1 })
    }

    @Test func theGrowBoxResizesAndTheTitleBarMoves() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        let start = t.contentRect
        h.move(to: Double(start.x + start.width) - 4, Double(start.y + start.height) - 4)
        h.press()
        #expect(h.compositor.resizing === t)
        h.move(to: Double(start.x + start.width) + 46, Double(start.y + start.height) + 36)
        h.release()
        #expect(h.spin { tc_window_width(w) == start.width + 50 && tc_window_height(w) == start.height + 40 })
        #expect(h.spin { t.width == start.width + 50 })
        #expect(t.x == start.x && t.y == start.y, "the top-left stays put")
        // Drag the title bar.
        h.move(to: Double(t.x) + 150, Double(t.y) - 10)
        h.press()
        h.move(to: Double(t.x) + 250, Double(t.y) + 40)
        h.release()
        #expect(t.x == start.x + 100 && t.y == start.y + 50)
        #expect(h.compositor.movesStarted == 1)
    }

    @Test func zoomAndMinimise() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        let (zx, zy) = centre(FrameMetrics.zoomBox, in: t)
        h.move(to: zx, zy)
        h.click()
        let area = h.compositor.usableArea
        #expect(h.spin { tc_window_maximized(w) && tc_window_width(w) == area.width
                         && tc_window_height(w) == area.height - 23 })
        #expect(h.spin { t.windowRect.y == area.y && t.width == area.width })
        let (mx, my) = centre(FrameMetrics.minimizeBox, in: t)
        h.move(to: mx, my)
        h.click()
        #expect(t.minimized && h.seat.focused == nil)
        #expect(h.spin { tc_window_suspended(w) })
        #expect(h.compositor.visibleToplevelsFrontToBack.isEmpty)
        // Activating the application brings it back.
        h.compositor.activate(application: t.client)
        #expect(!t.minimized && h.seat.focused === t)
    }

    @Test func aPopupPaintsAboveItsWindow() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c, argb: red)
        _ = try #require(tc_popup_create(w, 20, 20, 60, 40, green))
        #expect(h.spin { h.compositor.popups.first?.mapped == true && h.compositor.popups.first?.node != nil })
        let p = try #require(h.compositor.popups.first)
        let o = try #require(p.origin)
        #expect(o.x == t.x + 20 && o.y == t.y + 20)
        let cap = try #require(h.server.outputs[0].captureRGB())
        func px(_ x: Int32, _ y: Int32) -> (UInt8, UInt8, UInt8) {
            let i = (Int(y) * cap.width + Int(x)) * 3
            return (cap.rgb[i], cap.rgb[i + 1], cap.rgb[i + 2])
        }
        #expect(px(o.x + 10, o.y + 10) == (0, 255, 0), "the popup, over the window")
        #expect(px(t.x + 5, t.y + 5) == (255, 0, 0), "the window")
        if case .surface(_, _, _, .popup)? = h.seat.target(at: Double(o.x + 10), Double(o.y + 10)) {} else {
            Issue.record("the popup is not the pointer's target")
        }
        // Jaguar's menu shadow lies under the popup: just below it the window
        // is darkened; well away it is not; the shadow takes no clicks.
        let below = px(o.x + 30, o.y + 40 + 2)
        #expect(below.0 < 250 && below.1 == 0 && below.2 == 0, "\(below)")
        #expect(px(o.x + 30, o.y + 40 + 30) == (255, 0, 0))
        #expect(p.shadowNodes.count == 9)
        if case .surface(_, _, _, .popup)? = h.seat.target(at: Double(o.x + 30), Double(o.y + 40 + 2)) {
            Issue.record("the shadow took the pointer")
        }
    }

    /// A submenu that would leave the display slides back just far enough,
    /// and one that fits isn't moved (PHASE4 S1.5): the box wlroots is given
    /// is in the root window's surface coordinates, whatever the parent.
    @Test func aNestedPopupSlidesOnlyAsFarAsTheDisplayEdge() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c, argb: red)
        func mapped(_ n: Int) -> Bool {
            h.compositor.popups.count == n && h.compositor.popups.allSatisfy { $0.mapped && $0.node != nil }
        }
        let first = try #require(tc_popup_create_sliding(w, 120, 20, 60, 40, green))
        #expect(h.spin { mapped(1) })
        let parent = try #require(h.compositor.popups[0].origin)
        #expect(parent.x == t.surfaceX + 120)
        // Fits, flush with the right edge: stays where it was asked.
        let room = 1024 - parent.x - 50
        _ = try #require(tc_popup_create_sliding(first, room, 0, 50, 30, blue))
        #expect(h.spin { mapped(2) })
        #expect(try #require(h.compositor.popups[1].origin).x == 1024 - 50)
        // 40 px past the edge: slides back to end at it.
        _ = try #require(tc_popup_create_sliding(first, room + 40, 0, 50, 30, blue))
        #expect(h.spin { mapped(3) })
        #expect(try #require(h.compositor.popups[2].origin).x == 1024 - 50)
    }

    /// The same for a client that draws its own shadow, whose window starts
    /// inside its surface: popups are placed from the window, the box is the
    /// surface's.
    @Test func aPopupOfAnInsetWindowEndsAtTheDisplayEdge() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c, decoration: TC_DECORATION_CLIENT, argb: red)
        tc_window_set_geometry(w, 30, 25, 240, 150)
        #expect(h.spin { t.geometry.x == 30 })
        let room = 1024 - (t.surfaceX + 30)
        _ = try #require(tc_popup_create_sliding(w, room + 40, 10, 50, 30, blue))
        #expect(h.spin { h.compositor.popups.first?.mapped == true && h.compositor.popups.first?.node != nil })
        #expect(try #require(h.compositor.popups.first?.origin).x == 1024 - 50)
    }

    /// C6 counts the watched surface's new content and nothing else
    /// (PHASE4 S1.5): not an input that changes nothing, nor another
    /// window's frame (which `inputLatency` alone would take), nor the
    /// surface's own bare commits: the test client makes one every frame,
    /// to ask for the next.
    @Test func aReplyIsOnlyTheWatchedSurfacesNewContent() throws {
        let h = try Harness()
        let c = try h.connect()
        let (other, _) = try h.window(c, title: "Other", argb: red)
        let (watched, t) = try h.window(c, title: "Watched", argb: green)
        h.spin(frames: 6)
        let before = h.server.replyLatency.count
        let input = Mono.now()
        h.compositor.stage.noteInput(at: input)
        h.compositor.stage.expectReply(from: t.surface, inputAt: input)
        h.spin(frames: 4)
        tc_surface_recolor(other, blue)
        h.spin(frames: 6)
        #expect(h.server.replyLatency.count == before)
        #expect(h.compositor.stage.replyWatch.isArmed)
        tc_surface_recolor(watched, blue)
        #expect(h.spin { h.server.replyLatency.count == before + 1 })
        #expect(!h.compositor.stage.replyWatch.isArmed)
        h.spin(frames: 4)
        #expect(h.server.replyLatency.count == before + 1)
    }

    @Test func destroyingTheWatchedSurfaceEndsTheWait() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        h.compositor.stage.expectReply(from: t.surface, inputAt: Mono.now())
        tc_window_destroy(w)
        #expect(h.spin { !h.compositor.stage.replyWatch.isArmed })
    }

    @Test func frameCallbacksKeepAClientDrawing() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, _) = try h.window(c)
        #expect(h.spin { tc_window_frames(w) >= 5 })
    }

    @Test func windowsGroupByApplication() throws {
        let h = try Harness()
        let one = try h.connect(), two = try h.connect()
        let (_, a1) = try h.window(one, title: "A1")
        let (_, a2) = try h.window(one, title: "A2")
        let (_, b) = try h.window(two, title: "B")
        #expect(h.compositor.applications.count == 2)
        #expect(h.compositor.windows(of: a1.client).count == 2)
        // Activating A brings both its windows over B, its frontmost focused.
        h.compositor.activate(application: a1.client)
        let order = h.compositor.toplevels
        #expect(order.firstIndex { $0 === b }! < order.firstIndex { $0 === a1 }!)
        #expect(order.firstIndex { $0 === b }! < order.firstIndex { $0 === a2 }!)
        #expect(h.seat.focused === a2)
        // ⌘-Tab (with no shell yet) cycles to the application behind.
        h.key(125, true)        // left Meta: ⌘
        h.tap(15)               // Tab
        h.key(125, false)
        #expect(h.seat.focused === b)
    }

    @Test func keysReachTheActiveWindowAndTheWindowServerKeepsItsOwn() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, _) = try h.window(c)
        _ = h.keyboard
        #expect(h.spin { tc_keyboard_focus_is(c, w) })
        h.tap(30)               // A
        #expect(h.spin { tc_keys(c) == 1 && tc_last_key(c) == 30 })
        var forceQuit: [OpaquePointer?] = []
        h.seat.onForceQuit = { forceQuit.append($0) }
        h.key(56, true); h.key(125, true)   // ⌥ ⌘
        h.tap(1)                            // Esc
        h.key(125, false); h.key(56, false)
        #expect(forceQuit.count == 1)
        h.spin(frames: 4)
        #expect(tc_keys(c) == 3, "the client saw ⌥ and ⌘, not the Esc")
    }

    /// A keyboard plugged in after the client connected: its very first
    /// keys, sent at once, reach the focused window (the client bound its
    /// wl_keyboard when it connected, because the seat always offers one).
    @Test func aKeyboardPluggedInLateGetsItsFirstKeysThrough() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, _) = try h.window(c)
        #expect(tc_keys(c) == 0)
        _ = h.keyboard          // plugged in now
        h.tap(30)               // A, before the client has had a turn
        #expect(h.spin { tc_keys(c) == 1 && tc_last_key(c) == 30 })
        #expect(tc_keyboard_focus_is(c, w))
    }

    @Test func aWindowReopensWhereItWasLeft() throws {
        let h = try Harness()
        let c = try h.connect()
        var (w, t) = try h.window(c, title: "Doc", app: "org.otorongo.places")
        h.move(to: Double(t.x) + 150, Double(t.y) - 10)
        h.press()
        h.move(to: Double(t.x) + 450, Double(t.y) + 190)
        h.release()
        let left = t.windowRect
        tc_window_destroy(w)
        h.spin { h.compositor.toplevels.isEmpty }
        (w, t) = try h.window(c, title: "Doc", app: "org.otorongo.places")
        #expect(h.compositor.restoredCount == 1)
        #expect(t.windowRect.x == left.x && t.windowRect.y == left.y)
    }

    @Test func theFrameRedrawsOnlyWhenItsKeyChanges() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        let drawn = t.titleArt.renders
        h.spin(frames: 20)
        #expect(t.titleArt.renders == drawn, "nothing changed, nothing redrawn")
        tc_window_set_title(w, "Renamed")
        #expect(h.spin { t.titleArt.renders == drawn + 1 })
    }
}
}
