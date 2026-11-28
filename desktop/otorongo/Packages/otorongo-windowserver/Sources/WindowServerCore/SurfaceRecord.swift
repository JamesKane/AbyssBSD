// SPDX-License-Identifier: BSD-2-Clause
//
// What the WindowServer keeps per client surface: its commit count, its
// current buffer, and the texture a frame draws it from.
//
// **Textures are made when a frame draws a surface, not when it commits.**
// Given a renderer, wlroots turns every committed buffer into a texture on
// the spot, inside the event dispatch. Under pixman that is nearly free (the
// texture wraps the shm memory), but under GLES it is an upload, and C2's
// flooders, committing as fast as they can on surfaces nobody draws, made
// dispatch overrun the frame: 216 of 600 flips missed and the healthy client
// starved (P2.13). So the compositor has no renderer. Without one, wlroots
// keeps a committed buffer only while the commit event runs, so the record
// takes its own lock on it then (and gives it back, which releases it to the
// client, when the next buffer replaces it), and gathers the damage. The
// scene asks for the texture as it latches a frame: a surface is uploaded at
// most once a frame, only where it changed, and only if something draws it.

import CWlroots

/// One per client surface, made when the surface is (never on the frame
/// path), kept in its `data`; it frees its own listeners when the surface
/// goes (wlroots asserts that destroy listeners are gone, ADE §2.82).
package final class SurfaceRecord {
    private unowned let compositor: Compositor
    private let surface: UnsafeMutablePointer<wlr_surface>
    private var commit: UnsafeMutablePointer<tw_listener>?
    private var destroy: UnsafeMutablePointer<tw_listener>?
    /// The surface's current buffer, locked by us.
    private var held: UnsafeMutablePointer<wlr_buffer>?
    /// What changed in it since the texture was last brought up to date, in
    /// buffer coordinates, and whether anything did.
    private let damage: UnsafeMutablePointer<pixman_region32_t>
    private var dirty = false
    private var texture: UnsafeMutablePointer<wlr_texture>?

    private init(_ c: Compositor, _ s: UnsafeMutablePointer<wlr_surface>) {
        compositor = c
        surface = s
        damage = .allocate(capacity: 1)
        pixman_region32_init(damage)
    }

    /// Keep a record for `surface`, in its `data`, until it is destroyed.
    static func watch(_ surface: UnsafeMutablePointer<wlr_surface>, for c: Compositor) {
        let record = SurfaceRecord(c, surface)
        let me = Unmanaged.passRetained(record).toOpaque()
        surface.pointee.data = me
        record.commit = tw_listen(&surface.pointee.events.commit, { ctx, _ in
            guard let ctx else { return }
            Unmanaged<SurfaceRecord>.fromOpaque(ctx).takeUnretainedValue().committed()
        }, me)
        record.destroy = tw_listen(&surface.pointee.events.destroy, { ctx, _ in
            guard let ctx else { return }
            Unmanaged<SurfaceRecord>.fromOpaque(ctx).takeRetainedValue().destroyed()
        }, me)
    }

    /// The commit event is the one moment wlroots still holds the buffer.
    private func committed() {
        compositor.clientCommits += 1
        let s = surface.pointee
        if s.current.committed & UInt32(WLR_SURFACE_STATE_BUFFER.rawValue) != 0 {
            let next = s.current.buffer
            if let next { _ = wlr_buffer_lock(next) }
            if let held { wlr_buffer_unlock(held) }
            if let next, let held, next.pointee.width != held.pointee.width || next.pointee.height != held.pointee.height {
                dropTexture()
            }
            held = next
            if next == nil { dropTexture() }
        }
        guard held != nil else { return }
        pixman_region32_union(damage, damage, &surface.pointee.buffer_damage)
        dirty = true
    }

    private func destroyed() {
        dropTexture()
        if let held { wlr_buffer_unlock(held) }
        held = nil
        pixman_region32_fini(damage)
        damage.deallocate()
        tw_listener_free(commit)
        tw_listener_free(destroy)
        surface.pointee.data = nil
    }

    private func dropTexture() {
        if let t = texture { wlr_texture_destroy(t) }
        texture = nil
    }

    /// The texture to draw `surface` with now, made or brought up to date
    /// from its current buffer; nil if it has none. A surface the WindowServer
    /// doesn't know (none, today) falls back to wlroots' own texture.
    @inline(__always)
    package static func texture(of surface: UnsafeMutablePointer<wlr_surface>,
                                renderer: UnsafeMutablePointer<wlr_renderer>?) -> UnsafeMutablePointer<wlr_texture>? {
        guard let d = surface.pointee.data, let renderer else { return wlr_surface_get_texture(surface) }
        return Unmanaged<SurfaceRecord>.fromOpaque(d).takeUnretainedValue().current(renderer)
    }

    private func current(_ renderer: UnsafeMutablePointer<wlr_renderer>) -> UnsafeMutablePointer<wlr_texture>? {
        guard let buf = held else { return nil }
        if let t = texture, !dirty { return t }
        defer { pixman_region32_clear(damage); dirty = false }
        // Up to date where the renderer can (an shm upload of only what
        // changed); otherwise made anew (dmabufs, pixman, a first draw).
        if let t = texture, wlr_texture_update_from_buffer(t, buf, damage) { return t }
        dropTexture()
        texture = wlr_texture_from_buffer(renderer, buf)
        return texture
    }
}
