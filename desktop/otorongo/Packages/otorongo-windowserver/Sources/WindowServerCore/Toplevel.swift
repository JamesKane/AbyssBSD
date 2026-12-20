// SPDX-License-Identifier: BSD-2-Clause
//
// One xdg toplevel: a window. From ADE (e329b0c2^/381a0bc4, undertow
// Compositor.swift's `Toplevel`), relicensed BSD-2-Clause by the owner,
// without islands, shoals, jails or the foreign-toplevel handle (P2.8).
//
// Its position is the layout position of its **window geometry** (the
// part of the surface that is the window, without client-drawn shadows).
// A server-framed window's title bar sits above that, and its shadow
// around both.

@_spi(Otorongo) import CoreGraphics
import CWlroots

#if canImport(Glibc)
import Glibc
#endif
@_spi(Otorongo) import Appearance

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class Toplevel {
    /// The xdg-shell window; nil for an X11 window (`xwin`).
    package let xdg: UnsafeMutablePointer<wlr_xdg_toplevel>?
    /// The X11 window (a `wlr_xwayland_surface`, opaque here; XWayland.swift),
    /// when XWayland is on and the window came through it.
    package let xwin: OpaquePointer?
    package let surface: UnsafeMutablePointer<wlr_surface>
    /// The connection it came from: the application, for grouping (Jaguar
    /// layers applications, not windows).
    package let client: OpaquePointer?
    /// A number never reused while the server runs.
    package let id: UInt32

    /// The window geometry's top-left in the layout.
    package internal(set) var x: Int32 = 0, y: Int32 = 0
    package internal(set) var mapped = false
    /// Minimised (hidden): not on screen, not under the pointer, told it is
    /// suspended, and kept alive by a 1 Hz frame clock.
    package internal(set) var minimized = false
    package internal(set) var maximized = false
    package internal(set) var fullscreen = false
    /// Whether the WindowServer draws its frame: the client asked for
    /// server-side decorations, through xdg-decoration or KDE's protocol.
    package internal(set) var decorated = false
    /// The traffic lights' state, as the pointer leaves them.
    package internal(set) var lights: FrameArt.Lights = .normal
    /// The application it belongs to (Shell.swift); 0 before it is known.
    package internal(set) var app: UInt32 = 0
    /// Its application is hidden (⌘-H).
    package internal(set) var hidden = false
    /// Off the screen: minimised, or its application hidden.
    package var concealed: Bool { minimized || hidden }
    /// Its entries in the foreign-toplevel lists, once mapped.
    var foreignHandle: ForeignHandle?
    /// Where it was before a zoom, so zooming again puts it back.
    var restoreBox: Rect?

    /// xdg-decoration's object, held until the first commit can answer it
    /// (a configure before then is an assertion inside wlroots, §2.98).
    var xdgDecoration: UnsafeMutablePointer<wlr_xdg_toplevel_decoration_v1>?
    /// What is drawing it on its way (Effects.swift): into the Dock and out,
    /// a sheet's slide, its Exposé slot. Its nodes stay visible while it runs.
    var effect: WindowEffect?
    /// The shadow is not drawn while the genie runs (strips cost entries).
    var hideShadow = false
    /// Where the Dock says this window's tile is (foreign-toplevel `set_rectangle`).
    var minimizeTarget: Rect?
    /// The same, as the Dock's surface and where in it: the tile moves with the
    /// Dock, and is forgotten with it (a Dock that has gone left no tile).
    var minimizeAnchor: MinimiseAnchor?
    /// When this window, hidden, last had a frame callback.
    var hiddenFrameAt: UInt64 = 0
    var suspendedSaid = false

    // MARK: On the stage

    /// The surface tree.
    var surfaceNode: StageNode?
    /// The server-drawn title bar and grow box (decorated windows).
    var titleNode: StageNode?
    var gripNode: StageNode?
    /// The nine pieces of the shadow, row-major.
    var shadowNodes: [StageNode] = []
    var shadowKind: ShadowArt.Kind?
    /// The title bar's art, redrawn only when its key changes.
    let titleArt = ArtSlot<FrameArt.Key, ArtBitmap>()
    var titleTexture: UnsafeMutablePointer<wlr_texture>?
    var titleRenders = 0
    /// Set while the display this window was on is unplugged: where the window
    /// was (its content origin) and where it was put, so that the display
    /// coming back takes it home unless the person has moved it since.
    var displaced: Displaced?
    struct Displaced: Equatable {
        var display: String
        var homeX: Int32, homeY: Int32
        var movedX: Int32, movedY: Int32
    }
    /// The outputs it was last told it is on.
    var outputsOn: [UnsafeMutablePointer<wlr_output>] = unsafe []
    /// The next `outputsOn`, built in place on every commit (no allocation
    /// once it has grown to the number of displays).
    var outputsScratch: [UnsafeMutablePointer<wlr_output>] = unsafe []

    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []

    init(_ xdg: UnsafeMutablePointer<wlr_xdg_toplevel>, id: UInt32, compositor: Compositor) {
        unsafe self.xdg = unsafe xdg
        unsafe self.xwin = nil
        unsafe self.surface = unsafe xdg.pointee.base.pointee.surface
        unsafe self.client = unsafe wl_resource_get_client(xdg.pointee.resource)
        self.id = id
        self.compositor = compositor

        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        func on(_ signal: UnsafeMutablePointer<wl_signal>, _ fn: @escaping @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Void) {
            unsafe listeners.append(tw_listen(signal, fn, me))
        }
        unsafe on(&surface.pointee.events.map) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.mapped = true
            t.compositor.mapped(t)
        }
        unsafe on(&surface.pointee.events.unmap) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.mapped = false
            t.compositor.unmapped(t)
        }
        unsafe on(&surface.pointee.events.commit) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.committed(t)
        }
        unsafe on(&xdg.pointee.events.destroy) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.destroyed(t)
        }
        unsafe on(&xdg.pointee.events.request_move) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.beginMove(t)
        }
        unsafe on(&xdg.pointee.events.request_resize) { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            unsafe t.compositor.beginResize(t, edges: data.assumingMemoryBound(to: wlr_xdg_toplevel_resize_event.self).pointee.edges)
        }
        // There is no "unmaximize" event: the request is the client's pending
        // state. Always answered with a configure, even a refusal, or the
        // client waits for ever; never before the first commit (§2.98).
        unsafe on(&xdg.pointee.events.request_maximize) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            guard t.initialized, let xdg = unsafe t.xdg else { return }
            unsafe t.compositor.setMaximized(t, xdg.pointee.requested.maximized)
        }
        unsafe on(&xdg.pointee.events.request_minimize) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            guard t.initialized, let xdg = unsafe t.xdg else { return }
            unsafe t.compositor.setMinimized(t, xdg.pointee.requested.minimized)
        }
        unsafe on(&xdg.pointee.events.request_fullscreen) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            guard t.initialized, let xdg = unsafe t.xdg else { return }
            unsafe t.compositor.setFullscreen(t, xdg.pointee.requested.fullscreen)
        }
        unsafe on(&xdg.pointee.events.set_title) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.refreshArt(t)
            t.compositor.updateForeign(t)
            if t.mapped { t.compositor.listingChanged() }
        }
        unsafe on(&xdg.pointee.events.set_app_id) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.updateForeign(t)
            if t.mapped { t.compositor.listingChanged() }
        }
    }


    /// An X11 window, once its surface exists (wlroots' `associate`): the
    /// same window to everything else (XWayland.swift).
    init(x11 window: OpaquePointer, surface: UnsafeMutablePointer<wlr_surface>, id: UInt32, compositor: Compositor) {
        unsafe self.xdg = nil
        unsafe self.xwin = unsafe window
        unsafe self.surface = unsafe surface
        unsafe self.client = unsafe tw_xwayland_client(compositor.xwaylandServer)
        self.id = id
        self.compositor = compositor
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        func on(_ signal: UnsafeMutablePointer<wl_signal>, _ fn: @escaping @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Void) {
            unsafe listeners.append(tw_listen(signal, fn, me))
        }
        unsafe on(&surface.pointee.events.map) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.mapped = true
            t.compositor.mapped(t)
        }
        unsafe on(&surface.pointee.events.unmap) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.mapped = false
            t.compositor.unmapped(t)
        }
        unsafe on(&surface.pointee.events.commit) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.committed(t)
        }
        func onX(_ event: Int32, _ fn: @escaping @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Void) {
            unsafe listeners.append(tw_xsurface_listen(window, event, fn, me))
        }
        unsafe onX(Int32(TW_XS_REQUEST_MOVE.rawValue)) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.beginMove(t)
        }
        unsafe onX(Int32(TW_XS_REQUEST_RESIZE.rawValue)) { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.beginResize(t, edges: unsafe tw_xsurface_resize_edges(data))
        }
        unsafe onX(Int32(TW_XS_REQUEST_MINIMIZE.rawValue)) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            // wlroots' event carries the wanted state; the flag it keeps is the same.
            t.compositor.setMinimized(t, unsafe tw_xsurface_minimized(t.xwin))
        }
        unsafe onX(Int32(TW_XS_REQUEST_MAXIMIZE.rawValue)) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.setMaximized(t, unsafe tw_xsurface_maximized(t.xwin))
        }
        unsafe onX(Int32(TW_XS_REQUEST_FULLSCREEN.rawValue)) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.setFullscreen(t, unsafe tw_xsurface_fullscreen(t.xwin))
        }
        unsafe onX(Int32(TW_XS_SET_TITLE.rawValue)) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.refreshArt(t)
            t.compositor.updateForeign(t)
            if t.mapped { t.compositor.listingChanged() }
        }
        unsafe onX(Int32(TW_XS_SET_CLASS.rawValue)) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.updateForeign(t)
            if t.mapped { t.compositor.listingChanged() }
        }
        // The window ends with its surface (`dissociate`) or with the X
        // window, whichever comes first; `destroyed` is idempotent.
        unsafe onX(Int32(TW_XS_DISSOCIATE.rawValue)) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.destroyed(t)
        }
        unsafe onX(Int32(TW_XS_DESTROY.rawValue)) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            t.compositor.destroyed(t)
        }
    }

    package var isX11: Bool { unsafe xwin != nil }

    // MARK: The two kinds of window, behind one set of verbs

    /// Whether the client may be configured (xdg: after its first commit,
    /// §2.98; X11: always).
    var initialized: Bool {
        if let xdg = unsafe xdg { return unsafe xdg.pointee.base.pointee.initialized }
        return true
    }

    /// Ask for a content size (0 × 0 is the client's own choice, xdg only).
    func setSize(_ w: Int32, _ h: Int32) {
        if let xdg = unsafe xdg { _ = unsafe wlr_xdg_toplevel_set_size(xdg, w, h); return }
        guard w > 0, h > 0, let xw = unsafe xwin else { return }
        unsafe tw_xsurface_configure(xw, x, y, w, h)
        sentX11 = (x, y, w, h)
    }

    /// An X window is told where it is whenever that changes: a menu it
    /// opens is placed from it.
    func syncX11Position() {
        guard let xw = unsafe xwin, mapped else { return }
        let want = (x, y, width, height)
        if let sent = sentX11, sent == want { return }
        sentX11 = want
        unsafe tw_xsurface_configure(xw, x, y, max(1, width), max(1, height))
    }

    func setActivated(_ on: Bool) {
        if let xdg = unsafe xdg { _ = unsafe wlr_xdg_toplevel_set_activated(xdg, on); return }
        if let xw = unsafe xwin { unsafe tw_xsurface_activate(xw, on); if on { unsafe tw_xsurface_raise(xw) } }
    }

    func setMaximizedState(_ on: Bool) {
        if let xdg = unsafe xdg { _ = unsafe wlr_xdg_toplevel_set_maximized(xdg, on); return }
        if let xw = unsafe xwin { unsafe tw_xsurface_set_maximized(xw, on) }
    }

    func setFullscreenState(_ on: Bool) {
        if let xdg = unsafe xdg { _ = unsafe wlr_xdg_toplevel_set_fullscreen(xdg, on); return }
        if let xw = unsafe xwin { unsafe tw_xsurface_set_fullscreen(xw, on) }
    }

    /// xdg's `suspended`; for X the window's `hidden` state.
    func setSuspendedState(_ on: Bool) {
        if let xdg = unsafe xdg { _ = unsafe wlr_xdg_toplevel_set_suspended(xdg, on); return }
        if let xw = unsafe xwin { unsafe tw_xsurface_set_minimized(xw, on) }
    }

    func setResizingState(_ on: Bool) {
        if let xdg = unsafe xdg { _ = unsafe wlr_xdg_toplevel_set_resizing(xdg, on) }
    }

    /// The polite way to ask a window to close.
    func sendClose() {
        if let xdg = unsafe xdg { unsafe wlr_xdg_toplevel_send_close(xdg); return }
        if let xw = unsafe xwin { unsafe tw_xsurface_close(xw) }
    }

    /// The process to kill for Force Quit. An xdg client's pid is the
    /// kernel's word. An X11 window's is the client's own claim
    /// (`_NET_WM_PID`): honoured only when it is no one the WindowServer
    /// must not kill, and else nobody (never Xwayland, which would take
    /// every X application with it).
    var processToKill: Int32? {
        if let xdg = unsafe xdg {
            let pid = unsafe Int32(tw_client_pid_of(xdg.pointee.resource))
            return pid > 0 && pid != getpid() ? pid : nil
        }
        guard let xw = unsafe xwin else { return nil }
        return XWindowPolicy.killable(claimed: unsafe Int32(tw_xsurface_pid(xw)), own: getpid(),
                                      xwayland: compositor.xwaylandPID)
    }

    /// The pid the shell is told for the window's application (0: unknown).
    var reportedPID: Int32 {
        if let xdg = unsafe xdg { return unsafe max(0, Int32(tw_client_pid_of(xdg.pointee.resource))) }
        return processToKill ?? 0
    }

    /// Where its Qt menus would be served if it has any, once the bridge has been
    /// told of the window (XWayland.swift); "" for a window that is not an X window
    /// or whose client names no process.
    var x11MenuAddress = ""

    /// What was last sent to an X client as its geometry.
    var sentX11: (Int32, Int32, Int32, Int32)?

    /// Free the listeners before the object they listen to goes (ADE §2.35).
    func teardown() {
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        unsafe listeners.removeAll()
    }

    deinit { teardown() }

    package var appID: String? {
        if let xw = unsafe xwin {
            return XWindowPolicy.appID(class: unsafe tw_xsurface_class(xw).map { unsafe String(cString: $0) },
                                       instance: unsafe tw_xsurface_instance(xw).map { unsafe String(cString: $0) })
        }
        return unsafe xdg?.pointee.app_id.map { unsafe String(cString: $0) }
    }
    package var title: String? {
        if let xw = unsafe xwin { return unsafe tw_xsurface_title(xw).map { unsafe String(cString: $0) } }
        return unsafe xdg?.pointee.title.map { unsafe String(cString: $0) }
    }
    package var placeKey: String? { WindowPlaces.key(appID: appID, title: title) }

    /// The window geometry within the surface: a client that draws its own
    /// shadow sets it to the part that is the window. Empty: the surface.
    package var geometry: Rect {
        guard let xdg = unsafe xdg else {
            return unsafe Rect(x: 0, y: 0, width: surface.pointee.current.width, height: surface.pointee.current.height)
        }
        let g = unsafe xdg.pointee.base.pointee.current.geometry
        if g.width > 0 && g.height > 0 { return Rect(x: g.x, y: g.y, width: g.width, height: g.height) }
        return unsafe Rect(x: 0, y: 0, width: surface.pointee.current.width, height: surface.pointee.current.height)
    }

    package var width: Int32 { geometry.width }
    package var height: Int32 { geometry.height }

    /// The surface's top-left in the layout.
    package var surfaceX: Int32 { x - geometry.x }
    package var surfaceY: Int32 { y - geometry.y }

    /// The window in the layout: its geometry.
    package var contentRect: Rect { Rect(x: x, y: y, width: width, height: height) }

    /// The window as a person sees it: the content, and the title bar above
    /// it when the WindowServer draws one.
    package var windowRect: Rect {
        guard decorated else { return contentRect }
        let f = FrameMetrics.frame(forSurface: CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width),
                                                      height: CGFloat(height)))
        return Rect(x: Int32(f.minX), y: Int32(f.minY), width: max(Int32(f.width), Int32(FrameMetrics.minimumWidth)),
                    height: Int32(f.height))
    }

    /// Something to show: mapped, with a buffer, and not put away.
    package var visible: Bool { unsafe mapped && !concealed && wlr_surface_has_buffer(surface) }

    /// The compositor, for handlers that only hold the window.
    var compositorRef: Compositor? { compositor }
}
