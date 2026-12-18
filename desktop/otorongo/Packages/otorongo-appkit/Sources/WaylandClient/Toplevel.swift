// SPDX-License-Identifier: BSD-2-Clause
//
// Window: an xdg-shell toplevel. From ADE's `surface/Window.swift`
// (381a0bc4), relicensed BSD-2-Clause by the owner; the surface half
// (buffers, scale, frame pacing) is `Surface` in Window.swift.

import Foundation
import CWaylandProtocols

@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class Window: Surface, KeyboardOwner {
    private(set) var xdgSurface: OpaquePointer!
    private(set) var xdgToplevel: OpaquePointer!
    private var decoration: OpaquePointer?
    private var attachment: OpaquePointer?
    public weak var delegate: WindowDelegate?

    public private(set) var configure: ConfigureState
    /// Whether the client draws its own frame: true unless the compositor
    /// insisted on drawing it (always true without `xdg_decoration`).
    public private(set) var clientSideDecoration = true
    private var geometry: (Int32, Int32)?

    public var isActivated: Bool { configure.states.contains(.activated) }
    public var isMaximized: Bool { configure.states.contains(.maximized) }
    public var isFullscreen: Bool { configure.states.contains(.fullscreen) }
    public var isSuspended: Bool { configure.states.contains(.suspended) }
    public var bounds: (width: Int32, height: Int32)? { configure.bounds }
    /// The logical size in effect.
    public var size: (width: Int32, height: Int32) { (logicalWidth, logicalHeight) }
    /// What the compositor serves (`wm_capabilities`); nil until it says,
    /// which means everything.
    public private(set) var capabilities: Set<UInt32>?
    public var canMinimize: Bool { capabilities?.contains(XDG_TOPLEVEL_WM_CAPABILITIES_MINIMIZE.rawValue) ?? true }
    public var canMaximize: Bool { capabilities?.contains(XDG_TOPLEVEL_WM_CAPABILITIES_MAXIMIZE.rawValue) ?? true }
    /// How many frames the window has drawn (tests and diagnostics).
    public var frameCount: Int { framesDrawn }

    public init?(display: Display, title: String, appID: String, width: Int32, height: Int32,
                 delegate: WindowDelegate) {
        configure = ConfigureState(width: width, height: height)
        self.delegate = delegate
        super.init(display: display, width: width, height: height)
        guard let wmBase = unsafe display.wmBase,
              let xs = unsafe xdg_wm_base_get_xdg_surface(wmBase, surface),
              let tl = unsafe xdg_surface_get_toplevel(xs) else {
            teardownSurface()
            unsafe wl_surface_destroy(surface)
            return nil
        }
        unsafe xdgSurface = unsafe xs
        unsafe xdgToplevel = unsafe tl
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe wcAttach(xs, display.listeners.shared("xdg_surface.window", Self.xdgSurfaceListener), unsafe me)
        unsafe wcAttach(tl, display.listeners.shared("xdg_toplevel", Self.toplevelListener), unsafe me)
        // Client-side frames: AppKit draws the Aqua title bar itself, so it
        // is right under any compositor (ADR-0004); the WindowServer draws
        // only the shadow, from the window geometry.
        if let m = unsafe display.decorationManager, let d = unsafe zxdg_decoration_manager_v1_get_toplevel_decoration(m, tl) {
            unsafe decoration = unsafe d
            unsafe wcAttach(d, display.listeners.shared("zxdg_toplevel_decoration_v1", Self.decorationListener), unsafe me)
            unsafe zxdg_toplevel_decoration_v1_set_mode(d, ZXDG_TOPLEVEL_DECORATION_V1_MODE_CLIENT_SIDE.rawValue)
        }
        unsafe title.withCString { unsafe xdg_toplevel_set_title(tl, $0) }
        unsafe appID.withCString { unsafe xdg_toplevel_set_app_id(tl, $0) }
        display.register(self)
        unsafe wl_surface_commit(surface)          // asks for the first configure
        display.requestsQueued()
    }

    deinit { close() }

    private static func xdgSurfaceListener() -> xdg_surface_listener {
        var l = xdg_surface_listener()
        unsafe l.configure = { data, _, serial in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Window>.fromOpaque(data).takeUnretainedValue().surfaceConfigure(serial)
        }
        return l
    }

    private static func decorationListener() -> zxdg_toplevel_decoration_v1_listener {
        var l = zxdg_toplevel_decoration_v1_listener()
        unsafe l.configure = { data, _, mode in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Window>.fromOpaque(data).takeUnretainedValue().clientSideDecoration =
                mode == ZXDG_TOPLEVEL_DECORATION_V1_MODE_CLIENT_SIDE.rawValue
        }
        return l
    }

    private static func toplevelListener() -> xdg_toplevel_listener {
        var l = xdg_toplevel_listener()
        unsafe l.configure = { data, _, width, height, states in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Window>.fromOpaque(data).takeUnretainedValue()
                .configure.toplevel(width: width, height: height, states: ToplevelStates(xdgStates: Window.values(states)))
        }
        unsafe l.close = { data, _ in
            guard let data = unsafe data else { return }
            let w = unsafe Unmanaged<Window>.fromOpaque(data).takeUnretainedValue()
            w.delegate?.windowShouldClose(w)
        }
        // xdg_toplevel v4 and v5: bound at v6, so filled (§2.3).
        unsafe l.configure_bounds = { data, _, width, height in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Window>.fromOpaque(data).takeUnretainedValue().configure.bounds(width: width, height: height)
        }
        unsafe l.wm_capabilities = { data, _, caps in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Window>.fromOpaque(data).takeUnretainedValue().capabilities = unsafe Set(Window.values(caps))
        }
        return l
    }

    /// A `wl_array` of uint32 values.
    static func values(_ array: UnsafeMutablePointer<wl_array>?) -> [UInt32] {
        guard let a = unsafe array, let base = unsafe a.pointee.data else { return [] }
        let n = unsafe a.pointee.size / MemoryLayout<UInt32>.size
        return unsafe Array(UnsafeBufferPointer(start: base.assumingMemoryBound(to: UInt32.self), count: n))
    }

    private func surfaceConfigure(_ serial: UInt32) {
        let change = configure.apply()
        if change.size || buffers.isEmpty {
            logicalWidth = configure.width
            logicalHeight = configure.height
            allocateBuffers()
        }
        unsafe xdg_surface_ack_configure(xdgSurface, serial)
        if change.size || change.states || change.suspension || change.first {
            delegate?.windowDidConfigure(self, change: change)
        }
        needsRedraw = true
        if !framePending { renderAndCommit() }
    }

    override var holdsDrawing: Bool { isSuspended }

    override func draw(into buffer: PixelBuffer) { delegate?.render(self, into: buffer) }

    /// The window geometry is the whole surface: the frame is drawn inside
    /// it, the shadow outside it by the WindowServer.
    override func beforeCommit() {
        if geometry.map({ $0 != (logicalWidth, logicalHeight) }) ?? true {
            unsafe xdg_surface_set_window_geometry(xdgSurface, 0, 0, logicalWidth, logicalHeight)
            geometry = (logicalWidth, logicalHeight)
        }
    }

    override func frameShown() { delegate?.windowDidRenderFrame(self) }
    override func scaleDidChange() { delegate?.windowScaleChanged(self) }

    override func pointerEntered(x: Double, y: Double) { delegate?.pointerEntered(self, x: x, y: y) }
    override func pointerLeft() { delegate?.pointerLeft(self) }
    override func pointerMoved(x: Double, y: Double) { delegate?.pointerMoved(self, x: x, y: y) }
    override func pointerButton(_ button: UInt32, pressed: Bool, time: UInt32) {
        delegate?.pointerButton(self, button: button, pressed: pressed, time: time)
    }
    override func pointerAxis(_ axis: UInt32, value: Double) { delegate?.pointerAxis(self, axis: axis, value: value) }
    func keyEvent(_ event: KeyEvent) { delegate?.keyEvent(self, event) }
    func keyboardFocusChanged(_ focused: Bool) { delegate?.keyboardFocusChanged(self, focused: focused) }
    func keyboardModifiersChanged(_ modifiers: KeyModifiers) { delegate?.keyboardModifiersChanged(self, modifiers) }

    /// Destroy the window with the destructor requests, never
    /// `wl_proxy_destroy`, or the compositor keeps the surface mapped (ADE
    /// P9.3). Idempotent; also run by deinit.
    public func close() {
        guard !tornDown else { return }
        tornDown = true
        display.unregister(self)
        teardownSurface()
        detach()
        if let d = unsafe decoration { unsafe zxdg_toplevel_decoration_v1_destroy(d); unsafe decoration = nil }
        if let tl = unsafe xdgToplevel { unsafe xdg_toplevel_destroy(tl) }
        if let xs = unsafe xdgSurface { unsafe xdg_surface_destroy(xs) }
        unsafe wl_surface_destroy(surface)
        display.flush()
    }

    // MARK: - What a window may ask

    /// Tell the WindowServer where this window's menus live: a service name
    /// (`menus.<bundle id>.<pid>`), or "" to withdraw it (`otorongo-menu-v1`).
    /// False when the compositor doesn't offer the protocol; the menus still
    /// work through key equivalents (FRAMEWORKS §2.7).
    @discardableResult
    public func setMenuAddress(_ address: String) -> Bool {
        guard !tornDown, let m = unsafe display.menuManager else { return false }
        unsafe address.withCString { unsafe otorongo_menu_manager_v1_set_address(m, surface, $0) }
        display.requestsQueued()
        return true
    }

    /// Hang this window from `parent` for as long as it is attached (`otorongo-window-v1`): `edge`
    /// 1 a sheet under the parent's top, 2 and 3 a drawer at its left and right, `offset` points
    /// below the top of the parent's window geometry. False when the compositor doesn't offer it.
    @discardableResult
    public func attach(to parent: Window, edge: UInt32, offset: Int32) -> Bool {
        guard !tornDown, !parent.tornDown, let m = unsafe display.windowManager else { return false }
        detach()
        unsafe attachment = unsafe otorongo_window_v1_attach(m, surface, parent.surface, edge, offset)
        display.requestsQueued()
        return unsafe attachment != nil
    }

    /// Let go: the window is a window of its own again, where it is.
    public func detach() {
        if let a = unsafe attachment { unsafe otorongo_attachment_v1_destroy(a); unsafe attachment = nil }
    }

    public func setAttachmentOffset(_ offset: Int32) {
        if let a = unsafe attachment { unsafe otorongo_attachment_v1_set_offset(a, offset); display.requestsQueued() }
    }

    public func setTitle(_ title: String) {
        guard !tornDown else { return }
        unsafe title.withCString { unsafe xdg_toplevel_set_title(xdgToplevel, $0) }
        display.requestsQueued()
    }

    /// Change the logical size from the client's side (a resize the app
    /// asks for); the compositor may answer with a configure.
    public func setSize(width: Int32, height: Int32) {
        guard !tornDown else { return }
        configure.request(width: width, height: height)
        logicalWidth = max(1, width); logicalHeight = max(1, height)
        allocateBuffers()
        setNeedsDisplay()
    }

    public func setMinSize(width: Int32, height: Int32) {
        guard !tornDown else { return }
        unsafe xdg_toplevel_set_min_size(xdgToplevel, width, height)
        display.requestsQueued()
    }

    public func setMaxSize(width: Int32, height: Int32) {
        guard !tornDown else { return }
        unsafe xdg_toplevel_set_max_size(xdgToplevel, width, height)
        display.requestsQueued()
    }

    /// Hand a title-bar drag to the compositor: a client can't place its own
    /// window. The serial is the press's.
    public func beginMove() {
        guard !tornDown, let seat = unsafe display.seat else { return }
        unsafe xdg_toplevel_move(xdgToplevel, seat, display.lastPointerSerial)
        display.flush()
    }

    public func beginResize(_ edge: ResizeEdge) {
        guard !tornDown, let seat = unsafe display.seat else { return }
        unsafe xdg_toplevel_resize(xdgToplevel, seat, display.lastPointerSerial, edge.rawValue)
        display.flush()
    }

    /// Zoom. The compositor decides what maximized means.
    public func setMaximized(_ on: Bool) {
        guard !tornDown, canMaximize else { return }
        if on { unsafe xdg_toplevel_set_maximized(xdgToplevel) } else { unsafe xdg_toplevel_unset_maximized(xdgToplevel) }
        display.flush()
    }

    /// Minimize; only the compositor restores. False when it doesn't minimize.
    @discardableResult
    public func minimize() -> Bool {
        guard !tornDown, canMinimize else { return false }
        unsafe xdg_toplevel_set_minimized(xdgToplevel)
        display.flush()
        return true
    }

    /// Ask the compositor to raise and focus this window (xdg-activation).
    @discardableResult
    public func activate() -> Bool {
        guard !tornDown else { return false }
        return unsafe display.activate(surface: surface)
    }

    /// Open a grabbing popup (a menu) anchored to a rect in this window's
    /// logical coordinates. The caller owns it.
    public func openPopup(anchor: PopupAnchor, width: Int32, height: Int32, delegate: PopupDelegate) -> Popup? {
        guard !tornDown else { return nil }
        return unsafe Popup(parent: .xdg(xdgSurface), display: display, anchor: anchor, scaling: scaling,
                     width: width, height: height, delegate: delegate)
    }
}
