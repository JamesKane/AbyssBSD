// SPDX-License-Identifier: BSD-2-Clause
//
// The flight recorder. From ADE (e329b0c2^/381a0bc4, undertow
// FlightRecorder.swift), relicensed BSD-2-Clause by the owner.
//
// The meter the frame-contract benches assert against: cheap enough to leave
// on always. One writer (the present loop), readers later. Records are plain
// data in a preallocated ring, so recording a frame is a few stores and a
// release: no allocation, no lock, nothing a client can influence.

import Synchronization

/// One frame, as it happened. Plain data, fixed size, no references.
package struct FrameRecord: Equatable, Sendable {
    package var seq: UInt64 = 0
    /// The vblank this frame aimed at, and when it actually landed.
    package var predictedVblank: UInt64 = 0
    package var actualVblank: UInt64 = 0
    /// When the loop woke and latched, when the composite finished, and when
    /// the frame was handed to the display.
    package var latch: UInt64 = 0
    package var compositeEnd: UInt64 = 0
    package var submit: UInt64 = 0
    /// The margin the loop woke by, and what the composite cost: `cost >
    /// margin` is the shape of a frame about to be late.
    package var marginNs: UInt64 = 0
    package var costNs: UInt64 = 0
    /// How late the OS woke the loop past its deadline. Under load this is
    /// where dispatching hostile clients' traffic shows up.
    package var wakeLateNs: UInt64 = 0
    package var damageArea: Int64 = 0
    package var surfaces: Int32 = 0
    package var missed: Bool = false
    package var degraded: Bool = false
    /// Nothing changed, so nothing was drawn or sent to the display.
    package var idle: Bool = false
    /// The earliest input event this frame was the first to show, or 0.
    package var inputAt: UInt64 = 0

    package init() {}
}

/// A fixed-capacity ring of frame records. A class, because the loop and a
/// reader share one; recording touches only preallocated storage, so the
/// record path has no allocation and no reference counting.
@safe // owns its two buffers, sized at init and freed in deinit; every index is masked or checked before use
package final class FlightRecorder {
    package let capacity: Int
    private let slots: UnsafeMutableBufferPointer<FrameRecord>
    /// Frames ever recorded, published with release ordering *after* the slot
    /// is written, so a reader that acquires the count sees only whole slots.
    private let published = Atomic<UInt64>(0)
    /// Scratch for percentile queries, preallocated so reading cannot
    /// allocate either.
    private let scratch: UnsafeMutableBufferPointer<UInt64>

    package init(capacity: Int = 4096) {
        precondition(capacity > 0)
        self.capacity = capacity
        unsafe slots = .allocate(capacity: capacity)
        unsafe slots.initialize(repeating: FrameRecord())
        unsafe scratch = .allocate(capacity: capacity)
        unsafe scratch.initialize(repeating: 0)
    }

    deinit {
        unsafe slots.deallocate()
        unsafe scratch.deallocate()
    }

    /// Record one frame: allocation-free, lock-free, wait-free. When the ring
    /// wraps it overwrites the oldest; it never grows, blocks or drops.
    @inline(__always)
    package func record(_ r: FrameRecord) {
        let n = published.load(ordering: .relaxed)
        unsafe slots[Int(n % UInt64(capacity))] = r
        published.store(n &+ 1, ordering: .releasing)
    }

    /// Frames recorded in total (may exceed `capacity`).
    package var count: UInt64 { published.load(ordering: .acquiring) }

    /// Frames recorded since `start` (an earlier `count`) that are still in
    /// the ring, and how many of them missed.
    package func since(_ start: UInt64) -> (frames: Int, missed: Int) {
        let end = count
        let first = max(start, end > UInt64(capacity) ? end - UInt64(capacity) : 0)
        guard end > first else { return (0, 0) }
        var missed = 0
        for n in first..<end where unsafe slots[Int(n % UInt64(capacity))].missed { missed += 1 }
        return (Int(end - first), missed)
    }

    /// Frames still in the ring.
    package var retained: Int { Int(min(count, UInt64(capacity))) }

    /// The i-th retained record, oldest first.
    package func retainedRecord(_ i: Int) -> FrameRecord {
        let n = count
        let first = n > UInt64(capacity) ? n &- UInt64(capacity) : 0
        return unsafe slots[Int((first &+ UInt64(i)) % UInt64(capacity))]
    }

    // MARK: - Queries (off the present path)

    package var missedCount: Int {
        var m = 0
        for i in 0..<retained where retainedRecord(i).missed { m += 1 }
        return m
    }

    package var degradedCount: Int {
        var d = 0
        for i in 0..<retained where retainedRecord(i).degraded { d += 1 }
        return d
    }

    /// The p-th percentile (0…100) of composite cost, in ns. The contract is
    /// stated in percentiles, never the maximum: one outlier proves nothing.
    package func costPercentileNs(_ p: Double) -> UInt64 {
        percentile(p) { $0.costNs }
    }

    /// The p-th percentile of any UInt64 field.
    package func percentile(_ p: Double, _ field: (FrameRecord) -> UInt64) -> UInt64 {
        let n = retained
        guard n > 0 else { return 0 }
        for i in 0..<n { unsafe scratch[i] = field(retainedRecord(i)) }
        var view = unsafe UnsafeMutableBufferPointer(rebasing: scratch[0..<n])
        unsafe view.sort()
        let rank = max(0.0, min(100.0, p)) / 100.0 * Double(n - 1)
        return unsafe view[Int(rank.rounded())]
    }
}
