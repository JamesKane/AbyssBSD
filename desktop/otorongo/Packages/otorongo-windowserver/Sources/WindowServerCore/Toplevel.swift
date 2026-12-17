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
@_spi(Otorongo) import Appearance

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class Toplevel {
    package let xdg: UnsafeMutablePointer<wlr_xdg_toplevel>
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
    /// The outputs it was last told it is on.
    var outputsOn: [UnsafeMutablePointer<wlr_output>] = unsafe []
    /// The next `outputsOn`, built in place on every commit (no allocation
    /// once it has grown to the number of displays).
    var outputsScratch: [UnsafeMutablePointer<wlr_output>] = unsafe []

    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []

    init(_ xdg: UnsafeMutablePointer<wlr_xdg_toplevel>, id: UInt32, compositor: Compositor) {
        unsafe self.xdg = unsafe xdg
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
            guard unsafe t.xdg.pointee.base.pointee.initialized else { return }
            unsafe t.compositor.setMaximized(t, t.xdg.pointee.requested.maximized)
        }
        unsafe on(&xdg.pointee.events.request_minimize) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            guard unsafe t.xdg.pointee.base.pointee.initialized else { return }
            unsafe t.compositor.setMinimized(t, t.xdg.pointee.requested.minimized)
        }
        unsafe on(&xdg.pointee.events.request_fullscreen) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let t = unsafe Unmanaged<Toplevel>.fromOpaque(ctx).takeUnretainedValue()
            guard unsafe t.xdg.pointee.base.pointee.initialized else { return }
            unsafe t.compositor.setFullscreen(t, t.xdg.pointee.requested.fullscreen)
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

    /// Free the listeners before the object they listen to goes (ADE §2.35).
    func teardown() {
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        unsafe listeners.removeAll()
    }

    deinit { teardown() }

    package var appID: String? { unsafe xdg.pointee.app_id.map { unsafe String(cString: $0) } }
    package var title: String? { unsafe xdg.pointee.title.map { unsafe String(cString: $0) } }
    package var placeKey: String? { WindowPlaces.key(appID: appID, title: title) }

    /// The window geometry within the surface: a client that draws its own
    /// shadow sets it to the part that is the window. Empty: the surface.
    package var geometry: Rect {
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
