// SPDX-License-Identifier: BSD-2-Clause
//
// The frame clock. From ADE (e329b0c2^/381a0bc4, undertow Metronome.swift),
// relicensed BSD-2-Clause by the owner.
//
//     loop:
//         T_v      = predict_next_vblank()      # EWMA over flip feedback
//         deadline = T_v - margin               # margin adapts to measured cost
//         sleep_until(deadline)                 # absolute, not an interval
//         poll flip completions                 # async: feeds the predictor
//         latch + composite                     # bounded, allocation-free
//         submit                                # fire and forget
//         record                                # flight recorder
//
// **Late-latching:** sleep until just before the deadline, then read the
// freshest committed state, so a frame shows what is as young as it can be.
// **Predict, don't react:** a frame is aimed at a vblank that hasn't happened
// yet; on a bad prediction it falls to the next period (C4), never tears or
// stalls. The loop body has no call that can block on a client and no
// allocation (C2); `WindowServer bench-alloc` keeps that true.
//
// Changed from ADE: the island-switch stamp (C6) is now any input event's
// (`FrameStats.inputAt`), and `Conductor` no longer sorts (an allocation) on
// every pass.

/// Predicts the next vblank from flip feedback. The period is an EWMA over
/// observed intervals, not the advertised rate, which is a rounded lie on most
/// hardware (59.94 reported as 60).
package struct VblankPredictor: Equatable, Sendable {
    package private(set) var periodNs: UInt64
    /// The most recent vblank known to have happened.
    package private(set) var lastVblankNs: UInt64 = 0
    package private(set) var samples: UInt64 = 0

    /// EWMA weight as a shift: period += (observed - period) / 8.
    private let shift: UInt64 = 3
    private let seedNs: UInt64

    package init(periodHintNs: UInt64) {
        let seed = max(periodHintNs, 1)
        periodNs = seed
        seedNs = seed
    }

    /// Feed a completed flip back in.
    package mutating func observe(_ flip: Flip) {
        defer { lastVblankNs = max(lastVblankNs, flip.vblank) }
        guard lastVblankNs != 0, flip.vblank > lastVblankNs else { return }
        let interval = flip.vblank &- lastVblankNs
        // A gap of several periods means skipped frames, not a slower display:
        // divide it down first, or one missed frame teaches the predictor the
        // display runs at half rate.
        let periods = max(1, (interval &+ periodNs / 2) / periodNs)
        let perPeriod = interval / periods
        // What remains must be within ±12.5% of the estimate; anything else
        // is a stall or a clock jump. A mode change calls `reseed()`.
        let low = periodNs &- (periodNs >> 3), high = periodNs &+ (periodNs >> 3)
        guard perPeriod >= low, perPeriod <= high else { return }
        periodNs = periodNs &- (periodNs >> shift) &+ (perPeriod >> shift)
        samples &+= 1
    }

    /// The first vblank strictly after `now`.
    package func predictNext(after now: UInt64) -> UInt64 {
        guard lastVblankNs != 0 else { return now &+ periodNs }
        guard now >= lastVblankNs else { return lastVblankNs }
        return lastVblankNs &+ ((now &- lastVblankNs) / periodNs &+ 1) &* periodNs
    }

    /// Forget the phase, keep the period (a long idle).
    package mutating func resetPhase() { lastVblankNs = 0 }

    /// Abandon an estimate that has drifted somewhere useless.
    package mutating func reseed() { periodNs = seedNs; lastVblankNs = 0; samples = 0 }
}

/// How early to wake before the target vblank: the sum of separately
/// measured terms plus a small feedback term,
///
///     margin = wakeHigh + costHigh + commitHigh + vblankHigh + safety
///
/// - `wakeHigh`: how late the OS woke the loop past its deadline;
/// - `costHigh`: how long the composite took;
/// - `commitHigh`: how long the display took to execute a frame;
/// - `vblankHigh`: how far vblanks landed from their predictions (zero on a
///   synthetic grid; hundreds of µs of hardware jitter on metal, ADE PHASE4
///   §5.13);
/// - `safety`: the unmeasured rest, doubled on a miss.
///
/// Measuring each term is what makes the margin both smaller and steadier: a
/// miss can be attributed rather than over-corrected.
package struct LatchMargin: Equatable, Sendable {
    package private(set) var wakeHighNs: UInt64 = 0
    package private(set) var costHighNs: UInt64 = 0
    package private(set) var commitHighNs: UInt64 = 0
    package private(set) var vblankHighNs: UInt64 = 0
    package private(set) var safetyNs: UInt64
    package let floorNs: UInt64
    package let ceilNs: UInt64

    package init(floorNs: UInt64 = 50_000, ceilNs: UInt64) {
        self.floorNs = floorNs
        self.ceilNs = max(ceilNs, floorNs)
        safetyNs = floorNs
    }

    /// What the loop subtracts from the target vblank.
    package var marginNs: UInt64 {
        let want = wakeHighNs &+ costHighNs &+ commitHighNs &+ vblankHighNs &+ safetyNs
        return min(max(want, floorNs), ceilNs)
    }

    /// Decaying maximum: jump to a new high at once, ease down from an old one
    /// slowly (~0.4% a frame), so one spike costs one miss, not two.
    @inline(__always)
    private static func decayMax(_ high: UInt64, _ sample: UInt64) -> UInt64 {
        sample > high ? sample : high &- (high >> 8)
    }

    /// Fold in one frame's outcome.
    package mutating func observe(costNs: UInt64, wakeLateNs: UInt64, missed: Bool) {
        costHighNs = Self.decayMax(costHighNs, costNs)
        wakeHighNs = Self.decayMax(wakeHighNs, wakeLateNs)
        safetyNs = missed ? min(max(safetyNs &* 2, floorNs), ceilNs)
                          : max(safetyNs &- (safetyNs >> 8), floorNs)
    }

    /// Fold in a measured commit latency, from flip feedback.
    package mutating func observeCommit(latencyNs: UInt64) {
        commitHighNs = Self.decayMax(commitHighNs, latencyNs)
    }

    /// Fold in how far a vblank landed from its prediction, either way.
    package mutating func observeVblankError(_ errorNs: UInt64) {
        vblankHighNs = Self.decayMax(vblankHighNs, errorNs)
    }
}

/// The frame scheduler, generic over its display and scene so the loop's
/// calls are statically dispatched.
package struct Metronome<O: Output, S: FrameSink> {
    package struct Config: Sendable {
        /// Skip the sleep and free-run, for benches that measure work rather
        /// than cadence.
        package var freeRun = false
        /// Cap on the latch margin.
        package var marginCeilNs: UInt64 = 8_000_000
        package init() {}
    }

    /// The next frame an output should make: the vblank it aims at and when
    /// it must wake for it. Pure bookkeeping, so a loop driving several
    /// outputs can ask each and serve the earliest.
    package struct Plan: Sendable {
        package let entry: UInt64
        package let target: UInt64
        package let deadline: UInt64
        package let marginNs: UInt64
    }

    package private(set) var predictor: VblankPredictor
    package private(set) var margin: LatchMargin
    package private(set) var seq: UInt64 = 0
    /// The vblank the last frame was fired for: a plan never aims at it again.
    package private(set) var lastTarget: UInt64 = 0
    package let config: Config
    /// Input → the vblank of the first frame after it: how fast the
    /// WindowServer itself turns an input round, whatever that frame showed.
    package private(set) var inputLatency = InputLatencies()
    /// Input → the vblank that showed a watched surface's reply to it
    /// (`ReplyWatch`): what C6 is about.
    package private(set) var replyLatency = InputLatencies()
    /// The same for the application switcher and the Dock under the pointer.
    package private(set) var switchLatency = InputLatencies()
    package private(set) var pointerLatency = InputLatencies()
    private var input = InputInFlight()
    private var reply = InputInFlight()

    package init(periodHintNs: UInt64, config: Config = Config()) {
        predictor = VblankPredictor(periodHintNs: periodHintNs)
        // Below a whole period: a margin equal to the period makes every
        // vblank unreachable and the loop runs at half rate for ever.
        margin = LatchMargin(ceilNs: min(config.marginCeilNs, periodHintNs * 3 / 4))
        self.config = config
    }

    /// Run `frames` iterations. Allocation-free after the first.
    package mutating func run(frames: Int, output: inout O, sink: inout S, recorder: FlightRecorder) {
        for _ in 0..<frames { step(output: &output, sink: &sink, recorder: recorder) }
    }

    /// The output's refresh rate changed: predict again from the new period.
    /// The margin is kept; a composite's cost didn't change with the mode.
    package mutating func retune(periodHintNs: UInt64) {
        predictor = VblankPredictor(periodHintNs: periodHintNs)
        lastTarget = 0
    }

    package func plan(now entry: UInt64) -> Plan {
        let m = margin.marginNs
        var target = predictor.predictNext(after: entry)
        if !config.freeRun {
            // Aim only at a vblank that can still be made: one closer than the
            // margin is guaranteed late, and aiming at it anyway is a runaway
            // (the miss grows the margin, which makes the next unreachable).
            // And never the same vblank twice (ADE PHASE4 §5.13): the estimate
            // moves as flips arrive, so the last target can come back a few
            // hundred µs later; within half a period it *is* the last target.
            let period = predictor.periodNs
            let floor = lastTarget == 0 ? 0 : lastTarget &+ period / 2
            while target < entry &+ m || target < floor { target &+= period }
        }
        let deadline = target > m ? target &- m : entry
        return Plan(entry: entry, target: target, deadline: config.freeRun ? entry : deadline, marginNs: m)
    }

    @inline(__always)
    package mutating func step(output: inout O, sink: inout S, recorder: FlightRecorder) {
        let p = plan(now: Mono.now())
        if !config.freeRun { output.waitUntil(deadlineNs: p.deadline) }
        fire(p, output: &output, sink: &sink, recorder: recorder)
    }

    /// Drain feedback, latch, composite, submit and record a planned frame
    /// once its deadline has come.
    @inline(__always)
    package mutating func fire(_ p: Plan, output: inout O, sink: inout S, recorder: FlightRecorder) {
        var r = FrameRecord()
        r.seq = seq
        seq &+= 1
        let m = p.marginNs, target = p.target, deadline = p.deadline
        lastTarget = target
        r.predictedVblank = target
        r.marginNs = m

        // Flip feedback first, so the prediction behind this frame is fresh.
        while let flip = output.pollFlip() {
            if let at = input.shown(by: flip) {
                inputLatency.record(inputAt: at, shownAt: flip.vblank, periodNs: predictor.periodNs)
            }
            if let at = reply.shown(by: flip) {
                let period = predictor.periodNs
                switch reply.kind {
                case .menu: replyLatency.record(inputAt: at, shownAt: flip.vblank, periodNs: period)
                case .switching: switchLatency.record(inputAt: at, shownAt: flip.vblank, periodNs: period)
                case .pointer: pointerLatency.record(inputAt: at, shownAt: flip.vblank, periodNs: period)
                }
            }
            // A refused commit never reached the screen: a miss, for the
            // recorder and the margin's safety term. It has no vblank, so the
            // predictor and the commit term skip it.
            if flip.refused {
                r.missed = true
                continue
            }
            predictor.observe(flip)
            margin.observeCommit(latencyNs: Mono.since(flip.target &- m, flip.done))
            // A late frame is a miss, not an error in the estimate: its
            // distance, a whole period, would pin the margin for ever.
            if !flip.missed {
                let err = flip.vblank > flip.target ? flip.vblank &- flip.target : flip.target &- flip.vblank
                margin.observeVblankError(err)
            }
            r.actualVblank = flip.vblank
            if flip.missed { r.missed = true }
        }

        let latch = Mono.now()
        let wakeLate = config.freeRun ? 0 : Mono.since(deadline, latch)
        let stats = sink.latchAndComposite(now: latch, target: target)
        let compositeEnd = Mono.now()
        r.latch = latch
        r.compositeEnd = compositeEnd
        r.costNs = Mono.since(latch, compositeEnd)
        r.surfaces = stats.surfaces
        r.inputAt = stats.inputAt

        // Nothing changed: nothing drawn, nothing sent. Recorded as idle, not
        // missed, and not fed to the margin. An input that changed nothing
        // visible is on screen already: shown at this vblank.
        if stats.unchanged {
            if stats.inputAt != 0 {
                inputLatency.record(inputAt: stats.inputAt, shownAt: target, periodNs: predictor.periodNs)
            }
            r.idle = true
            recorder.record(r)
            return
        }
        input.submit(stamp: stats.inputAt, target: target)
        reply.submit(stamp: stats.replyAt, kind: stats.replyKind, target: target)

        output.submit(target: target, at: compositeEnd)

        r.submit = compositeEnd
        r.wakeLateNs = wakeLate
        r.damageArea = stats.damageArea
        r.degraded = stats.degraded
        // The composite ran past the target: our own fault, a miss before the
        // display confirms it.
        if compositeEnd > target { r.missed = true }
        margin.observe(costNs: r.costNs, wakeLateNs: wakeLate, missed: r.missed)
        recorder.record(r)
    }
}

/// Several outputs on one loop, each with its own frame clock.
///
/// **Earliest deadline first.** Each output holds one pending plan until it
/// fires; the loop waits for the earliest deadline and fires every output
/// whose deadline has come, in deadline order. Only an output that has just
/// fired plans again, so a plan cannot recede (ADE found two versions that
/// re-planned every pass and starved an output for ever).
package struct Conductor<O: Output, S: FrameSink> {
    package var outputs: [O]
    package var sinks: [S]
    package private(set) var metronomes: [Metronome<O, S>]
    private var pending: [Metronome<O, S>.Plan?]

    package init(outputs: [O], sinks: [S], config: Metronome<O, S>.Config = .init()) {
        precondition(!outputs.isEmpty && outputs.count == sinks.count)
        self.outputs = outputs
        self.sinks = sinks
        metronomes = outputs.map { Metronome(periodHintNs: $0.periodHintNs, config: config) }
        pending = Array(repeating: nil, count: outputs.count)
    }

    /// Output `i` has a new refresh rate: drop its plan and start again.
    package mutating func retune(_ i: Int, periodHintNs: UInt64) {
        metronomes[i].retune(periodHintNs: periodHintNs)
        pending[i] = nil
    }

    /// Wait for the earliest deadline and serve every output that is due.
    /// Returns whether output 0, the main display, was among them. No
    /// allocation: the earliest is found by scanning, not by sorting.
    @discardableResult
    package mutating func serveNext(recorders: [FlightRecorder]) -> Bool {
        let now = Mono.now()
        for i in pending.indices where pending[i] == nil { pending[i] = metronomes[i].plan(now: now) }
        guard let first = earliest(dueBy: nil) else { return false }
        outputs[first].waitUntil(deadlineNs: pending[first]!.deadline)
        var servedMain = false
        var next: Int? = first
        while let i = next {
            metronomes[i].fire(pending[i]!, output: &outputs[i], sink: &sinks[i], recorder: recorders[i])
            pending[i] = nil
            if i == 0 { servedMain = true }
            next = earliest(dueBy: Mono.now())
        }
        return servedMain
    }

    /// The pending output with the earliest deadline, among those due by
    /// `limit` (any, when nil).
    private func earliest(dueBy limit: UInt64?) -> Int? {
        var best: Int? = nil
        for i in pending.indices {
            guard let p = pending[i] else { continue }
            if let limit, p.deadline > limit { continue }
            if best == nil || p.deadline < pending[best!]!.deadline { best = i }
        }
        return best
    }
}
