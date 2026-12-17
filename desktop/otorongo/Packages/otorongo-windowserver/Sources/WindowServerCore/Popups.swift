// SPDX-License-Identifier: BSD-2-Clause
//
// xdg_popup: menus, combo boxes, tooltips. From ADE (e329b0c2^/381a0bc4,
// undertow Popups.swift), relicensed BSD-2-Clause by the owner.
//
// A popup is positioned relative to its parent's window geometry, and
// painted above every window (the `popups` band). It must be in the scene,
// in hit-testing and in frame callbacks, or it opens and never draws (ADE
// HANDOFF §2.62).

import CWlroots

package enum PopupGeometry {
    /// The popup surface's layout origin: its parent's surface origin, plus
    /// the parent's window geometry offset, plus where the positioner put
    /// the popup, minus the popup's own geometry offset.
    package static func surfaceOrigin(parentSurfaceX px: Int32, parentSurfaceY py: Int32,
                                      parentGeometry pg: (x: Int32, y: Int32),
                                      popupPosition pp: (x: Int32, y: Int32),
                                      popupGeometry og: (x: Int32, y: Int32)) -> (x: Int32, y: Int32) {
        (px &+ pg.x &+ pp.x &- og.x, py &+ pg.y &+ pp.y &- og.y)
    }
}

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class PopupSurface {
    let popup: UnsafeMutablePointer<wlr_xdg_popup>
    package let surface: UnsafeMutablePointer<wlr_surface>
    package internal(set) var mapped = false
    var node: StageNode?
    /// The layer surface whose menu this is, while it grabs.
    weak var menuOf: LayerSurface?
    /// The nine pieces of its menu shadow, below the popup in the band.
    var shadowNodes: [StageNode] = []
    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []

    init(_ popup: UnsafeMutablePointer<wlr_xdg_popup>, compositor: Compositor) {
        unsafe self.popup = unsafe popup
        unsafe self.surface = unsafe popup.pointee.base.pointee.surface
        self.compositor = compositor
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe listeners.append(tw_listen(&surface.pointee.events.commit, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let p = unsafe Unmanaged<PopupSurface>.fromOpaque(ctx).takeUnretainedValue()
            // Keep a menu on its display: the positioner's constraints are
            // the compositor's to apply, on the first commit.
            if unsafe p.popup.pointee.base.pointee.initial_commit {
                p.unconstrain()
                p.compositor.popupFirstCommit(p)
            }
            p.compositor.place(p)
        }, unsafe me))
        unsafe listeners.append(tw_listen(&surface.pointee.events.map, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let p = unsafe Unmanaged<PopupSurface>.fromOpaque(ctx).takeUnretainedValue()
            p.mapped = true
            p.compositor.popupMapped(p)
        }, unsafe me))
        unsafe listeners.append(tw_listen(&surface.pointee.events.unmap, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let p = unsafe Unmanaged<PopupSurface>.fromOpaque(ctx).takeUnretainedValue()
            p.mapped = false
            p.compositor.popupUnmapped(p)
        }, unsafe me))
        unsafe listeners.append(tw_listen(&popup.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let p = unsafe Unmanaged<PopupSurface>.fromOpaque(ctx).takeUnretainedValue()
            p.mapped = false
            p.compositor.forgetPopup(p)
        }, unsafe me))
    }

    func teardown() {
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        unsafe listeners.removeAll()
    }

    deinit { teardown() }

    /// The popup's window (its geometry, or the whole surface) in layout
    /// points, given its surface origin.
    func windowRect(origin o: (x: Int32, y: Int32)) -> Rect {
        let g = unsafe popup.pointee.base.pointee.current.geometry
        if g.width > 0 && g.height > 0 { return Rect(x: o.x + g.x, y: o.y + g.y, width: g.width, height: g.height) }
        return unsafe Rect(x: o.x, y: o.y, width: surface.pointee.current.width, height: surface.pointee.current.height)
    }

    /// The parent's surface origin and window-geometry offset, whoever the
    /// parent is: a toplevel or another popup.
    private var parentFrame: (x: Int32, y: Int32, gx: Int32, gy: Int32)? {
        guard let parent = unsafe popup.pointee.parent else { return nil }
        if let t = compositor.toplevels.first(where: { unsafe $0.surface == parent }) {
            let g = t.geometry
            return (t.surfaceX, t.surfaceY, g.x, g.y)
        }
        if let p = compositor.popups.first(where: { unsafe $0.surface == parent }), let o = p.origin {
            let g = unsafe p.popup.pointee.base.pointee.current.geometry
            return (o.x, o.y, g.x, g.y)
        }
        // A layer surface's popup (the menu bar's menus, Phase 4).
        if let l = compositor.layers.first(where: { unsafe $0.surface == parent && $0.mapped }) {
            return (l.rect.x, l.rect.y, 0, 0)
        }
        return nil
    }

    /// The popup surface's top-left in the layout, once its parent is known.
    package var origin: (x: Int32, y: Int32)? {
        guard let f = parentFrame else { return nil }
        let pos = unsafe popup.pointee.current.geometry
        let own = unsafe popup.pointee.base.pointee.current.geometry
        return PopupGeometry.surfaceOrigin(parentSurfaceX: f.x, parentSurfaceY: f.y, parentGeometry: (f.gx, f.gy),
                                           popupPosition: (pos.x, pos.y), popupGeometry: (own.x, own.y))
    }

    package var width: Int32 { unsafe surface.pointee.current.width }
    package var height: Int32 { unsafe surface.pointee.current.height }

    /// The toplevel at the root of this popup's chain, if any.
    package var rootToplevel: Toplevel? {
        var p = self
        for _ in 0..<16 {
            guard let parent = unsafe p.popup.pointee.parent else { return nil }
            if let t = compositor.toplevels.first(where: { unsafe $0.surface == parent }) { return t }
            guard let up = compositor.popups.first(where: { unsafe $0.surface == parent }) else { return nil }
            p = up
        }
        return nil
    }

    /// The layer surface at the root of this popup's chain, if one is.
    var rootLayer: LayerSurface? {
        var p = self
        for _ in 0..<16 {
            guard let parent = unsafe p.popup.pointee.parent else { return nil }
            if let l = compositor.layers.first(where: { unsafe $0.surface == parent }) { return l }
            guard let up = compositor.popups.first(where: { unsafe $0.surface == parent }) else { return nil }
            p = up
        }
        return nil
    }

    /// Keep the popup on the display its window is on.
    private func unconstrain() {
        guard let root = rootSurfaceOrigin else { return }
        let d = compositor.layout.display(for: Rect(x: root.x, y: root.y, width: 1, height: 1))
            ?? DisplayBox(name: "", x: 0, y: 0, width: 0, height: 0)
        // wlroots wants the box in the root parent's surface coordinates,
        // for a submenu as much as for a menu (wlr_xdg_shell.h).
        var box = wlr_box(x: d.x &- root.x, y: d.y &- root.y, width: d.width, height: d.height)
        unsafe wlr_xdg_popup_unconstrain_from_box(popup, &box)
    }

    /// The layout position of the surface at the root of this popup's chain:
    /// a toplevel's, or a layer surface's.
    private var rootSurfaceOrigin: (x: Int32, y: Int32)? {
        var p = self
        for _ in 0..<16 {
            guard let parent = unsafe p.popup.pointee.parent else { return nil }
            if let t = compositor.toplevels.first(where: { unsafe $0.surface == parent }) { return (t.surfaceX, t.surfaceY) }
            if let l = compositor.layers.first(where: { unsafe $0.surface == parent && $0.mapped }) {
                return (l.rect.x, l.rect.y)
            }
            guard let up = compositor.popups.first(where: { unsafe $0.surface == parent }) else { return nil }
            p = up
        }
        return nil
    }
}
