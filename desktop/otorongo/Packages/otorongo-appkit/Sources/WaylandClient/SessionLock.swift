// SPDX-License-Identifier: BSD-2-Clause
//
// SessionLock: the screen lock's client side (PHASE6 S3), `ext-session-lock-v1`
// (ADR-0004: a standard protocol). The compositor offers it on the
// privileged connection only. A lock covers every output with a `LockWindow`;
// while it stands the compositor shows nothing else and sends keys to these
// surfaces alone.
//
// The order the protocol asks for: `lock`, wait for `locked` (or `finished`,
// a refusal: someone else holds a lock), make a surface for each output, and
// at the end `unlock_and_destroy`. A client that dies without unlocking
// leaves the session locked, on purpose.
//
// Written for Otorongo from the protocol, on `Surface` as `LayerWindow` is.

import Foundation
import CWaylandProtocols

public protocol SessionLockDelegate: AnyObject {
    /// The compositor covers the screen with its own lock colour; surfaces may now be shown.
    func lockEngaged(_ lock: SessionLock)
    /// The lock was refused, or the compositor ended it.
    func lockFinished(_ lock: SessionLock)
}

@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class SessionLock {
    private var proxy: OpaquePointer?
    private let display: Display
    public weak var delegate: SessionLockDelegate?
    public private(set) var isLocked = false
    public private(set) var isFinished = false

    /// Nil on a connection without the protocol (an ordinary client's).
    public init?(display: Display, delegate: SessionLockDelegate) {
        guard let manager = unsafe display.sessionLockManager,
              let lock = unsafe ext_session_lock_manager_v1_lock(manager) else { return nil }
        self.display = display
        self.delegate = delegate
        unsafe proxy = unsafe lock
        let l = unsafe display.listeners.shared("ext_session_lock_v1") { () -> ext_session_lock_v1_listener in
            var l = ext_session_lock_v1_listener()
            unsafe l.locked = { data, _ in
                guard let data = unsafe data else { return }
                let me = unsafe Unmanaged<SessionLock>.fromOpaque(data).takeUnretainedValue()
                me.isLocked = true
                me.delegate?.lockEngaged(me)
            }
            unsafe l.finished = { data, _ in
                guard let data = unsafe data else { return }
                let me = unsafe Unmanaged<SessionLock>.fromOpaque(data).takeUnretainedValue()
                me.isFinished = true
                me.delegate?.lockFinished(me)
            }
            return l
        }
        unsafe wcAttach(lock, l, unsafe Unmanaged.passUnretained(self).toOpaque())
        display.requestsQueued()
    }

    /// One lock surface for each output there is now.
    public func coverOutputs(delegate: LockWindowDelegate) -> [LockWindow] {
        guard let proxy = unsafe proxy else { return [] }
        return unsafe display.outputProxies.compactMap { unsafe LockWindow(display: display, lock: proxy, output: $0, delegate: delegate) }
    }

    /// Let the session back in. Only after the person has proved who they are.
    public func unlock() {
        guard let p = unsafe proxy, isLocked else { return }
        unsafe ext_session_lock_v1_unlock_and_destroy(p)
        unsafe proxy = nil
        display.flush()
    }

    /// Destroy the lock object after `finished` (the lock never took).
    public func destroyFinished() {
        guard let p = unsafe proxy, isFinished else { return }
        unsafe ext_session_lock_v1_destroy(p)
        unsafe proxy = nil
        display.flush()
    }
}

public protocol LockWindowDelegate: AnyObject {
    func render(_ window: LockWindow, into buffer: PixelBuffer)
    func lockWindowConfigured(_ window: LockWindow)
    func keyEvent(_ window: LockWindow, _ event: KeyEvent)
}

@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class LockWindow: Surface, KeyboardOwner {
    private var lockSurface: OpaquePointer!
    public weak var delegate: LockWindowDelegate?
    public var size: (width: Int32, height: Int32) { (logicalWidth, logicalHeight) }

    init?(display: Display, lock: OpaquePointer, output: OpaquePointer, delegate: LockWindowDelegate) {
        self.delegate = delegate
        super.init(display: display, width: 1, height: 1)
        guard let ls = unsafe ext_session_lock_v1_get_lock_surface(lock, surface, output) else {
            teardownSurface()
            unsafe wl_surface_destroy(surface)
            return nil
        }
        unsafe lockSurface = unsafe ls
        let l = unsafe display.listeners.shared("ext_session_lock_surface_v1") { () -> ext_session_lock_surface_v1_listener in
            var l = ext_session_lock_surface_v1_listener()
            unsafe l.configure = { data, _, serial, width, height in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<LockWindow>.fromOpaque(data).takeUnretainedValue()
                    .configured(serial: serial, width: Int32(bitPattern: width), height: Int32(bitPattern: height))
            }
            return l
        }
        unsafe wcAttach(ls, l, unsafe Unmanaged.passUnretained(self).toOpaque())
        display.register(self)
        // No commit yet: a lock surface's first commit must carry a buffer (the protocol's rule), so it waits for configure.
        display.requestsQueued()
    }

    deinit { close() }

    private func configured(serial: UInt32, width: Int32, height: Int32) {
        if width > 0, height > 0, width != logicalWidth || height != logicalHeight || buffers.isEmpty {
            logicalWidth = width
            logicalHeight = height
            allocateBuffers()
        }
        unsafe ext_session_lock_surface_v1_ack_configure(lockSurface, serial)
        delegate?.lockWindowConfigured(self)
        needsRedraw = true
        if !framePending { renderAndCommit() }
    }

    override func draw(into buffer: PixelBuffer) { delegate?.render(self, into: buffer) }
    func keyEvent(_ event: KeyEvent) { delegate?.keyEvent(self, event) }
    func keyboardFocusChanged(_ focused: Bool) {}
    func keyboardModifiersChanged(_ modifiers: KeyModifiers) {}

    public func close() {
        guard !tornDown else { return }
        tornDown = true
        display.unregister(self)
        teardownSurface()
        if let ls = unsafe lockSurface { unsafe ext_session_lock_surface_v1_destroy(ls) }
        unsafe wl_surface_destroy(surface)
        display.flush()
    }
}
