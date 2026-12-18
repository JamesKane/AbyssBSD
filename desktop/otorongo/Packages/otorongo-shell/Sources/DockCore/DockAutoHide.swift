// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock's auto-hide (PHASE6 §10, PHASE7 S7). With Turn Hiding On the Dock slides off the edge it
// stands on; the pointer going to that edge slides it back; the pointer leaving it, after a short
// while, slides it away again. The Dock stays over the windows when it is out (it holds no exclusive
// zone while hiding is on, so windows have the whole screen).
//
// This is only the arithmetic and the little state machine, with no clock of its own: every call is given
// the time, so the tests drive it with numbers and nothing sleeps.

import Foundation

package struct DockAutoHide: Equatable, Sendable {
    /// How long the pointer is off the Dock before it goes away.
    package static let hideDelay: TimeInterval = 0.4
    /// How long the slide takes (the same as the minimise effect: a quarter of a second).
    package static let duration: TimeInterval = 0.25
    /// The depth, in points, of the strip at the display's edge that takes the pointer while the Dock is out of sight.
    package static let triggerDepth: CGFloat = 2

    /// Whether hiding is on at all.
    package private(set) var enabled = false
    /// The reduce-effects flag: no slide, the Dock is in or out at once.
    package var reduce = false
    /// Where the slide is going: 1 out of sight, 0 in view.
    private var target: CGFloat = 0
    private var from: CGFloat = 0
    private var began: TimeInterval = 0
    /// When the Dock is to start going, if the pointer left it.
    private var hideAt: TimeInterval?

    package init() {}

    /// How far out of sight the Dock is: 0 in view, 1 gone.
    package func slide(at now: TimeInterval) -> CGFloat {
        guard from != target else { return target }
        let t = min(max((now - began) / Self.duration, 0), 1)
        let eased = t * t * (3 - 2 * t)
        return from + (target - from) * CGFloat(eased)
    }

    /// Out of sight and not on its way back: only the strip at the edge takes the pointer.
    package func isStrip(at now: TimeInterval) -> Bool { enabled && target >= 1 && slide(at: now) >= 1 }

    /// Out of sight: nothing of it shows, and only the strip at the edge takes the pointer.
    package func isHidden(at now: TimeInterval) -> Bool { enabled && slide(at: now) >= 1 }

    /// Turn hiding on (it starts out of sight) or off (it is in view at once).
    package mutating func setEnabled(_ on: Bool, at now: TimeInterval) {
        guard on != enabled else { return }
        enabled = on
        hideAt = nil
        from = on ? 1 : 0
        target = from
        began = now
    }

    private mutating func go(to end: CGFloat, at now: TimeInterval) {
        let here = slide(at: now)
        guard end != target || here != end else { return }
        if reduce { from = end; target = end; return }
        from = here
        target = end
        began = now
    }

    package mutating func pointerEntered(at now: TimeInterval) {
        guard enabled else { return }
        hideAt = nil
        go(to: 0, at: now)
    }

    package mutating func pointerLeft(at now: TimeInterval) {
        guard enabled else { return }
        hideAt = now + (reduce ? 0 : Self.hideDelay)
    }

    /// Time has passed. True when what is shown may have changed.
    @discardableResult
    package mutating func tick(at now: TimeInterval) -> Bool {
        var changed = false
        if let at = hideAt, now >= at {
            hideAt = nil
            go(to: 1, at: now)
            changed = true
        }
        if from != target {
            changed = true
            // Arrived: it is at rest.
            if now - began >= Self.duration { from = target }
        }
        return changed
    }

    /// How long until the next thing happens, nil when nothing will: a frame of the slide, or the hide.
    package func wake(at now: TimeInterval) -> TimeInterval? {
        if from != target { return 1.0 / 60 }
        return hideAt.map { max(0, $0 - now) }
    }
}
