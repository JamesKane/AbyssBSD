// SPDX-License-Identifier: BSD-2-Clause
//
// A synthetic display and a synthetic scene. From ADE (e329b0c2^/381a0bc4,
// undertow Synthetic.swift), relicensed BSD-2-Clause by the owner.
//
// The frame clock has to be provable without a compositor, so it gets a
// display made of arithmetic. Not a mock that agrees: it models the two
// things about a real display the scheduler must cope with. Flips complete
// asynchronously, and a frame submitted after its target lands on a later
// vblank of the display's own grid.

/// A fixed-rate display, in software.
package struct SyntheticOutput: Output {
    package let periodNs: UInt64
    /// How long the "backend" takes to execute a submitted frame.
    package let commitLatencyNs: UInt64

    /// Flips submitted and not yet collected: a fixed inline ring, because an
    /// `Array`'s append and removeFirst allocate on the present path (the
    /// first thing ADE's allocation bench caught). A real display also has a
    /// bounded number of frames in flight.
    private var ring = InlineArray<4, Flip>(repeating: Flip(target: 0, vblank: 0, done: 0, missed: false))
    private var head = 0, tail = 0, used = 0

    /// The display's own vblank grid, `epoch + k * period`, fixed at the first
    /// submit and independent of anything the compositor predicts. A display
    /// that landed frames on the targets it was given would let the predictor
    /// observe its own guesses, and a bench would pass however wrong they were.
    private var epoch: UInt64 = 0

    package init(periodNs: UInt64, commitLatencyNs: UInt64 = 200_000) {
        self.periodNs = periodNs
        self.commitLatencyNs = commitLatencyNs
    }

    package var periodHintNs: UInt64 { periodNs }

    package mutating func submit(target: UInt64, at now: UInt64) {
        if epoch == 0 { epoch = now }
        let ready = now &+ commitLatencyNs
        // The first vblank of the display's own grid at or after it is ready.
        let k = (Mono.since(epoch, ready) &+ periodNs &- 1) / periodNs
        let vblank = epoch &+ k &* periodNs
        // A full ring drops the frame rather than growing; a queue that could
        // grow would hide the pile-up the contract is about.
        guard used < ring.count else { return }
        ring[tail] = Flip(target: target, vblank: vblank, done: ready, missed: vblank > target)
        tail = (tail &+ 1) % ring.count
        used &+= 1
    }

    /// A flip is visible only once its vblank has passed, as from a DRM
    /// event descriptor.
    package mutating func pollFlip() -> Flip? {
        guard used > 0, Mono.now() >= ring[head].vblank else { return nil }
        return take()
    }

    /// For benches that free-run: report a pending flip without waiting for
    /// its vblank in real time.
    package mutating func drainRegardlessOfTime() -> Flip? {
        guard used > 0 else { return nil }
        return take()
    }

    private mutating func take() -> Flip {
        let first = ring[head]
        head = (head &+ 1) % ring.count
        used &-= 1
        return first
    }
}

/// A structure-of-arrays scene of rectangles, preallocated once: the shape
/// the real scene's walk has, with nothing behind it. For benches and tests
/// that need no compositor.
@safe // owns its arrays (sized at init, freed in deinit); indices are checked against the capacity
package final class SyntheticScene: FrameSink {
    package let count: Int
    private let x, y, w, h: UnsafeMutableBufferPointer<Int32>
    private let viewportW, viewportH: Int32
    /// Advances each frame, so the composite is never trivially cacheable.
    private var phase: Int32 = 0

    package init(surfaces: Int, viewport: (Int32, Int32) = (1920, 1080)) {
        count = surfaces
        viewportW = viewport.0
        viewportH = viewport.1
        func buf() -> UnsafeMutableBufferPointer<Int32> {
            let b = UnsafeMutableBufferPointer<Int32>.allocate(capacity: max(surfaces, 1))
            unsafe b.initialize(repeating: 0)
            return unsafe b
        }
        unsafe x = unsafe buf(); unsafe y = unsafe buf(); unsafe w = unsafe buf(); unsafe h = unsafe buf()
        for i in 0..<count {
            unsafe x[i] = Int32((i &* 37) % Int(viewportW))
            unsafe y[i] = Int32((i &* 53) % Int(viewportH))
            unsafe w[i] = 160
            unsafe h[i] = 120
        }
    }

    deinit {
        unsafe x.deallocate(); unsafe y.deallocate(); unsafe w.deallocate(); unsafe h.deallocate()
    }

    /// Cull to the viewport and add up the damage: bounded by `count`, and
    /// allocation-free.
    package func latchAndComposite(now: UInt64, target: UInt64) -> FrameStats {
        phase &+= 1
        var painted: Int32 = 0
        var area: Int64 = 0
        for i in 0..<count {
            let px = unsafe x[i] &+ (phase & 0x3F)
            let r = unsafe px &+ w[i], b = unsafe y[i] &+ h[i]
            if unsafe r <= 0 || b <= 0 || px >= viewportW || y[i] >= viewportH { continue }
            let cw = min(r, viewportW) &- max(px, 0)
            let ch = unsafe min(b, viewportH) &- max(y[i], 0)
            if cw > 0 && ch > 0 {
                area &+= Int64(cw &* ch)
                painted &+= 1
            }
        }
        return FrameStats(surfaces: painted, damageArea: area)
    }
}
