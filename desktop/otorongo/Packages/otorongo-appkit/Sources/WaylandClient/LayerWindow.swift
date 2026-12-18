// SPDX-License-Identifier: BSD-2-Clause
//
// LayerWindow: a surface fixed to the screen's edges (`wlr-layer-shell`),
// what the menu bar and the Dock are made of. It is offered only on the
// WindowServer's privileged connection (ADR-0004: a standard protocol).
//
// Written for Otorongo on `Surface`, from the protocol. An earlier header and
// commit e3667b9 said it was adapted from ADE's `surface/LayerSurface.swift`
// (381a0bc4); that file hadn't been opened then. Compared afterwards: its
// teardown rule (cancel the pending frame callback first) is `Surface`'s
// already. It also had margins, and a menu address published on a layer
// surface, which the desktop's menus will need; neither is here.

import Foundation
import CWaylandProtocols

/// Which band a layer surface is in, bottom to top.
public enum LayerLevel: UInt32, Sendable {
    case background = 0, bottom = 1, top = 2, overlay = 3
}

/// The screen edges a layer surface holds to. Holding to two opposite edges
/// stretches it between them.
public struct LayerEdges: OptionSet, Sendable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let top = LayerEdges(rawValue: 1)
    public static let bottom = LayerEdges(rawValue: 2)
    public static let left = LayerEdges(rawValue: 4)
    public static let right = LayerEdges(rawValue: 8)
}

/// When a layer surface has the keyboard.
public enum LayerKeyboard: UInt32, Sendable {
    case never = 0, exclusive = 1
    /// When it is clicked (`wlr-layer-shell` version 4).
    case onDemand = 2
}

/// Where a layer surface goes and what it asks for.
public struct LayerPlacement: Sendable, Equatable {
    public var level: LayerLevel
    public var edges: LayerEdges
    /// Points of the display kept clear of windows along its edge.
    public var exclusiveZone: Int32
    public var keyboard: LayerKeyboard
    /// What the surface is, for the compositor ("menubar", "dock").
    public var name: String

    public init(level: LayerLevel, edges: LayerEdges, exclusiveZone: Int32 = 0,
                keyboard: LayerKeyboard = .never, name: String) {
        self.level = level; self.edges = edges; self.exclusiveZone = exclusiveZone
        self.keyboard = keyboard; self.name = name
    }
}

public protocol LayerWindowDelegate: AnyObject {
    func render(_ layer: LayerWindow, into buffer: PixelBuffer)
    func layerDidConfigure(_ layer: LayerWindow)
    func pointerEntered(_ layer: LayerWindow, x: Double, y: Double)
    func pointerLeft(_ layer: LayerWindow)
    func pointerMoved(_ layer: LayerWindow, x: Double, y: Double)
    func pointerButton(_ layer: LayerWindow, button: UInt32, pressed: Bool, time: UInt32)
    func keyEvent(_ layer: LayerWindow, _ event: KeyEvent)
    func keyboardFocusChanged(_ layer: LayerWindow, focused: Bool)
    func keyboardModifiersChanged(_ layer: LayerWindow, _ modifiers: KeyModifiers)
    func layerScaleChanged(_ layer: LayerWindow)
    /// The compositor took the surface away (its display went).
    func layerClosed(_ layer: LayerWindow)
}

extension LayerWindowDelegate {
    public func keyboardModifiersChanged(_ layer: LayerWindow, _ modifiers: KeyModifiers) {}
}

@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class LayerWindow: Surface, KeyboardOwner {
    private var layerSurface: OpaquePointer!
    public weak var delegate: LayerWindowDelegate?
    public var size: (width: Int32, height: Int32) { (logicalWidth, logicalHeight) }
    /// How many frames it has drawn (tests and diagnostics).
    public var frameCount: Int { framesDrawn }
    private var edges: LayerEdges

    /// A width or height of 0 is the compositor's to choose, along an axis
    /// held to both edges. Nil without layer shell.
    public init?(display: Display, placement: LayerPlacement, width: Int32, height: Int32,
                 delegate: LayerWindowDelegate) {
        self.delegate = delegate
        edges = placement.edges
        super.init(display: display, width: width, height: height)
        let stretchesX = placement.edges.contains([.left, .right])
        let stretchesY = placement.edges.contains([.top, .bottom])
        guard let shell = unsafe display.layerShell,
              let ls = unsafe placement.name.withCString({
                  unsafe zwlr_layer_shell_v1_get_layer_surface(shell, surface, nil, placement.level.rawValue, $0)
              }) else {
            teardownSurface()
            unsafe wl_surface_destroy(surface)
            return nil
        }
        unsafe layerSurface = unsafe ls
        unsafe zwlr_layer_surface_v1_set_size(ls, UInt32(stretchesX ? 0 : max(1, width)),
                                       UInt32(stretchesY ? 0 : max(1, height)))
        unsafe zwlr_layer_surface_v1_set_anchor(ls, placement.edges.rawValue)
        unsafe zwlr_layer_surface_v1_set_exclusive_zone(ls, placement.exclusiveZone)
        unsafe zwlr_layer_surface_v1_set_keyboard_interactivity(ls, placement.keyboard.rawValue)
        unsafe wcAttach(ls, display.listeners.shared("zwlr_layer_surface_v1", Self.listener),
                 unsafe Unmanaged.passUnretained(self).toOpaque())
        display.register(self)
        unsafe wl_surface_commit(surface)          // asks for the first configure
        display.requestsQueued()
    }

    deinit { close() }

    private static func listener() -> zwlr_layer_surface_v1_listener {
        var l = zwlr_layer_surface_v1_listener()
        unsafe l.configure = { data, ls, serial, width, height in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<LayerWindow>.fromOpaque(data).takeUnretainedValue()
                .configured(serial: serial, width: Int32(bitPattern: width), height: Int32(bitPattern: height))
        }
        unsafe l.closed = { data, _ in
            guard let data = unsafe data else { return }
            let me = unsafe Unmanaged<LayerWindow>.fromOpaque(data).takeUnretainedValue()
            me.close()
            me.delegate?.layerClosed(me)
        }
        return l
    }

    private func configured(serial: UInt32, width: Int32, height: Int32) {
        let w = width > 0 ? width : logicalWidth, h = height > 0 ? height : logicalHeight
        if w != logicalWidth || h != logicalHeight || buffers.isEmpty {
            logicalWidth = w
            logicalHeight = h
            allocateBuffers()
        }
        unsafe zwlr_layer_surface_v1_ack_configure(layerSurface, serial)
        delegate?.layerDidConfigure(self)
        needsRedraw = true
        if !framePending { renderAndCommit() }
    }

    /// Ask for another size (the Dock as tiles come and go). Along an axis
    /// held to both edges the compositor still chooses. The new size comes
    /// with the next configure.
    public func setSize(width: Int32, height: Int32) {
        guard !tornDown else { return }
        unsafe zwlr_layer_surface_v1_set_size(layerSurface, edges.contains([.left, .right]) ? 0 : UInt32(max(1, width)),
                                       edges.contains([.top, .bottom]) ? 0 : UInt32(max(1, height)))
        unsafe wl_surface_commit(surface)
        display.requestsQueued()
    }

    /// Move to other edges, with another exclusive zone (the Dock, put at a side of the display). The size,
    /// which the new edges may hold otherwise, is asked for again with `setSize`.
    public func setPlacement(edges newEdges: LayerEdges, exclusiveZone: Int32) {
        guard !tornDown else { return }
        edges = newEdges
        unsafe zwlr_layer_surface_v1_set_anchor(layerSurface, newEdges.rawValue)
        unsafe zwlr_layer_surface_v1_set_exclusive_zone(layerSurface, exclusiveZone)
        unsafe wl_surface_commit(surface)
        display.requestsQueued()
    }

    private var inputRegion: [Int32]?

    /// Take the pointer only in this rectangle of the surface (points from
    /// its top left); the rest lets it through to what is below.
    public func setInputRegion(x: Int32, y: Int32, width: Int32, height: Int32) {
        let wanted = [x, y, width, height]
        guard !tornDown, wanted != inputRegion, let compositor = unsafe display.compositor,
              let region = unsafe wl_compositor_create_region(compositor) else { return }
        inputRegion = wanted
        unsafe wl_region_add(region, x, y, width, height)
        unsafe wl_surface_set_input_region(surface, region)
        unsafe wl_region_destroy(region)
        unsafe wl_surface_commit(surface)
        display.requestsQueued()
    }

    /// A menu hanging from this surface.
    public func openPopup(anchor: PopupAnchor, width: Int32, height: Int32, delegate: PopupDelegate) -> Popup? {
        guard !tornDown else { return nil }
        return unsafe Popup(parent: .layer(layerSurface), display: display, anchor: anchor, scaling: scaling,
                     width: width, height: height, delegate: delegate)
    }

    override func draw(into buffer: PixelBuffer) { delegate?.render(self, into: buffer) }
    override func scaleDidChange() { delegate?.layerScaleChanged(self) }
    override func pointerEntered(x: Double, y: Double) { delegate?.pointerEntered(self, x: x, y: y) }
    override func pointerLeft() { delegate?.pointerLeft(self) }
    override func pointerMoved(x: Double, y: Double) { delegate?.pointerMoved(self, x: x, y: y) }
    override func pointerButton(_ button: UInt32, pressed: Bool, time: UInt32) {
        delegate?.pointerButton(self, button: button, pressed: pressed, time: time)
    }
    func keyEvent(_ event: KeyEvent) { delegate?.keyEvent(self, event) }
    func keyboardFocusChanged(_ focused: Bool) { delegate?.keyboardFocusChanged(self, focused: focused) }
    func keyboardModifiersChanged(_ modifiers: KeyModifiers) { delegate?.keyboardModifiersChanged(self, modifiers) }

    public func close() {
        guard !tornDown else { return }
        tornDown = true
        display.unregister(self)
        teardownSurface()
        if let ls = unsafe layerSurface { unsafe zwlr_layer_surface_v1_destroy(ls) }
        unsafe wl_surface_destroy(surface)
        display.flush()
    }
}
