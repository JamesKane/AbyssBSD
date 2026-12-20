// SPDX-License-Identifier: BSD-2-Clause
//
// XWayland, opt-in (PHASE6 P6.0d; FOREIGN-APPS §4). New for Otorongo.
//
// Off unless asked: `WindowServer run --xwayland 1`, `OTO_XWAYLAND=1`, or the
// `xwayland` key of the `org.otorongo.WindowServer` defaults (what System
// Preferences would write), in that order. Off, nothing here runs: no
// Xwayland process, no X socket, no `DISPLAY` anyone is told.
//
// On, wlroots' XWayland is made *lazy*: its socket exists at once and the
// X server starts with the first X client. An X window then goes through the
// paths a Wayland window does. A managed window (an ordinary, dialog or
// utility window) is a `Toplevel` with a server-drawn Aqua frame, the
// cascade, focus, minimise and a Dock tile (the foreign-toplevel handle);
// every X window belongs to one application, as Apple's X11.app was one.
// An override-redirect window (a menu, a tooltip, a combo box) and the
// window types that are never framed are `XOverride`s: shown where the client
// put them, over the windows, never focused, never listed.
//
// What an X client says (title, class, pid, size) is its own word: the pid
// is never used to kill anyone it names that the WindowServer must not
// (Xwayland itself, the WindowServer, pid 1).
//
// wlroots ties an X surface to a Wayland one only on `associate`; nothing
// is listened to on the surface before then, and everything is let go on
// `dissociate`.

import CWlroots
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

/// The decisions that need no X server: tested on their own.
package enum XWindowPolicy {
    /// Whether XWayland is wanted: the command line first, then the
    /// environment, then the defaults. Anything but a clear yes is off.
    package static func enabled(option: Int?, environment: [String: String], defaults: Bool?) -> Bool {
        if let option { return option != 0 }
        if let v = environment["OTO_XWAYLAND"] {
            switch v.lowercased() {
            case "1", "true", "yes", "on": return true
            default: return false
            }
        }
        return defaults ?? false
    }

    /// What a session's children are given: `DISPLAY` when XWayland runs,
    /// and when it does not, none at all, even one inherited from the
    /// environment the session was started in.
    package static func childEnvironment(_ base: [String: String], display: String?) -> [String: String] {
        var env = base
        if let display, !display.isEmpty { env["DISPLAY"] = display } else { env["DISPLAY"] = nil }
        return env
    }

    package enum Role: Equatable {
        /// A window with a title and a place in the stack.
        case managed(decorated: Bool)
        /// Put where it asked, over the windows, never focused or listed.
        case unmanaged
    }

    // tw_xwindow_type, as Swift sees the C enum's values.
    package static let typeNormal: Int32 = 0, typeDialog: Int32 = 1, typeUtility: Int32 = 2, typeSplash: Int32 = 3,
                       typeMenu: Int32 = 4, typeTooltip: Int32 = 5, typeNotification: Int32 = 6, typeDND: Int32 = 7,
                       typeDock: Int32 = 8, typeDesktop: Int32 = 9

    package static func role(overrideRedirect: Bool, type: Int32) -> Role {
        if overrideRedirect { return .unmanaged }
        switch type {
        case typeNormal, typeDialog, typeUtility: return .managed(decorated: true)
        case typeSplash: return .managed(decorated: false)
        default: return .unmanaged
        }
    }

    /// The app id a window is known by (the Dock's, the .desktop file's
    /// `StartupWMClass`): its WM_CLASS class, else its instance. Control
    /// characters are dropped, and the length is bounded.
    package static func appID(class cls: String?, instance: String?) -> String? {
        for candidate in [cls, instance] {
            guard let candidate else { continue }
            let clean = String(String.UnicodeScalarView(candidate.unicodeScalars.filter { $0.value >= 0x20 && $0.value != 0x7F }))
            let cut = Compositor.cut(clean, to: 255)
            if !cut.isEmpty { return cut }
        }
        return nil
    }

    /// The process Force Quit may kill for a window that claims `claimed`.
    package static func killable(claimed: Int32, own: Int32, xwayland: Int32) -> Int32? {
        claimed > 1 && claimed != own && claimed != xwayland ? claimed : nil
    }

    /// A configure request, granted: only the parts the client asked for
    /// (xcb's mask: x 1, y 2, width 4, height 8) change, and the size is
    /// kept positive. For a managed window the position stays the
    /// WindowServer's.
    package static func grant(mask: UInt32, requested r: (x: Int32, y: Int32, width: Int32, height: Int32),
                              current c: (x: Int32, y: Int32, width: Int32, height: Int32), managed: Bool)
        -> (x: Int32, y: Int32, width: Int32, height: Int32) {
        let x = !managed && mask & 1 != 0 ? r.x : c.x
        let y = !managed && mask & 2 != 0 ? r.y : c.y
        let w = mask & 4 != 0 ? max(1, r.width) : c.width
        let h = mask & 8 != 0 ? max(1, r.height) : c.height
        return (x, y, w, h)
    }
}

/// An X window with no frame and no focus: a menu, a tooltip, a panel.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class XOverride {
    let window: OpaquePointer
    package let surface: UnsafeMutablePointer<wlr_surface>
    package private(set) var mapped = false
    var node: StageNode?
    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []

    package var x: Int32 { Int32(unsafe tw_xsurface_x(window)) }
    package var y: Int32 { Int32(unsafe tw_xsurface_y(window)) }

    init(_ window: OpaquePointer, surface: UnsafeMutablePointer<wlr_surface>, compositor: Compositor) {
        unsafe self.window = unsafe window
        unsafe self.surface = unsafe surface
        self.compositor = compositor
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe listeners.append(tw_listen(&surface.pointee.events.map, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let o = unsafe Unmanaged<XOverride>.fromOpaque(ctx).takeUnretainedValue()
            o.mapped = true
            o.compositor.overrideMapped(o)
        }, unsafe me))
        unsafe listeners.append(tw_listen(&surface.pointee.events.unmap, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let o = unsafe Unmanaged<XOverride>.fromOpaque(ctx).takeUnretainedValue()
            o.mapped = false
            o.compositor.overrideUnmapped(o)
        }, unsafe me))
        unsafe listeners.append(tw_xsurface_listen(window, Int32(TW_XS_SET_GEOMETRY.rawValue), { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let o = unsafe Unmanaged<XOverride>.fromOpaque(ctx).takeUnretainedValue()
            o.compositor.overrideMoved(o)
        }, unsafe me))
        for event in [TW_XS_DISSOCIATE, TW_XS_DESTROY] {
            unsafe listeners.append(tw_xsurface_listen(window, Int32(event.rawValue), { ctx, _ in
                guard let ctx = unsafe ctx else { return }
                let o = unsafe Unmanaged<XOverride>.fromOpaque(ctx).takeUnretainedValue()
                o.compositor.overrideGone(o)
            }, unsafe me))
        }
    }

    func teardown() {
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        unsafe listeners.removeAll()
    }

    deinit { teardown() }
}

/// One X window as wlroots knows it, from its creation to its end, and what
/// it has become while it has a surface.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
final class XWindow {
    let window: OpaquePointer
    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    private(set) var toplevel: Toplevel?
    private(set) var override: XOverride?

    init(_ window: OpaquePointer, compositor: Compositor) {
        unsafe self.window = unsafe window
        self.compositor = compositor
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        func on(_ event: tw_xsurface_event, _ fn: @escaping @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Void) {
            unsafe listeners.append(tw_xsurface_listen(window, Int32(event.rawValue), fn, me))
        }
        unsafe on(TW_XS_ASSOCIATE) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<XWindow>.fromOpaque(ctx).takeUnretainedValue().associated()
        }
        unsafe on(TW_XS_DISSOCIATE) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<XWindow>.fromOpaque(ctx).takeUnretainedValue().dissociated()
        }
        unsafe on(TW_XS_REQUEST_CONFIGURE) { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<XWindow>.fromOpaque(ctx).takeUnretainedValue().configureRequested(data)
        }
        unsafe on(TW_XS_DESTROY) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let w = unsafe Unmanaged<XWindow>.fromOpaque(ctx).takeUnretainedValue()
            w.compositor.xwindowGone(w)
        }
        // The surface may already exist (wlroots pairs them in either order).
        if unsafe tw_xsurface_surface(window) != nil { associated() }
    }

    private func associated() {
        guard toplevel == nil, override == nil, let surface = unsafe tw_xsurface_surface(window) else { return }
        let role = XWindowPolicy.role(overrideRedirect: unsafe tw_xsurface_override_redirect(window),
                                      type: unsafe tw_xsurface_window_type(window))
        switch role {
        case .managed(let decorated): toplevel = unsafe compositor.newX11Toplevel(window, surface: surface, decorated: decorated)
        case .unmanaged: override = unsafe compositor.newOverride(window, surface: surface)
        }
    }

    private func dissociated() {
        toplevel = nil
        override = nil
    }

    private func configureRequested(_ data: UnsafeMutableRawPointer) {
        var x: Int32 = 0, y: Int32 = 0, w: Int32 = 0, h: Int32 = 0, mask: UInt32 = 0
        unsafe tw_xsurface_configure_event(data, &x, &y, &w, &h, &mask)
        // Always answered: an X client waits on its own request.
        let managed = toplevel != nil
        let cur = managed
            ? (x: toplevel!.x, y: toplevel!.y, width: toplevel!.width, height: toplevel!.height)
            : unsafe (x: Int32(tw_xsurface_x(window)), y: Int32(tw_xsurface_y(window)),
                      width: Int32(tw_xsurface_width(window)), height: Int32(tw_xsurface_height(window)))
        let g = XWindowPolicy.grant(mask: mask, requested: (x, y, w, h), current: cur, managed: managed)
        unsafe tw_xsurface_configure(window, g.x, g.y, g.width, g.height)
        toplevel?.noteSent(g)
    }

    func teardown() {
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        unsafe listeners.removeAll()
    }

    deinit { teardown() }
}

extension Toplevel {
    func noteSent(_ g: (x: Int32, y: Int32, width: Int32, height: Int32)) { sentX11 = (g.x, g.y, g.width, g.height) }
}

extension Compositor {
    /// Start XWayland. Called when the seat exists; a build or a machine
    /// without it says so once and goes on without.
    func startXWayland(seat: UnsafeMutablePointer<wlr_seat>) {
        guard xwayland == nil else { return }
        guard tw_xwayland_available() else {
            ServerLog.say("XWayland asked for, but this wlroots was built without it")
            return
        }
        guard tw_xwayland_executable_found() else {
            ServerLog.say("XWayland asked for, but no Xwayland executable is on PATH")
            return
        }
        guard let comp = unsafe wlrCompositor,
              let x = unsafe tw_xwayland_create(session.display, comp, seat, true) else {
            ServerLog.say("XWayland asked for, but could not be made")
            return
        }
        // Fork safety: wlroots forks Xwayland when the first X client connects, which can be
        // after BridgeSender's worker thread exists (a GTK window or an X window announced
        // earlier). The worker is asleep in read(2) or allocating briefly, and wlroots' child does
        // only descriptor work, setenv and exec; a worker that held the allocator at that moment
        // could stall the child. Not argued away: if it is ever seen, make the server not lazy.
        let host = unsafe XWaylandHost(handle: x, compositor: self)
        xwayland = host
        ServerLog.say("XWayland: DISPLAY=\(host.displayName ?? "?") (starts with the first X client)")
        if let file = xwaylandDisplayFile, let name = host.displayName { Self.write(display: name, to: file) }
    }

    /// Where the display name is published, for whoever launches X clients.
    private static func write(display: String, to path: String) {
        let fd = unsafe open(path, O_WRONLY | O_CREAT | O_TRUNC | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else { ServerLog.say("XWayland: cannot write \(path)"); return }
        let bytes = Array((display + "\n").utf8)
        _ = unsafe bytes.withUnsafeBufferPointer { unsafe Glibc.write(fd, $0.baseAddress, $0.count) }
        close(fd)
    }

    func stopXWayland() {
        if let file = xwaylandDisplayFile { _ = unsafe unlink(file) }
        for o in overrides { o.teardown() }
        overrides = []
        xwayland?.stop()
        xwayland = nil
    }

    package var xwaylandPID: Int32 { xwayland.map { unsafe Int32(tw_xwayland_pid($0.handle)) } ?? 0 }
    package var xwaylandServer: OpaquePointer? { unsafe xwayland?.handle }
    /// The name clients are told in `DISPLAY` (":1"), or nil while XWayland is off.
    package var xwaylandDisplayName: String? { xwayland?.displayName }

    func newX11Toplevel(_ window: OpaquePointer, surface: UnsafeMutablePointer<wlr_surface>, decorated: Bool) -> Toplevel {
        lastToplevelID &+= 1
        let t = unsafe Toplevel(x11: window, surface: surface, id: lastToplevelID, compositor: self)
        t.decorated = decorated
        t.app = unsafe applicationNumber(for: t.client)
        t.hidden = hiddenApps.contains(t.app)
        toplevels.append(t)
        gtkToplevelChanged(t)
        return t
    }

    /// Tell the bridge which X11 window this is, so that a Qt application
    /// that registered its dbusmenu by X11 window id (no KDE integration, no
    /// surface named) gets its menus into the menu bar. The window's menu
    /// address is the name the bridge will serve them under if the
    /// application registered and is the process it claims; if not, nobody
    /// serves it and the bar keeps the application's name alone, as for any
    /// application with no menus. A window whose client names no process
    /// (`_NET_WM_PID` absent, or nobody's) has none.
    func x11Announce(_ t: Toplevel) {
        guard let xw = unsafe t.xwin, t.x11MenuAddress.isEmpty else { return }
        let w = unsafe ForeignMenuWire.X11Window(window: UInt64(t.id), x11: tw_xsurface_window_id(xw),
                                                 pid: Int32(tw_xsurface_pid(xw)), appID: Self.sentAppID(t.appID ?? ""))
        guard let message = ForeignMenuWire.message(x11: w), Bootstrap.isValid(w.address) else {
            ServerLog.say("XWayland: X window \(w.x11) (\(t.appID ?? "no class")) names no process (pid \(w.pid)): its menus are not looked for")
            return
        }
        t.x11MenuAddress = w.address
        toBridge(message)
    }

    func x11Withdraw(_ t: Toplevel) {
        guard !t.x11MenuAddress.isEmpty else { return }
        t.x11MenuAddress = ""
        toBridge(ForeignMenuWire.message(clear: UInt64(t.id)))
        focusChanged()
    }

    func x11MenuAddress(of surface: UnsafeMutablePointer<wlr_surface>) -> String {
        toplevels.first { unsafe $0.surface == surface }?.x11MenuAddress ?? ""
    }

    func newOverride(_ window: OpaquePointer, surface: UnsafeMutablePointer<wlr_surface>) -> XOverride {
        let o = unsafe XOverride(window, surface: surface, compositor: self)
        overrides.append(o)
        return o
    }

    func overrideMapped(_ o: XOverride) {
        guard o.node == nil else { return }
        o.node = unsafe stage.add(.surface(o.surface), band: .popups, x: o.x, y: o.y)
        // Told where it is, as any window is.
        if let main = unsafe session.output(named: layout.main?.name ?? "") { unsafe Self.tell(o.surface, enter: true, main) }
    }

    func overrideUnmapped(_ o: XOverride) {
        if let n = o.node { stage.remove(n) }
        o.node = nil
    }

    func overrideMoved(_ o: XOverride) {
        if let n = o.node { stage.move(n, x: o.x, y: o.y) }
    }

    func overrideGone(_ o: XOverride) {
        guard overrides.contains(where: { $0 === o }) else { return }
        o.teardown()
        overrideUnmapped(o)
        overrides.removeAll { $0 === o }
    }

    func xwindowGone(_ w: XWindow) {
        xwayland?.forget(w)
    }

    /// X menus first: they lie over the windows.
    package var visibleOverridesFrontToBack: [XOverride] { overrides.reversed().filter { $0.mapped && $0.node != nil } }
}

/// The wlroots XWayland server and the X windows it has made.
@safe // owns the server it was given and the listeners on it; the pointer is released in stop()
final class XWaylandHost {
    let handle: OpaquePointer
    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    private var windows: [OpaquePointer: XWindow] = unsafe [:]
    private var stopped = false

    var displayName: String? { unsafe tw_xwayland_display_name(handle).map { unsafe String(cString: $0) } }

    init(handle: OpaquePointer, compositor: Compositor) {
        unsafe self.handle = unsafe handle
        self.compositor = compositor
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe listeners.append(tw_xwayland_listen(handle, Int32(TW_XW_NEW_SURFACE.rawValue), { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let host = unsafe Unmanaged<XWaylandHost>.fromOpaque(ctx).takeUnretainedValue()
            let window = OpaquePointer(data)
            unsafe host.windows[window] = unsafe XWindow(window, compositor: host.compositor)
        }, unsafe me))
        unsafe listeners.append(tw_xwayland_listen(handle, Int32(TW_XW_READY.rawValue), { _, _ in
            ServerLog.say("XWayland: ready")
        }, unsafe me))
    }

    func forget(_ w: XWindow) {
        w.teardown()
        unsafe windows[w.window] = nil
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        unsafe listeners.removeAll()
        for unsafe w in unsafe windows.values { w.teardown() }
        unsafe windows = [:]
        unsafe tw_xwayland_destroy(handle)
    }

    deinit { stop() }
}
