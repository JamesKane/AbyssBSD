// SPDX-License-Identifier: BSD-2-Clause
//
// IdleWatch: the compositor's idle notification (PHASE6 S3), `ext-idle-notify-v1`
// (ADR-0004: a standard protocol, offered to every client). The WindowServer
// counts every key, motion and button as activity and, while a visible surface
// inhibits idling (a video, a presentation), tells nobody the session is idle.
// A watch asks to be told when the seat has had no input for `seconds`, and
// again when input returns. It ignores idle inhibitors: the compositor's own
// idle idea is the only one there is.
//
// Written for Otorongo from the protocol.

import Foundation
import CWaylandProtocols

public protocol IdleWatchDelegate: AnyObject {
    /// The seat has been idle for the time asked.
    func idleWatchIdled(_ watch: IdleWatch)
    /// Input arrived after `idleWatchIdled`.
    func idleWatchResumed(_ watch: IdleWatch)
}

@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class IdleWatch {
    private var proxy: OpaquePointer?
    private let display: Display
    public weak var delegate: IdleWatchDelegate?
    public let seconds: UInt32
    public private(set) var isIdle = false

    /// Nil on a connection without the protocol or without a seat, and for a zero time (never).
    public init?(display: Display, seconds: UInt32, delegate: IdleWatchDelegate) {
        guard seconds > 0, seconds <= UInt32.max / 1000, let manager = unsafe display.idleNotifier, let seat = unsafe display.seat,
              let p = unsafe ext_idle_notifier_v1_get_idle_notification(manager, seconds * 1000, seat) else { return nil }
        self.display = display
        self.seconds = seconds
        self.delegate = delegate
        unsafe proxy = unsafe p
        let l = unsafe display.listeners.shared("ext_idle_notification_v1") { () -> ext_idle_notification_v1_listener in
            var l = ext_idle_notification_v1_listener()
            unsafe l.idled = { data, _ in
                guard let data = unsafe data else { return }
                let me = unsafe Unmanaged<IdleWatch>.fromOpaque(data).takeUnretainedValue()
                me.isIdle = true
                me.delegate?.idleWatchIdled(me)
            }
            unsafe l.resumed = { data, _ in
                guard let data = unsafe data else { return }
                let me = unsafe Unmanaged<IdleWatch>.fromOpaque(data).takeUnretainedValue()
                me.isIdle = false
                me.delegate?.idleWatchResumed(me)
            }
            return l
        }
        unsafe wcAttach(p, l, unsafe Unmanaged.passUnretained(self).toOpaque())
        display.requestsQueued()
    }

    deinit {
        if let p = unsafe proxy { unsafe ext_idle_notification_v1_destroy(p) }
    }
}
