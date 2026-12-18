// SPDX-License-Identifier: BSD-2-Clause
//
// Input → display latency, the measurement behind C6 ("any shell response
// the user waits on shows within 2 frames"). From ADE (e329b0c2^/381a0bc4,
// undertow SwitchLatency.swift, which measured island switches), relicensed
// BSD-2-Clause by the owner, and generalised to any input event.
//
// **Measured to the display, not to the latch.** A sample runs from the
// input event to the vblank of the first frame that drew its effect, taken
// from the flip's own timestamp. A refused frame does not count as shown:
// the stamp moves to the next one, so a lost frame costs what it costs the
// eye. C6 itself is asserted in Phase 4, when there is a shell to measure.

import CWlroots

/// What an input's reply is, for C6: each is timed apart.
package enum ReplyKind: UInt8, Sendable {
    /// A menu's first content.
    case menu
    /// The application switcher's answer to ⌘-Tab.
    case switching
    /// The Dock's answer to the pointer moving over it (magnification).
    case pointer
}

/// One input on its way to the display: the frame carrying it, until that
/// frame's flip says it was shown. One at a time: a second input before the
/// first is shown rides the later frame and is measured from the earlier,
/// which a person has waited on longest.
package struct InputInFlight: Sendable {
    private var at: UInt64 = 0
    private var target: UInt64 = 0
    /// The frame carrying it was refused: the next one carries it.
    private var carry = false
    /// What the input in flight is waiting for (a reply's; the earliest's).
    package private(set) var kind = ReplyKind.menu

    /// A frame for `frameTarget` is about to be submitted; `stamp` is the
    /// input it is the first to show, or 0.
    package mutating func submit(stamp: UInt64, kind stampKind: ReplyKind = .menu, target frameTarget: UInt64) {
        if stamp != 0 {
            if at == 0 { at = stamp; kind = stampKind }
            target = frameTarget
            carry = false
        } else if carry {
            target = frameTarget
            carry = false
        }
    }

    /// A flip came back. The input's time when this flip showed it, else nil.
    package mutating func shown(by flip: Flip) -> UInt64? {
        guard at != 0, flip.target == target else { return nil }
        if flip.refused { carry = true; return nil }
        defer { at = 0 }
        return at
    }
}

/// An input waiting for a particular surface to answer it (C6): the menu a
/// click opens, the Dock under a moving pointer. `inputLatency` can't measure
/// that, since the next frame may show only the pointer, or nothing. Every
/// scene shares the stage's one watch; the first to draw the reply on its
/// display takes it. Whether the surface is hidden behind others on that
/// display isn't considered.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class ReplyWatch {
    private var surface: UnsafeMutablePointer<wlr_surface>?
    /// The surface has committed new content since the watch was armed.
    private var replied = false
    private var inputAt: UInt64 = 0
    /// What the watch waits for, or last waited for.
    package private(set) var kind = ReplyKind.menu

    package init() {}

    package var isArmed: Bool { unsafe surface != nil }

    /// Wait for `surface` to commit new content, answering the input at
    /// `inputAt`. Replaces any earlier wait. Whoever arms it also reports
    /// the surface's commits and its end (`Stage` does).
    package func arm(_ surface: UnsafeMutablePointer<wlr_surface>, kind: ReplyKind = .menu, inputAt: UInt64) {
        unsafe self.surface = unsafe surface; self.kind = kind; self.inputAt = inputAt; replied = false
    }

    /// Whether the pointer's motion at `now` may start a wait. Motion comes
    /// far faster than replies, so the first one unanswered keeps its time (a
    /// later one's would flatter a slow reply), and motion takes no wait from
    /// a key or a press. A wait for the pointer a second old will not be
    /// answered: the pointer moved without changing anything.
    package func mayAwaitPointer(now: UInt64) -> Bool {
        !isArmed || (kind == .pointer && now &- inputAt > 1_000_000_000)
    }

    package func disarm() { unsafe surface = nil }

    /// The watched surface committed. Only a commit that attaches a buffer
    /// can show anything new: clients also commit bare, to ask for a frame
    /// callback, which must not pass for a reply.
    func committed(newContent: Bool) { if newContent { replied = true } }

    /// A scene is drawing `s`: the input's time if that shows the reply,
    /// which ends the wait; else 0. Allocation-free.
    @inline(__always)
    func take(_ s: UnsafeMutablePointer<wlr_surface>) -> UInt64 {
        guard replied, unsafe s == surface else { return 0 }
        unsafe surface = nil
        return inputAt
    }
}

/// The samples, in a fixed ring: the present path never allocates.
package struct InputLatencies: Sendable {
    package static let capacity = 512
    private var frames = [UInt8](repeating: 0, count: InputLatencies.capacity)
    private var nanos = [UInt64](repeating: 0, count: InputLatencies.capacity)
    /// Samples ever recorded (the ring keeps the last `capacity`).
    package private(set) var count = 0

    package init() {}

    /// Frame periods from input to the vblank that showed it, rounded up, and
    /// at least 1: a frame cannot show what arrived after it latched, and a
    /// headless output's grid can put its "vblank" a hair before the input.
    package static func frames(inputAt: UInt64, shownAt: UInt64, periodNs: UInt64) -> Int {
        guard periodNs > 0, shownAt > inputAt else { return 1 }
        return max(1, Int((shownAt - inputAt + periodNs - 1) / periodNs))
    }

    package mutating func record(inputAt: UInt64, shownAt: UInt64, periodNs: UInt64) {
        let i = count % InputLatencies.capacity
        frames[i] = UInt8(min(InputLatencies.frames(inputAt: inputAt, shownAt: shownAt, periodNs: periodNs), 255))
        nanos[i] = shownAt > inputAt ? shownAt - inputAt : 0
        count &+= 1
    }

    package var retained: Int { min(count, InputLatencies.capacity) }

    /// The i-th retained sample, oldest first.
    package func sample(_ i: Int) -> (frames: Int, ns: UInt64) {
        let start = count > InputLatencies.capacity ? count % InputLatencies.capacity : 0
        let j = (start + i) % InputLatencies.capacity
        return (Int(frames[j]), nanos[j])
    }

    /// Nearest-rank percentile of the frame counts (0 with no samples). Off
    /// the present path.
    package func framesPercentile(_ p: Int) -> Int {
        let n = retained
        guard n > 0 else { return 0 }
        let sorted = (0..<n).map { sample($0).frames }.sorted()
        let rank = max(1, (p * n + 99) / 100)
        return sorted[min(rank, n) - 1]
    }
}
