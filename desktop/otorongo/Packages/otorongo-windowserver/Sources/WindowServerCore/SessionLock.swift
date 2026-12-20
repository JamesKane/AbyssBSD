// SPDX-License-Identifier: BSD-2-Clause
//
// ext-session-lock-v1 (PHASE2 P2.7): the security boundary of the session.
// From the moment a lock client locks until it unlocks, nothing of the
// desktop is shown and nothing of it is reachable: each display shows the
// lock client's surface for it, or the lock colour, and the pointer and the
// keys go to lock surfaces alone. Offered only on the privileged socket.
//
// From ADE (e329b0c2^/381a0bc4, undertow SessionLock.swift), relicensed
// BSD-2-Clause by the owner. The rules, each with a test:
//
//   - one lock at a time: a second client is told `finished`;
//   - a lock client that dies without unlocking leaves the session locked
//     ("abandoned"), and a new lock client may take over;
//   - `locked` is said after a frame has been drawn under the lock;
//   - while locked, popup and move grabs are broken and focus does not move
//     (ADE HANDOFF §2.101–§2.106).

import CWlroots

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
final class LockSurfaceEntry {
    let lockSurface: UnsafeMutablePointer<wlr_session_lock_surface_v1>
    var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    weak var owner: SessionLock?
    var node: StageNode?
    /// The display it covers, by name, read once: wlroots destroys a lock
    /// surface when its output goes (a VT switch destroys every DRM output),
    /// and its `output` field is not to be read after that.
    let outputName: String
    init(_ s: UnsafeMutablePointer<wlr_session_lock_surface_v1>) {
        unsafe lockSurface = unsafe s
        outputName = unsafe s.pointee.output.map { unsafe String(cString: $0.pointee.name) } ?? ""
    }
    deinit { for unsafe l in unsafe listeners { unsafe tw_listener_free(l) } }

    var surface: UnsafeMutablePointer<wlr_surface> { unsafe lockSurface.pointee.surface }
}

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class SessionLock {
    private unowned let compositor: Compositor
    private var managerListener: UnsafeMutablePointer<tw_listener>?
    package let global: OpaquePointer?
    private var lock: UnsafeMutablePointer<wlr_session_lock_v1>?
    private var lockListeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    private(set) var surfaces: [LockSurfaceEntry] = []
    private var lockedOwed = false

    /// Locked: held, or abandoned by a client that died.
    package private(set) var locked = false
    package var abandoned: Bool { unsafe locked && lock == nil }
    package private(set) var locks = 0, unlocks = 0, refused = 0, abandonments = 0

    init?(compositor: Compositor) {
        guard let m = unsafe wlr_session_lock_manager_v1_create(compositor.session.display) else { return nil }
        self.compositor = compositor
        unsafe global = unsafe m.pointee.global
        unsafe managerListener = unsafe tw_listen(&m.pointee.events.new_lock, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<SessionLock>.fromOpaque(ctx).takeUnretainedValue()
                .newLock(data.assumingMemoryBound(to: wlr_session_lock_v1.self))
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
    }

    deinit {
        unsafe tw_listener_free(managerListener)
        for unsafe l in unsafe lockListeners { unsafe tw_listener_free(l) }
    }

    private func newLock(_ l: UnsafeMutablePointer<wlr_session_lock_v1>) {
        guard unsafe lock == nil else {
            refused += 1
            ServerLog.say("session lock refused: another client holds the lock")
            unsafe wlr_session_lock_v1_destroy(l)
            return
        }
        let takeover = abandoned
        unsafe lock = unsafe l
        locked = true
        locks += 1
        lockedOwed = true
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe lockListeners.append(tw_listen(&l.pointee.events.new_surface, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<SessionLock>.fromOpaque(ctx).takeUnretainedValue()
                .newSurface(data.assumingMemoryBound(to: wlr_session_lock_surface_v1.self))
        }, unsafe me))
        unsafe lockListeners.append(tw_listen(&l.pointee.events.unlock, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<SessionLock>.fromOpaque(ctx).takeUnretainedValue().unlocked()
        }, unsafe me))
        unsafe lockListeners.append(tw_listen(&l.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<SessionLock>.fromOpaque(ctx).takeUnretainedValue().lockGone()
        }, unsafe me))
        ServerLog.say(takeover ? "session locked again, taking over an abandoned lock" : "session locked")
        compositor.sessionLocked()
    }

    private func newSurface(_ s: UnsafeMutablePointer<wlr_session_lock_surface_v1>) {
        let e = unsafe LockSurfaceEntry(s)
        e.owner = self
        let ctx = unsafe Unmanaged.passUnretained(e).toOpaque()
        unsafe e.listeners.append(tw_listen(&s.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe Unmanaged<LockSurfaceEntry>.fromOpaque(ctx).takeUnretainedValue()
            e.owner?.surfaceGone(e)
        }, unsafe ctx))
        unsafe e.listeners.append(tw_listen(&s.pointee.surface.pointee.events.commit, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe Unmanaged<LockSurfaceEntry>.fromOpaque(ctx).takeUnretainedValue()
            e.owner?.committed(e)
        }, unsafe ctx))
        surfaces.append(e)
        let box = compositor.layout.displays.first { $0.name == e.outputName }
        _ = unsafe wlr_session_lock_surface_v1_configure(s, UInt32(box?.width ?? 0), UInt32(box?.height ?? 0))
    }

    private func committed(_ e: LockSurfaceEntry) {
        guard unsafe wlr_surface_has_buffer(e.surface) else { return }
        if e.node == nil, let d = compositor.layout.displays.first(where: { $0.name == e.outputName }) {
            e.node = unsafe compositor.stage.add(.surface(e.surface), band: .lock, x: d.x, y: d.y)
        }
        unsafe compositor.seat?.lockSurfaceCommitted(e.surface)
    }

    private func surfaceGone(_ e: LockSurfaceEntry) {
        if let n = e.node { compositor.stage.remove(n) }
        e.node = nil
        // Off its signals during the emit (§2.82): dropping the entry frees them.
        surfaces.removeAll { $0 === e }
    }

    private func unlocked() {
        locked = false
        unlocks += 1
        unsafe lock = nil
        for e in surfaces { if let n = e.node { compositor.stage.remove(n) }; e.node = nil }
        surfaces.removeAll()
        ServerLog.say("session unlocked")
        compositor.sessionUnlocked()
    }

    /// The lock object went: after `unlock` that is the end of it; without,
    /// the client died holding the lock and the session stays locked.
    private func lockGone() {
        for unsafe l in unsafe lockListeners { unsafe tw_listener_free(l) }
        unsafe lockListeners = unsafe []
        guard unsafe lock != nil else { return }
        unsafe lock = nil
        lockedOwed = false
        abandonments += 1
        ServerLog.say("the lock client went without unlocking: the session stays locked")
    }

    /// After a frame has been drawn under the lock: say so to its client.
    func frameDrawn() {
        guard lockedOwed, let l = unsafe lock else { return }
        lockedOwed = false
        unsafe wlr_session_lock_v1_send_locked(l)
    }

    /// The lock surface under a layout point, in its own coordinates.
    func surface(at x: Double, _ y: Double) -> (UnsafeMutablePointer<wlr_surface>, Double, Double)? {
        for e in surfaces where unsafe wlr_surface_has_buffer(e.surface) {
            guard let d = compositor.layout.displays.first(where: { $0.name == e.outputName }) else { continue }
            let lx = x - Double(d.x), ly = y - Double(d.y)
            if lx >= 0, ly >= 0, lx < Double(d.width), ly < Double(d.height),
               let leaf = unsafe Seat.leaf(of: e.surface, lx, ly) {
                return unsafe (leaf.surface, leaf.x, leaf.y)
            }
        }
        return nil
    }

    /// A lock surface with a buffer, for the keyboard.
    var firstMapped: UnsafeMutablePointer<wlr_surface>? {
        unsafe surfaces.first { unsafe wlr_surface_has_buffer($0.surface) }?.surface
    }

    /// Frame callbacks for every lock surface: they need the clock too
    /// (ADE §2.102).
    func frameDone(_ now: UnsafeMutablePointer<timespec>) {
        for e in surfaces { unsafe Compositor.frameDone(tree: e.surface, now) }
    }
}
