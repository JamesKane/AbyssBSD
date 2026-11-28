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
