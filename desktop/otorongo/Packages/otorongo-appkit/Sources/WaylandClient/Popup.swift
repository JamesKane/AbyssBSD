// SPDX-License-Identifier: BSD-2-Clause
//
// Popup: a grabbing xdg_popup, the surface a menu draws in. From ADE's
// `surface/Popup.swift` (381a0bc4), relicensed BSD-2-Clause by the owner;
// the layer-surface parent is dropped (the menu bar is Phase 4).
//
// `grab` routes input to the popup and makes the compositor send
// `popup_done` on a click outside, which is how a menu is dismissed. A grab
// doesn't move the keyboard (ADE §2.12): the display hands keys to the
// topmost open popup itself. Children close before parents (xdg-shell).

import Foundation
import CWaylandProtocols

/// Where a popup hangs: a rectangle in the parent's logical coordinates.
public struct PopupAnchor: Sendable, Equatable {
    public var x, y, width, height: Int32
    public init(x: Int32, y: Int32, width: Int32, height: Int32) {
        self.x = x; self.y = y; self.width = width; self.height = height
    }
}

public protocol PopupDelegate: AnyObject {
    func render(_ popup: Popup, into buffer: PixelBuffer)
    func pointerEntered(_ popup: Popup, x: Double, y: Double)
    func pointerLeft(_ popup: Popup)
    func pointerMoved(_ popup: Popup, x: Double, y: Double)
    func pointerButton(_ popup: Popup, button: UInt32, pressed: Bool, time: UInt32)
    func keyEvent(_ popup: Popup, _ event: KeyEvent)
    /// The popup is gone: a click outside, the compositor, or `close()`.
    func popupDismissed(_ popup: Popup)
}

public extension PopupDelegate {
    func pointerEntered(_ popup: Popup, x: Double, y: Double) {}
    func pointerLeft(_ popup: Popup) {}
    func pointerMoved(_ popup: Popup, x: Double, y: Double) {}
    func pointerButton(_ popup: Popup, button: UInt32, pressed: Bool, time: UInt32) {}
    func keyEvent(_ popup: Popup, _ event: KeyEvent) {}
    func popupDismissed(_ popup: Popup) {}
}

/// What a popup hangs from: a window or another popup (their xdg_surface),
/// or a layer surface, which takes the popup by a request of its own.
@safe // an enum of unsafe-typed xdg/layer surface pointers owned by the parent window; every use of a payload is marked `unsafe`
enum PopupParent {
    case xdg(OpaquePointer)
    case layer(OpaquePointer)
}

@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class Popup: Surface {
    private(set) var xdgSurface: OpaquePointer!
    private(set) var xdgPopup: OpaquePointer!
    public weak var delegate: PopupDelegate?
    /// Where the compositor put it, relative to its parent (`configure`).
    public private(set) var placement: PopupAnchor?
    public var size: (width: Int32, height: Int32) { (logicalWidth, logicalHeight) }

    init?(parent: PopupParent, display: Display, anchor: PopupAnchor, scaling: SurfaceScale,
          width: Int32, height: Int32, submenu: Int32? = nil, delegate: PopupDelegate) {
        self.delegate = delegate
        super.init(display: display, width: width, height: height)
        adoptScale(scaling)
        guard let wmBase = unsafe display.wmBase, let seat = unsafe display.seat,
              let xs = unsafe xdg_wm_base_get_xdg_surface(wmBase, surface),
              let pos = unsafe xdg_wm_base_create_positioner(wmBase) else {
            teardownSurface(); unsafe wl_surface_destroy(surface); return nil
        }
        unsafe xdg_positioner_set_size(pos, width, height)
        unsafe xdg_positioner_set_anchor_rect(pos, anchor.x, anchor.y, max(1, anchor.width), max(1, anchor.height))
        if let offsetY = submenu {
            // A submenu: beside its row, first item level with it, flipped to
            // the left when the screen's edge is in the way.
            unsafe xdg_positioner_set_anchor(pos, XDG_POSITIONER_ANCHOR_TOP_RIGHT.rawValue)
            unsafe xdg_positioner_set_gravity(pos, XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT.rawValue)
            unsafe xdg_positioner_set_offset(pos, 0, -offsetY)
            unsafe xdg_positioner_set_constraint_adjustment(pos, XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_X.rawValue
                                                     | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_Y.rawValue)
        } else {
            // A menu: below the anchor, left-aligned, kept on screen.
            unsafe xdg_positioner_set_anchor(pos, XDG_POSITIONER_ANCHOR_BOTTOM_LEFT.rawValue)
            unsafe xdg_positioner_set_gravity(pos, XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT.rawValue)
            unsafe xdg_positioner_set_constraint_adjustment(pos, XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_X.rawValue
                                                     | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_Y.rawValue
                                                     | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_Y.rawValue)
        }
        let xdgParent: OpaquePointer? = if case .xdg(let p) = parent { unsafe p } else { nil }
        let pop = unsafe xdg_surface_get_popup(xs, xdgParent, pos)
        unsafe xdg_positioner_destroy(pos)
        guard let pop = unsafe pop else {
            unsafe xdg_surface_destroy(xs); teardownSurface(); unsafe wl_surface_destroy(surface); return nil
        }
        unsafe xdgSurface = unsafe xs
        unsafe xdgPopup = unsafe pop
        // Before the first commit and the grab.
        if case .layer(let layer) = parent { unsafe zwlr_layer_surface_v1_get_popup(layer, pop) }
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe wcAttach(xs, display.listeners.shared("xdg_surface.popup") { () -> xdg_surface_listener in
            var l = xdg_surface_listener()
            unsafe l.configure = { data, xs, serial in
                guard let data = unsafe data else { return }
                let p = unsafe Unmanaged<Popup>.fromOpaque(data).takeUnretainedValue()
                if p.buffers.isEmpty { p.allocateBuffers() }
                if let xs = unsafe xs { unsafe xdg_surface_ack_configure(xs, serial) }
                p.needsRedraw = true
                if !p.framePending { p.renderAndCommit() }
            }
            return l
        }, unsafe me)
        unsafe wcAttach(pop, display.listeners.shared("xdg_popup") { () -> xdg_popup_listener in
            var l = xdg_popup_listener()
            unsafe l.configure = { data, _, x, y, w, h in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<Popup>.fromOpaque(data).takeUnretainedValue().placement = PopupAnchor(x: x, y: y, width: w, height: h)
            }
            unsafe l.popup_done = { data, _ in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<Popup>.fromOpaque(data).takeUnretainedValue().dismissed()
            }
            unsafe l.repositioned = { _, _, _ in }
            return l
        }, unsafe me)
        // The grab quotes the press that opened the menu, so the compositor
        // dismisses on a click outside.
        unsafe xdg_popup_grab(pop, seat, display.lastPointerSerial)
        display.register(self)
        display.popupOpened(self)
        unsafe wl_surface_commit(surface)
        display.requestsQueued()
    }

    /// A submenu beside the row `rowY…rowY+rowHeight` of this popup, its
    /// first item `offsetY` below its top.
    public func openSubmenu(rowY: Int32, rowHeight: Int32, offsetY: Int32, width: Int32, height: Int32,
                            delegate: PopupDelegate) -> Popup? {
        guard !tornDown else { return nil }
        return unsafe Popup(parent: .xdg(xdgSurface), display: display,
                     anchor: PopupAnchor(x: 0, y: rowY, width: logicalWidth, height: rowHeight),
                     scaling: scaling, width: width, height: height, submenu: offsetY, delegate: delegate)
    }

    deinit { teardown() }

    override func draw(into buffer: PixelBuffer) { delegate?.render(self, into: buffer) }
    override func pointerEntered(x: Double, y: Double) { delegate?.pointerEntered(self, x: x, y: y) }
    override func pointerLeft() { delegate?.pointerLeft(self) }
    override func pointerMoved(x: Double, y: Double) { delegate?.pointerMoved(self, x: x, y: y) }
    override func pointerButton(_ button: UInt32, pressed: Bool, time: UInt32) {
        delegate?.pointerButton(self, button: button, pressed: pressed, time: time)
    }
    func keyEvent(_ event: KeyEvent) { delegate?.keyEvent(self, event) }

    /// The compositor dismissed it: tear down first, then tell the delegate,
    /// which may drop its last reference.
    private func dismissed() {
        guard !tornDown else { return }
        teardown()
        delegate?.popupDismissed(self)
    }

    /// Close it (a choice was made). Idempotent; the delegate hears
    /// `popupDismissed` only for the compositor's dismissals.
    public func close() { teardown() }

    private func teardown() {
        guard !tornDown else { return }
        tornDown = true
        display.unregister(self)
        teardownSurface()
        if let p = unsafe xdgPopup { unsafe xdg_popup_destroy(p) }
        if let xs = unsafe xdgSurface { unsafe xdg_surface_destroy(xs) }
        unsafe wl_surface_destroy(surface)
        display.flushSoon()
    }
}
