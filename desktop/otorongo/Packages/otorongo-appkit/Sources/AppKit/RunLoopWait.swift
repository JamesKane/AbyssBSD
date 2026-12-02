// SPDX-License-Identifier: BSD-2-Clause
//
// How AppKit waits for the next thing to do.
//
// On Linux this is Foundation's `run(mode:before:)`. On FreeBSD it can't be:
// with this toolchain (swift6 6.4.0) a run loop that is waiting asks the
// kernel to wait for no time at all, over and over, so every application that
// is doing nothing used a whole processor, and what other threads handed the
// loop could wait tens of milliseconds (PHASE4 §11). There AppKit waits in
// poll(2) itself and gives the run loop only non-blocking passes:
// `limitDate(forMode:)`, which runs what is due and drains the main queue.
//
// It waits on the window system's descriptor and reads it when there is
// something, so input is handled at once. It waits never longer than 10 ms, which is the most anything else handed to the loop
// (another thread's timer, a main-queue block) can be late. A hundred wakes a
// second cost next to nothing.
//
// A pending libdispatch timer (`asyncAfter`, a timer source) still keeps a
// processor busy on FreeBSD until it fires, whoever waits: libdispatch arms
// the kernel's absolute timer with uptime, which the kernel reads as the time
// of day. Foundation's `Timer` is not affected by this.

import Foundation
#if canImport(Glibc)
import Glibc
#endif

extension NSApplication {
    /// Whether AppKit does the waiting itself. `OTO_APPKIT_OWN_WAIT=1` makes
    /// it so elsewhere, for tests.
    static let _ownsWaiting: Bool = {
        #if os(FreeBSD)
        return true
        #else
        return ProcessInfo.processInfo.environment["OTO_APPKIT_OWN_WAIT"] == "1"
        #endif
    }()

    /// The longest one wait lasts when AppKit does the waiting.
    static let _longestWait = 0.010

    /// Do what there is to do, waiting for it if there is nothing yet, and
    /// come back by `limit` at the latest. Callers loop.
    func _turnLoop(mode: RunLoop.Mode = .default, before limit: Date) {
        // Whoever turns it runs the main actor now.
        DistributedNotificationCenter._deliverOnThisThread()
        guard Self._ownsWaiting else {
            _ = RunLoop.current.run(mode: mode, before: limit)
            return
        }
        _waitInPoll(mode: mode, before: limit)
    }

    func _waitInPoll(mode: RunLoop.Mode = .default, before limit: Date) {
        let next = RunLoop.current.limitDate(forMode: mode)
        let now = Date()
        var wait = min(Self._longestWait, limit.timeIntervalSince(now))
        if let next { wait = min(wait, next.timeIntervalSince(now)) }
        var descriptors = _waitDescriptors.map { pollfd(fd: $0, events: Int16(POLLIN), revents: 0) }
        let milliseconds = Int32(max(0, (wait * 1000).rounded(.up)))
        let ready = unsafe poll(&descriptors, nfds_t(descriptors.count), milliseconds)
        // Read it here. The connection's own read source is not to be relied
        // on there: with data waiting it has been seen not to fire until more
        // came, over a second later, while this loop found the descriptor
        // readable every time round (a paste from this app gave GTK nothing).
        if ready > 0 { _readWindowInput() }
        // Readable twice running, input coming fast or not taken: don't turn
        // faster than this.
        if ready > 0 {
            if _lastWaitWasReady { usleep(200) }
            _lastWaitWasReady = true
        } else {
            _lastWaitWasReady = false
        }
        _ = RunLoop.current.limitDate(forMode: mode)
    }
}
