// SPDX-License-Identifier: BSD-2-Clause
//
// The display and the scene, as the present loop sees them. From ADE
// (e329b0c2^/381a0bc4, undertow Output.swift), relicensed BSD-2-Clause by
// the owner.
//
// **Every method here must be non-blocking and allocation-free.** They run
// on the present path: a call that can block on a client, take a lock a
// client holds, or allocate is a missed flip waiting to happen (C2).
//
// They are protocols so the frame clock can be driven by a synthetic display
// in a bench and by wlroots for real, and the clock is *generic* over them,
// never existential, so the calls stay statically dispatched.

/// A completed flip: the vblank a submitted frame actually landed on.
package struct Flip: Equatable, Sendable {
    /// The vblank this frame was aimed at (echoed back from `submit`).
    package var target: UInt64
    /// When it actually reached the display.
    package var vblank: UInt64
    /// When the backend finished executing the frame: `done - submit` is the
    /// commit latency the latch margin has to cover.
    package var done: UInt64
    /// It landed later than the vblank it was aimed at.
    package var missed: Bool
    /// It never landed: the backend refused the commit (on DRM, a flip still
    /// pending). It counts as missed, but carries no real vblank, so the
    /// predictor must not learn from it (ADE PHASE4 §5.13).
    package var refused: Bool

    package init(target: UInt64, vblank: UInt64, done: UInt64, missed: Bool, refused: Bool = false) {
        self.target = target; self.vblank = vblank; self.done = done
        self.missed = missed; self.refused = refused
    }
}

/// A display, abstracted.
package protocol Output {
    /// Nominal refresh period in ns: only a seed for the predictor, which
    /// then measures the truth.
    var periodHintNs: UInt64 { get }

    /// Queue a composited frame aiming at vblank `target`, and return at
    /// once. Completion comes back through `pollFlip`, the shape of a DRM
    /// page-flip event.
    mutating func submit(target: UInt64, at now: UInt64)

    /// One completed flip, if any arrived since the last poll; never waits.
    mutating func pollFlip() -> Flip?

    /// Wait until an absolute monotonic deadline. A real backend services
    /// its event loop here. **Declared in the protocol body on purpose:** a
    /// requirement that exists only in an extension is statically dispatched,
    /// so an override would compile and never be called (ADE HANDOFF §2.11).
    mutating func waitUntil(deadlineNs: UInt64)
}

package extension Output {
    mutating func waitUntil(deadlineNs: UInt64) { Mono.sleep(untilNs: deadlineNs) }
}

/// What one frame's composite produced. Recorded, not acted on.
package struct FrameStats: Equatable, Sendable {
    package var surfaces: Int32
    package var damageArea: Int64
    /// The composite was reduced to fit its budget (C4: defined and logged,
    /// never a surprise stall). Nothing degrades yet.
    package var degraded: Bool
    /// The earliest input event this frame is the first to show, or 0. The
    /// frame clock follows it to the flip that showed it: the measurement C6
    /// needs in Phase 4 (input → the vblank that showed its effect).
    package var inputAt: UInt64
    /// The input a watched surface's reply in this frame answers
    /// (`ReplyWatch`), or 0.
    package var replyAt: UInt64
    package var replyKind: ReplyKind
    /// Nothing visible changed since the last frame presented: nothing is
    /// drawn or committed, and the display keeps what it has.
    package var unchanged: Bool

    package init(surfaces: Int32 = 0, damageArea: Int64 = 0, degraded: Bool = false, inputAt: UInt64 = 0,
                 unchanged: Bool = false, replyAt: UInt64 = 0, replyKind: ReplyKind = .menu) {
        self.surfaces = surfaces; self.damageArea = damageArea; self.degraded = degraded
        self.inputAt = inputAt; self.unchanged = unchanged; self.replyAt = replyAt
        self.replyKind = replyKind
    }
}

/// The scene, as the present loop sees it: one call, bounded work.
package protocol FrameSink {
    /// Latch what clients have already committed and composite it. Never asks
    /// a client for anything, which is why a client cannot stall it (C2).
    mutating func latchAndComposite(now: UInt64, target: UInt64) -> FrameStats
}

/// The display's refresh rate in whole Hz, from wlroots' millihertz, rounded
/// (59.94 Hz is a 60 Hz display). Zero or less means the output has no mode,
/// and the caller's own default stands (ADE HANDOFF §2.48: the display's
/// figures are the truth, not our flags).
package func displayHz(refreshMilliHz: Int32, fallback: UInt64) -> UInt64 {
    guard refreshMilliHz > 0 else { return fallback }
    return UInt64((Int64(refreshMilliHz) + 500) / 1000)
}

/// Zero frames means "until stopped": a session, not a bench.
package func runIsUnbounded(frames: Int) -> Bool { frames == 0 }

/// How many frames of history a run keeps: all of a bounded run, and ten
/// seconds at 240 Hz of an unbounded one, which must not grow for ever.
package func recorderCapacity(frames: Int) -> Int {
    runIsUnbounded(frames: frames) ? 2400 : max(frames, 1)
}
