// SPDX-License-Identifier: BSD-2-Clause
//
// Outputs that go and come back: what the compositor does when wlroots
// destroys a `wlr_output` (a VT switch destroys every DRM output; an
// unplugged monitor destroys one) and announces another later.
//
// **The logical display outlives the `wlr_output` under it.** A display is
// its name, its place in the layout, its scene, its windows and its layer
// surfaces. Nothing here keeps a `wlr_output` pointer past the destroy
// signal: layer surfaces are parked (their `output` field cleared, their
// home kept as a name), and every window forgets the outputs it was told it
// is on. When an output of the same name comes back, the new `wlr_output` is
// bound to the same display; when a display is gone for good, its windows
// move to the main display and its layer surfaces follow or close.

import CWlroots

extension Compositor {
    /// `o` is being destroyed (inside wlroots' destroy signal, while it is
    /// still valid): let go of every pointer to it.
    package func outputLost(_ o: UnsafeMutablePointer<wlr_output>) {
        for l in layers where unsafe l.handle.pointee.output == o { unsafe l.handle.pointee.output = nil }
        for t in toplevels {
            unsafe t.outputsOn.removeAll { $0 == o }
            unsafe t.outputsScratch.removeAll { $0 == o }
        }
    }

    /// A `wlr_output` for display `name` exists again (the same one back, or a
    /// replacement): the layer surfaces that live there are bound to it.
    package func outputReturned(_ o: UnsafeMutablePointer<wlr_output>) {
        let name = unsafe String(cString: o.pointee.name)
        for l in layers where l.homeName == name { unsafe l.handle.pointee.output = unsafe o }
    }

    /// A display is gone for good (unplugged and not coming back, or a pause
    /// ended without it): the windows on it move to the main display, keeping
    /// their place relative to the display's corner and a reachable title bar,
    /// and remember where they were. Layer surfaces the client placed
    /// nowhere follow the main display; those it placed there are closed, as
    /// sway does, for the client to make again. Returns the display and its
    /// index, or nil when it is the last one: a layout is never empty, so
    /// the last display stays, waiting for its output to return.
    package func removeDisplay(_ name: String) -> (box: DisplayBox, index: Int)? {
        guard layout.displays.count > 1, let box = layout.named(name), let index = layout.index(of: name) else { return nil }
        var new = layout
        new.remove(name)
        guard let dest = new.main else { return nil }
        let moved = toplevels.filter { $0.mapped && !$0.concealed && layout.display(for: $0.windowRect)?.name == name }
        for t in moved {
            let w = t.windowRect
            let rx = min(max(w.x - box.x, -w.width + 40), dest.width - 40)
            let top = dest.name == new.main?.name ? Self.menuBarHeight : 0
            let ry = min(max(w.y - box.y, top), dest.height - 40)
            let home = (t.x, t.y)
            t.x += dest.x + rx - w.x
            t.y += dest.y + ry - w.y
            t.displaced = Toplevel.Displaced(display: name, homeX: home.0, homeY: home.1, movedX: t.x, movedY: t.y)
        }
        for l in layers where l.homeName == name {
            if l.followsMain {
                l.homeName = dest.name
                unsafe l.handle.pointee.output = unsafe session.output(named: dest.name)
            }
        }
        for l in layers where l.homeName == name && !l.followsMain { unsafe wlr_layer_surface_v1_destroy(l.handle) }
        layerUsable[name] = nil
        outputsChanged(new)
        arrangeLayers()
        for t in moved {
            if t.fullscreen { setFullscreen(t, true) } else if t.maximized { setMaximized(t, true) }
        }
        ServerLog.say("display \(name) is gone; \(moved.count) window(s) moved to \(dest.name)")
        return (box, index)
    }

    /// The display `box` is back (its output is announced again): at its old
    /// place in the order and the layout, with the windows it lost, unless
    /// the person has moved them since.
    package func restoreDisplay(_ box: DisplayBox, at index: Int) {
        var new = layout
        new.insert(box, at: index)
        let name = box.name
        for l in layers where l.followsMain && l.firstHome == name && index == 0 {
            l.homeName = name
            unsafe l.handle.pointee.output = unsafe session.output(named: name)
        }
        outputsChanged(new)
        var back: [Toplevel] = []
        for t in toplevels {
            guard let d = t.displaced, d.display == name else { continue }
            t.displaced = nil
            guard t.x == d.movedX, t.y == d.movedY else { continue }
            t.x = d.homeX; t.y = d.homeY
            back.append(t)
        }
        arrangeLayers()
        for t in back {
            if t.fullscreen { setFullscreen(t, true) } else if t.maximized { setMaximized(t, true) } else { relayout(t) }
        }
        ServerLog.say("display \(name) is back; \(back.count) window(s) returned")
    }

    /// The same display under another connector name.
    package func renameDisplay(from old: String, to new: String) {
        var l = layout
        l.rename(old, to: new)
        if let u = layerUsable.removeValue(forKey: old) { layerUsable[new] = u }
        for layer in layers where layer.homeName == old { layer.homeName = new }
        for t in toplevels { if t.displaced?.display == old { t.displaced?.display = new } }
        for s in stage.scenes where s.displayName == old { if let d = l.named(new) { s.show(d) } }
        outputsChanged(l)
    }

    /// The seat went away: whatever a person was in the middle of cannot be
    /// finished, its releases will happen on another VT.
    package func sessionPaused() {
        if moving != nil { endMove() }
        if resizing != nil { endResize() }
        seat?.sessionPaused()
    }

    /// The seat is back: clients draw again, whatever stood still is shown.
    package func sessionResumed() {
        stage.invalidate()
        seat?.sessionResumed()
    }
}
