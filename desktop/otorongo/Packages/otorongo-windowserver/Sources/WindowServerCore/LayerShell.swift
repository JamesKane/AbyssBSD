// SPDX-License-Identifier: BSD-2-Clause
//
// wlr-layer-shell, server side (PHASE2 P2.7): what the shell is built on.
// The desktop is a BACKGROUND surface, the menu bar a TOP strip with an
// exclusive zone, the Dock a BOTTOM shelf. Offered only on the privileged
// socket (P2.8): an ordinary app cannot draw over the menu bar.
//
// From ADE (e329b0c2^/381a0bc4, undertow LayerShell.swift), relicensed
// BSD-2-Clause by the owner. `LayerArrange.place` is ADE's pure placement
// rule; what changed is that surfaces become stage nodes in their band, and
// the usable area they leave is what window placement and zoom use.

import CWlroots

/// The anchor bits, as the protocol numbers them.
package struct LayerAnchor: OptionSet, Sendable {
    package let rawValue: UInt32
    package init(rawValue: UInt32) { self.rawValue = rawValue }
    package static let top = LayerAnchor(rawValue: 1)
    package static let bottom = LayerAnchor(rawValue: 2)
    package static let left = LayerAnchor(rawValue: 4)
    package static let right = LayerAnchor(rawValue: 8)
    package var spansHorizontally: Bool { contains(.left) && contains(.right) }
    package var spansVertically: Bool { contains(.top) && contains(.bottom) }
}

/// What a layer surface asks for.
package struct LayerRequest: Equatable, Sendable {
    package var anchor: LayerAnchor
    package var desiredWidth: Int32
    package var desiredHeight: Int32
    package var marginTop: Int32 = 0, marginRight: Int32 = 0, marginBottom: Int32 = 0, marginLeft: Int32 = 0
    /// Space reserved along the anchored edge; -1 ignores everyone else's
    /// reservations (the desktop paints under the menu bar).
    package var exclusiveZone: Int32 = 0

    package init(anchor: LayerAnchor, desiredWidth: Int32, desiredHeight: Int32) {
        self.anchor = anchor; self.desiredWidth = desiredWidth; self.desiredHeight = desiredHeight
    }
}

package enum LayerArrange {
    /// Where a surface goes, and what the usable area becomes after it. A
    /// surface with an exclusive zone shrinks the area for every surface
    /// arranged after it.
    package static func place(_ req: LayerRequest, in usable: Rect, output: Rect) -> (rect: Rect, usable: Rect) {
        let box = req.exclusiveZone < 0 ? output : usable
        var w = req.desiredWidth, h = req.desiredHeight
        if w == 0 || req.anchor.spansHorizontally { w = box.width - req.marginLeft - req.marginRight }
        if h == 0 || req.anchor.spansVertically { h = box.height - req.marginTop - req.marginBottom }
        w = max(w, 0); h = max(h, 0)
        let x: Int32 = switch (req.anchor.contains(.left), req.anchor.contains(.right)) {
        case (true, false): box.x + req.marginLeft
        case (false, true): box.x + box.width - w - req.marginRight
        default: box.x + (box.width - w) / 2
        }
        let y: Int32 = switch (req.anchor.contains(.top), req.anchor.contains(.bottom)) {
        case (true, false): box.y + req.marginTop
        case (false, true): box.y + box.height - h - req.marginBottom
        default: box.y + (box.height - h) / 2
        }
        let rect = Rect(x: x, y: y, width: w, height: h)
        guard req.exclusiveZone > 0 else { return (rect, usable) }
        // Reserved along the one edge it is anchored to; a surface anchored
        // to opposite edges of that axis has no side to take it from.
        var left = usable
        let zone = req.exclusiveZone
        let a = req.anchor
        if a.contains(.top) && !a.contains(.bottom) {
            let take = min(zone + req.marginTop, left.height)
            left.y += take; left.height -= take
        } else if a.contains(.bottom) && !a.contains(.top) {
            left.height -= min(zone + req.marginBottom, left.height)
        } else if a.contains(.left) && !a.contains(.right) {
            let take = min(zone + req.marginLeft, left.width)
            left.x += take; left.width -= take
        } else if a.contains(.right) && !a.contains(.left) {
            left.width -= min(zone + req.marginRight, left.width)
        }
        left.width = max(left.width, 0); left.height = max(left.height, 0)
        return (rect, left)
    }
}

/// One layer-shell surface.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class LayerSurface {
    let handle: UnsafeMutablePointer<wlr_layer_surface_v1>
    package let surface: UnsafeMutablePointer<wlr_surface>
    package internal(set) var mapped = false
    package internal(set) var rect = Rect(x: 0, y: 0, width: 0, height: 0)
    var node: StageNode?
    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []

    package var namespace: String { unsafe handle.pointee.namespace.map { unsafe String(cString: $0) } ?? "" }
    /// The Dock's surface, by its namespace: its answer to the pointer is
    /// timed (C6). Kept, since it is asked at every motion.
    private(set) lazy var isDock = namespace == "dock"
    /// 0 background, 1 bottom, 2 top, 3 overlay.
    package var layer: UInt32 { unsafe handle.pointee.current.layer.rawValue }
    package var band: SceneBand {
        switch layer {
        case 0: .background
        case 1: .bottom
        case 2: .top
        default: .overlay
        }
    }
    /// A click gives it the keyboard (`on_demand` or `exclusive`).
    package var takesKeyboardOnClick: Bool {
        unsafe handle.pointee.current.keyboard_interactive != ZWLR_LAYER_SURFACE_V1_KEYBOARD_INTERACTIVITY_NONE
    }
    /// `exclusive` on top or overlay: it has the keyboard while mapped.
    package var wantsExclusiveKeyboard: Bool {
        unsafe handle.pointee.current.keyboard_interactive == ZWLR_LAYER_SURFACE_V1_KEYBOARD_INTERACTIVITY_EXCLUSIVE && layer >= 2
    }
    /// The display it is on, by name: the one the client chose, else the main
    /// one at the time. **Kept as a name, never read back from
    /// `handle.output`**: wlroots 0.20 does not clear that pointer when its
    /// output is destroyed (a VT switch destroys every DRM output), so it
    /// dangles until `outputLost` parks it and `outputReturned` binds the
    /// new one (ADE HANDOFF §2.114).
    internal(set) var homeName: String
    /// The first display it was on, which an implicitly placed surface goes
    /// back to when that display returns as the main one.
    let firstHome: String
    /// The client named no output: the surface follows the main display.
    let followsMain: Bool
    var outputName: String? { homeName }

    init(_ handle: UnsafeMutablePointer<wlr_layer_surface_v1>, compositor: Compositor) {
        unsafe self.handle = unsafe handle
        unsafe self.surface = unsafe handle.pointee.surface
        self.compositor = compositor
        // No output named: the main display's (the protocol lets the
        // compositor choose).
        let named = unsafe handle.pointee.output.map { unsafe String(cString: $0.pointee.name) }
        followsMain = named == nil
        if unsafe handle.pointee.output == nil, let main = compositor.layout.main,
           let o = unsafe compositor.session.output(named: main.name) {
            unsafe handle.pointee.output = unsafe o
        }
        homeName = named ?? compositor.layout.main?.name ?? ""
        firstHome = homeName
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        func on(_ s: UnsafeMutablePointer<wl_signal>,
                _ fn: @escaping @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Void) {
            unsafe listeners.append(tw_listen(s, fn, me))
        }
        unsafe on(&surface.pointee.events.map) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let l = unsafe Unmanaged<LayerSurface>.fromOpaque(ctx).takeUnretainedValue()
            l.mapped = true
            l.compositor.layerMapped(l)
        }
        unsafe on(&surface.pointee.events.unmap) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let l = unsafe Unmanaged<LayerSurface>.fromOpaque(ctx).takeUnretainedValue()
            l.mapped = false
            l.compositor.layerUnmapped(l)
        }
        // A client may change its anchors or zone at any time; the first
        // commit must be answered with a configure before it may attach.
        unsafe on(&surface.pointee.events.commit) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let l = unsafe Unmanaged<LayerSurface>.fromOpaque(ctx).takeUnretainedValue()
            l.compositor.layerCommitted(l)
        }
        unsafe on(&handle.pointee.events.destroy) { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let l = unsafe Unmanaged<LayerSurface>.fromOpaque(ctx).takeUnretainedValue()
            l.compositor.layerDestroyed(l)
        }
    }

    func teardown() {
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        unsafe listeners.removeAll()
    }

    deinit { teardown() }

    var request: LayerRequest {
        let s = unsafe handle.pointee.current
        var r = LayerRequest(anchor: LayerAnchor(rawValue: s.anchor), desiredWidth: Int32(s.desired_width),
                             desiredHeight: Int32(s.desired_height))
        r.marginTop = s.margin.top; r.marginRight = s.margin.right
        r.marginBottom = s.margin.bottom; r.marginLeft = s.margin.left
        r.exclusiveZone = s.exclusive_zone
        return r
    }

    /// The size decided, told to the client when it changed or when it has
    /// not been told anything yet.
    func configure(_ r: Rect) {
        let changed = r.width != rect.width || r.height != rect.height
        rect = r
        // Not before its first commit: wlroots asserts (as for xdg, §2.98).
        guard unsafe handle.pointee.initialized else { return }
        if unsafe changed || handle.pointee.initial_commit || !handle.pointee.configured {
            _ = unsafe wlr_layer_surface_v1_configure(handle, UInt32(max(r.width, 0)), UInt32(max(r.height, 0)))
        }
    }
}

extension Compositor {
    // MARK: - Layer shell

    func newLayer(_ h: UnsafeMutablePointer<wlr_layer_surface_v1>) {
        unsafe layers.append(LayerSurface(h, compositor: self))
    }

    func layerCommitted(_ l: LayerSurface) {
        arrangeLayers()
        if l.mapped, l.wantsExclusiveKeyboard { seat?.giveKeyboard(to: l) }
    }

    func layerMapped(_ l: LayerSurface) {
        arrangeLayers()
        if l.node == nil { l.node = unsafe stage.add(.surface(l.surface), band: l.band, x: l.rect.x, y: l.rect.y) }
        if l.wantsExclusiveKeyboard { seat?.giveKeyboard(to: l) }
    }

    func layerUnmapped(_ l: LayerSurface) {
        if let n = l.node { stage.remove(n) }
        l.node = nil
        seat?.layerGone(l)
        arrangeLayers()
    }

    func layerDestroyed(_ l: LayerSurface) {
        if l.mapped { l.mapped = false; layerUnmapped(l) }
        l.teardown()
        layers.removeAll { $0 === l }
        seat?.layerGone(l)
    }

    /// Place every layer surface, display by display: those with an
    /// exclusive zone first (top layers first), so the menu bar's strip is
    /// reserved before anything else is placed; then the rest. What is left
    /// is the display's usable area for windows.
    package func arrangeLayers() {
        var usable: [String: Rect] = [:]
        for d in layout.displays {
            let output = Rect(x: d.x, y: d.y, width: d.width, height: d.height)
            var left = output
            let on = layers.filter { $0.homeName == d.name }
            let ordered = on.filter { $0.request.exclusiveZone > 0 }.sorted { $0.layer > $1.layer }
                + on.filter { $0.request.exclusiveZone <= 0 }.sorted { $0.layer > $1.layer }
            for l in ordered {
                let placed = LayerArrange.place(l.request, in: left, output: output)
                l.configure(placed.rect)
                // Only a mapped surface reserves space: one still being set
                // up must not move windows yet.
                if l.mapped { left = placed.usable }
                if let n = l.node { stage.frame(n, x: placed.rect.x, y: placed.rect.y,
                                                width: placed.rect.width, height: placed.rect.height) }
            }
            if left != output { usable[d.name] = left }
        }
        if usable != layerUsable {
            layerUsable = usable
            for t in toplevels where t.mapped && t.maximized { setMaximized(t, true) }
        }
    }

    /// Mapped layer surfaces in `bands`, top first (hit-testing).
    package func visibleLayers(in bands: [SceneBand]) -> [LayerSurface] {
        var out: [LayerSurface] = []
        for b in bands {
            for l in layers.reversed() where unsafe l.mapped && l.band == b && wlr_surface_has_buffer(l.surface) { out.append(l) }
        }
        return out
    }
}
