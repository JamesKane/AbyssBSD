// SPDX-License-Identifier: BSD-2-Clause
//
// Sheets and drawers (PHASE5 T3, otorongo_window_v1). An application says a
// window hangs from another of its own; the WindowServer keeps it there:
// centred under the parent's title bar (a sheet) or at its side (a drawer),
// in front of the parent, moving with it, and holding the keyboard the
// parent would have had. The parent is modal to its sheet in the client
// (AppKit drops the input it gets then); here a click on the parent brings
// the sheet forward and gives it the keyboard.

import CWlroots

/// One window hanging from another.
final class Attachment {
    weak var sheet: Toplevel?
    weak var parent: Toplevel?
    let edge: UInt32
    var offset: Int32
    /// The protocol object's address, kept as a number: a stored pointer would make this class unsafe to use.
    let resource: UInt

    init(sheet: Toplevel, parent: Toplevel, edge: UInt32, offset: Int32, resource: OpaquePointer) {
        self.sheet = sheet; self.parent = parent; self.edge = edge; self.offset = offset; self.resource = UInt(bitPattern: resource)
    }
}

extension Compositor {
    /// Offer otorongo_window_v1 to every client.
    func makeWindowRequests() {
        var hooks = unsafe tw_window_hooks()
        unsafe hooks.ctx = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe hooks.attach = { ctx, client, attachment, surface, parent, edge, offset in
            guard let ctx = unsafe ctx, let client = unsafe client, let attachment = unsafe attachment,
                  let surface = unsafe surface, let parent = unsafe parent else { return false }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            return unsafe c.attach(OpaquePointer(attachment), client: client, surface: surface, parent: parent,
                                   edge: edge, offset: offset)
        }
        unsafe hooks.set_offset = { ctx, attachment, offset in
            guard let ctx = unsafe ctx, let attachment = unsafe attachment else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            unsafe c.setOffset(of: OpaquePointer(attachment), to: offset)
        }
        unsafe hooks.detach = { ctx, attachment in
            guard let ctx = unsafe ctx, let attachment = unsafe attachment else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            unsafe c.detach(OpaquePointer(attachment))
        }
        unsafe windowRequests = unsafe withUnsafePointer(to: &hooks) { unsafe tw_windows_create(session.display, $0) }
        if unsafe windowRequests == nil { ServerLog.say("otorongo_window_v1: could not create the global") }
    }

    private func toplevel(of resource: UnsafeMutablePointer<wl_resource>, client: OpaquePointer) -> Toplevel? {
        guard let s = unsafe wlr_surface_from_resource(resource) else { return nil }
        return toplevels.first { unsafe $0.surface == s && $0.client == client }
    }

    private func attach(_ resource: OpaquePointer, client: OpaquePointer, surface: UnsafeMutablePointer<wl_resource>,
                        parent: UnsafeMutablePointer<wl_resource>, edge: UInt32, offset: Int32) -> Bool {
        guard let s = unsafe toplevel(of: surface, client: client), let p = unsafe toplevel(of: parent, client: client),
              s !== p, !isAncestor(s, of: p) else { return false }
        attachments.removeAll { $0.sheet === s }
        attachments.append(unsafe Attachment(sheet: s, parent: p, edge: edge, offset: offset, resource: resource))
        sheetsAttached += 1
        if s.mapped { relayout(s); raise(p); sheetAppeared(s) }
        return true
    }

    /// Whether `a` hangs, however far down, from `b`: hanging a window from its own sheet is a loop.
    private func isAncestor(_ a: Toplevel, of b: Toplevel) -> Bool {
        var at: Toplevel? = b
        var steps = 0
        while let t = at, steps < 32 {
            if t === a { return true }
            at = attachments.first { $0.sheet === t }?.parent
            steps += 1
        }
        return false
    }

    private func setOffset(of resource: OpaquePointer, to offset: Int32) {
        guard let a = attachments.first(where: { $0.resource == UInt(bitPattern: resource) }) else { return }
        a.offset = offset
        if let s = a.sheet, s.mapped { relayout(s) }
    }

    private func detach(_ resource: OpaquePointer) {
        attachments.removeAll { $0.resource == UInt(bitPattern: resource) }
    }

    /// `t` has gone: what hung from it, and what it hung from, are alone.
    func dropAttachments(of t: Toplevel) {
        attachments.removeAll { $0.sheet === t || $0.parent === t || $0.sheet == nil || $0.parent == nil }
    }

    func attachment(ofSheet t: Toplevel) -> Attachment? { attachments.first { $0.sheet === t } }

    /// The window hanging from `t` that is in front, when one is mapped.
    package func sheet(of t: Toplevel) -> Toplevel? {
        for s in toplevels.reversed() where s.mapped && !s.concealed {
            if attachments.contains(where: { $0.sheet === s && $0.parent === t }) { return sheet(of: s) ?? s }
        }
        return nil
    }

    /// Put `t` where its attachment says (a no-op for a window hanging from nothing).
    func positionAsSheet(_ t: Toplevel) {
        guard let a = attachment(ofSheet: t), let p = a.parent, p.mapped else { return }
        let w = p.contentRect
        switch a.edge {
        case 2: t.x = w.x - t.width
        case 3: t.x = w.x + w.width
        default: t.x = w.x + (w.width - t.width) / 2
        }
        t.y = w.y + a.offset
    }

    /// The windows hanging from `t` follow it.
    func relayoutSheets(of t: Toplevel) {
        for a in attachments where a.parent === t {
            if let s = a.sheet, s.mapped { relayout(s) }
        }
    }

    func raiseSheets(of t: Toplevel) {
        for a in attachments where a.parent === t {
            if let s = a.sheet, s.mapped { raise(s) }
        }
    }
}
