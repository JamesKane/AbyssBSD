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
/// Every record there is, so that a lost renderer's textures can be let go
/// (`WlrootsSession.replaceRenderer`). Records hold it, and leave it when
/// their surface goes, which may be after the compositor has.
final class SurfaceRecords {
    fileprivate var all: [ObjectIdentifier: SurfaceRecord] = [:]
    var count: Int { all.count }

    /// Each surface's texture is made anew from its current buffer when it is
    /// next drawn; the picture of one that has lost its buffer is gone.
    func dropTextures() {
        for r in all.values { r.rendererGone() }
    }
}

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`; releases its texture and buffer lock
package final class SurfaceRecord {
    private let records: SurfaceRecords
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
    /// The last picture the surface had when it lost its buffer (a menu that
    /// closed), and its size in points, kept for the one that wants to fade
    /// it out (`takePicture`); destroyed with the surface if nobody does.
    private var ghost: UnsafeMutablePointer<wlr_texture>?
    private var ghostSize = (width: Int32(0), height: Int32(0))
    /// The surface's size when it last had a buffer.
    private var lastSize = (width: Int32(0), height: Int32(0))

    private init(_ c: Compositor, _ s: UnsafeMutablePointer<wlr_surface>) {
        compositor = c
        records = c.surfaceRecords
        unsafe surface = unsafe s
        unsafe damage = .allocate(capacity: 1)
        unsafe pixman_region32_init(damage)
    }

    /// Keep a record for `surface`, in its `data`, until it is destroyed.
    static func watch(_ surface: UnsafeMutablePointer<wlr_surface>, for c: Compositor) {
        let record = unsafe SurfaceRecord(c, surface)
        record.records.all[ObjectIdentifier(record)] = record
        let me = unsafe Unmanaged.passRetained(record).toOpaque()
        unsafe surface.pointee.data = unsafe me
        unsafe record.commit = unsafe tw_listen(&surface.pointee.events.commit, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<SurfaceRecord>.fromOpaque(ctx).takeUnretainedValue().committed()
        }, unsafe me)
        unsafe record.destroy = unsafe tw_listen(&surface.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<SurfaceRecord>.fromOpaque(ctx).takeRetainedValue().destroyed()
        }, unsafe me)
    }

    /// The commit event is the one moment wlroots still holds the buffer.
    private func committed() {
        compositor.clientCommits += 1
        let s = unsafe surface.pointee
        if unsafe s.current.committed & UInt32(WLR_SURFACE_STATE_BUFFER.rawValue) != 0 {
            let next = unsafe s.current.buffer
            if let next = unsafe next {
                _ = unsafe wlr_buffer_lock(next)
                dropGhost()
                lastSize = unsafe (s.current.width, s.current.height)
            }
            if let held = unsafe held { unsafe wlr_buffer_unlock(held) }
            if let next = unsafe next, let held = unsafe held, unsafe next.pointee.width != held.pointee.width || next.pointee.height != held.pointee.height {
                dropTexture()
            }
            unsafe held = unsafe next
            if unsafe next == nil { stashTexture() }
        }
        guard unsafe held != nil else { return }
        unsafe pixman_region32_union(damage, damage, &surface.pointee.buffer_damage)
        dirty = true
    }

    fileprivate func rendererGone() {
        dropTexture()
        dropGhost()
    }

    private func destroyed() {
        records.all[ObjectIdentifier(self)] = nil
        dropTexture()
        dropGhost()
        if let held = unsafe held { unsafe wlr_buffer_unlock(held) }
        unsafe held = nil
        unsafe pixman_region32_fini(damage)
        unsafe damage.deallocate()
        unsafe tw_listener_free(commit)
        unsafe tw_listener_free(destroy)
        unsafe surface.pointee.data = nil
    }

    /// The surface lost its buffer: what it last showed is kept, not destroyed.
    private func stashTexture() {
        guard let t = unsafe texture else { return }
        dropGhost()
        unsafe ghost = unsafe t
        ghostSize = lastSize
        unsafe texture = nil
    }

    private func dropGhost() {
        if let g = unsafe ghost { unsafe wlr_texture_destroy(g) }
        unsafe ghost = nil
    }

    /// What `surface` last showed, as a texture the caller now owns (and
    /// must destroy), with its size in points; nil if it never drew. Taken
    /// from a surface that has just lost its buffer, or is about to.
    static func takePicture(of surface: UnsafeMutablePointer<wlr_surface>)
        -> (texture: UnsafeMutablePointer<wlr_texture>, width: Int32, height: Int32)? {
        guard let d = unsafe surface.pointee.data else { return nil }
        let r = unsafe Unmanaged<SurfaceRecord>.fromOpaque(d).takeUnretainedValue()
        if let g = unsafe r.ghost {
            unsafe r.ghost = nil
            return unsafe (g, r.ghostSize.width, r.ghostSize.height)
        }
        if let t = unsafe r.texture, r.lastSize.width > 0 {
            unsafe r.texture = nil
            return unsafe (t, r.lastSize.width, r.lastSize.height)
        }
        return nil
    }

    private func dropTexture() {
        if let t = unsafe texture { unsafe wlr_texture_destroy(t) }
        unsafe texture = nil
    }

    /// The texture to draw `surface` with now, made or brought up to date
    /// from its current buffer; nil if it has none. A surface the WindowServer
    /// doesn't know (none, today) falls back to wlroots' own texture.
    @inline(__always)
    package static func texture(of surface: UnsafeMutablePointer<wlr_surface>,
                                renderer: UnsafeMutablePointer<wlr_renderer>?) -> UnsafeMutablePointer<wlr_texture>? {
        guard let d = unsafe surface.pointee.data, let renderer = unsafe renderer else { return unsafe wlr_surface_get_texture(surface) }
        return unsafe Unmanaged<SurfaceRecord>.fromOpaque(d).takeUnretainedValue().current(renderer)
    }

    private func current(_ renderer: UnsafeMutablePointer<wlr_renderer>) -> UnsafeMutablePointer<wlr_texture>? {
        guard let buf = unsafe held else { return nil }
        if let t = unsafe texture, !dirty { return unsafe t }
        defer { unsafe pixman_region32_clear(damage); dirty = false }
        // Up to date where the renderer can (an shm upload of only what
        // changed); otherwise made anew (dmabufs, pixman, a first draw).
        if let t = unsafe texture, unsafe wlr_texture_update_from_buffer(t, buf, damage) { return unsafe t }
        dropTexture()
        unsafe texture = unsafe wlr_texture_from_buffer(renderer, buf)
        return unsafe texture
    }
}
