// SPDX-License-Identifier: BSD-2-Clause
//
// The hook before the main run loop sleeps (P3.1's run-loop finding).
//
// A request made outside a Wayland event handler (a timer that commits a
// frame, a menu command that sets the clipboard) sits in libwayland's buffer
// until something flushes it, and an event read by a nested round trip sits
// in the queue until something dispatches it, because the descriptor won't
// become readable again for it. Cocoa's answer is an observer that runs
// before the loop sleeps: dispatch what is queued and flush, once per turn.
// swift-corelibs-foundation's CoreFoundation has CFRunLoopObserver, so the
// same answer works here; `Display.requestsQueued` falls back to a
// coalesced main-queue flush if it ever doesn't.

import Foundation
#if canImport(CoreFoundation)
import CoreFoundation
#endif

extension Display {
    /// An observer on the main run loop that runs `body` before each sleep,
    /// in every common mode; nil when this Foundation has none.
    static func makeBeforeWaitingObserver(_ body: @escaping () -> Void) -> AnyObject? {
        #if canImport(CoreFoundation)
        let activities = CFOptionFlags(CFRunLoopActivity.beforeWaiting.rawValue)
        guard let obs = CFRunLoopObserverCreateWithHandler(kCFAllocatorDefault, activities, true, 0, { _, _ in body() })
        else { return nil }
        CFRunLoopAddObserver(CFRunLoopGetMain(), obs, kCFRunLoopCommonModes)
        return obs
        #else
        return nil
        #endif
    }

    static func removeObserver(_ observer: AnyObject) {
        #if canImport(CoreFoundation)
        // `as!` doesn't bridge CF types back on Linux; this object is the one
        // `makeBeforeWaitingObserver` made.
        CFRunLoopObserverInvalidate(unsafe unsafeBitCast(observer, to: CFRunLoopObserver.self))
        #endif
    }
}
