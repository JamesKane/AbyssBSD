// SPDX-License-Identifier: BSD-2-Clause
//
// The frame clock's logic, fed synthetic numbers: deterministic on any
// machine. From ADE's UndertowTests (e329b0c2^/381a0bc4), relicensed
// BSD-2-Clause by the owner. Cadence ("did we hold 240 Hz for 600 frames")
// is not tested here; it depends on scheduling and belongs to the bench
// lane (P2.13).

import Testing
import CWlroots
@testable import WindowServerCore

@Suite struct RunTests {
    @Test func zeroFramesMeansUntilStopped() {
        #expect(runIsUnbounded(frames: 0))
        #expect(!runIsUnbounded(frames: 1))
        #expect(recorderCapacity(frames: 0) == 2400)
        #expect(recorderCapacity(frames: 300) == 300)
    }

    @Test func theRefreshRateComesFromTheDisplayRounded() {
        #expect(displayHz(refreshMilliHz: 60_000, fallback: 240) == 60)
        #expect(displayHz(refreshMilliHz: 59_940, fallback: 240) == 60)
        #expect(displayHz(refreshMilliHz: 143_980, fallback: 240) == 144)
        #expect(displayHz(refreshMilliHz: 0, fallback: 60) == 60, "no mode: the caller's default stands")
    }

    @Test func saturatingSubtractionNeverWraps() {
        #expect(Mono.since(100, 250) == 150)
        #expect(Mono.since(250, 100) == 0)
    }
}

@Suite struct PredictorTests {
    /// The measured period, not the advertised one: 59.94 Hz reported as 60.
    @Test func convergesOnTheTruePeriodNotTheHint() {
        let truePeriod: UInt64 = 16_683_333
        var p = VblankPredictor(periodHintNs: 16_666_666)
        var t: UInt64 = 1_000_000_000
        for _ in 0..<200 {
            t &+= truePeriod
            p.observe(Flip(target: t, vblank: t, done: t, missed: false))
        }
        let err = p.periodNs > truePeriod ? p.periodNs - truePeriod : truePeriod - p.periodNs
        #expect(err < truePeriod / 1000)
    }

    /// A gap of several periods is skipped frames, not a slower display.
    @Test func aSkippedFrameDoesNotHalveTheEstimate() {
        let period: UInt64 = 16_666_666
        var p = VblankPredictor(periodHintNs: period)
        var t: UInt64 = 1_000_000_000
        p.observe(Flip(target: t, vblank: t, done: t, missed: false))
        for _ in 0..<50 {
            t &+= period &* 3
            p.observe(Flip(target: t, vblank: t, done: t, missed: true))
        }
        let err = p.periodNs > period ? p.periodNs - period : period - p.periodNs
        #expect(err < period / 100)
    }

    @Test func rejectsImplausibleSamples() {
        let period: UInt64 = 16_666_666
        var p = VblankPredictor(periodHintNs: period)
        var t: UInt64 = 1_000_000_000
        for _ in 0..<50 { t &+= period; p.observe(Flip(target: t, vblank: t, done: t, missed: false)) }
        let settled = p.periodNs
        t &+= period &* 7 / 5
        p.observe(Flip(target: t, vblank: t, done: t, missed: false))
        #expect(p.periodNs == settled)
    }

    @Test func theNextTargetIsAlwaysInTheFutureAndOnTheGrid() {
        let period: UInt64 = 10_000_000
        var p = VblankPredictor(periodHintNs: period)
        #expect(p.predictNext(after: 5_000_000_000) > 5_000_000_000)
        let base: UInt64 = 500_000_000
        p.observe(Flip(target: base, vblank: base, done: base, missed: false))
        for step in 0..<70 {
            let now = base &+ UInt64(step) &* (period / 7)
            let target = p.predictNext(after: now)
            #expect(target > now)
            #expect((target &- base) % period == 0)
        }
    }
}

@Suite struct MarginTests {
    @Test func growsOnAMissAndDecaysOnSuccess() {
        var m = LatchMargin(floorNs: 50_000, ceilNs: 8_000_000)
        let start = m.marginNs
        for _ in 0..<4 { m.observe(costNs: 10_000, wakeLateNs: 0, missed: true) }
        let afterMisses = m.marginNs
        #expect(afterMisses > start)
        for _ in 0..<2000 { m.observe(costNs: 10_000, wakeLateNs: 0, missed: false) }
        #expect(m.marginNs < afterMisses)
    }

    @Test func tracksASpikeImmediately() {
        var m = LatchMargin(floorNs: 1_000, ceilNs: 8_000_000)
        for _ in 0..<100 { m.observe(costNs: 20_000, wakeLateNs: 5_000, missed: false) }
        let steady = m.marginNs
        m.observe(costNs: 900_000, wakeLateNs: 5_000, missed: false)
        #expect(m.marginNs > steady &+ 800_000)
    }

    @Test func everyMeasuredTermReachesTheMargin() {
        var wake = LatchMargin(floorNs: 1_000, ceilNs: 8_000_000)
        wake.observe(costNs: 0, wakeLateNs: 300_000, missed: false)
        #expect(wake.marginNs >= 300_000)
        var cost = LatchMargin(floorNs: 1_000, ceilNs: 8_000_000)
        cost.observe(costNs: 300_000, wakeLateNs: 0, missed: false)
        #expect(cost.marginNs >= 300_000)
        var commit = LatchMargin(floorNs: 1_000, ceilNs: 8_000_000)
        commit.observeCommit(latencyNs: 300_000)
        #expect(commit.marginNs >= 300_000)
        var vblank = LatchMargin(floorNs: 1_000, ceilNs: 8_000_000)
        vblank.observeVblankError(300_000)
        #expect(vblank.marginNs >= 300_000)
    }

    @Test func respectsItsFloorAndCeiling() {
        var m = LatchMargin(floorNs: 40_000, ceilNs: 200_000)
        #expect(m.marginNs >= 40_000)
        for _ in 0..<50 { m.observe(costNs: 5_000_000, wakeLateNs: 5_000_000, missed: true) }
        #expect(m.marginNs <= 200_000)
    }
}

@Suite struct RecorderTests {
    @Test func wrapsAndKeepsTheMostRecentFrames() {
        let r = FlightRecorder(capacity: 8)
        for i in 0..<20 {
            var rec = FrameRecord()
            rec.seq = UInt64(i)
            r.record(rec)
        }
        #expect(r.count == 20)
        #expect(r.retained == 8)
        #expect(r.retainedRecord(0).seq == 12)
        #expect(r.retainedRecord(7).seq == 19)
    }

    @Test func countsMissedAndDegraded() {
        let r = FlightRecorder(capacity: 16)
        for i in 0..<10 {
            var rec = FrameRecord()
            rec.missed = i % 5 == 0
            rec.degraded = i == 7
            r.record(rec)
        }
        #expect(r.missedCount == 2)
        #expect(r.degradedCount == 1)
    }

    @Test func percentilesAreRight() {
        let r = FlightRecorder(capacity: 128)
        for i in 1...100 {
            var rec = FrameRecord()
            rec.costNs = UInt64(i) * 1000
            r.record(rec)
        }
        #expect(r.costPercentileNs(0) == 1000)
        #expect(r.costPercentileNs(100) == 100_000)
        #expect((48_500...51_500).contains(r.costPercentileNs(50)))
        #expect((97_500...100_000).contains(r.costPercentileNs(99)))
        #expect(FlightRecorder(capacity: 4).costPercentileNs(99) == 0)
    }
}

@Suite struct LoopTests {
    @Test func everyFrameIsRecordedExactlyOnce() {
        var output = SyntheticOutput(periodNs: 16_666_666)
        var scene = SyntheticScene(surfaces: 32)
        let recorder = FlightRecorder(capacity: 512)
        var config = Metronome<SyntheticOutput, SyntheticScene>.Config()
        config.freeRun = true
        var m = Metronome<SyntheticOutput, SyntheticScene>(periodHintNs: 16_666_666, config: config)
        m.run(frames: 300, output: &output, sink: &scene, recorder: recorder)
        #expect(recorder.count == 300)
        for i in 1..<recorder.retained {
            #expect(recorder.retainedRecord(i).seq == recorder.retainedRecord(i - 1).seq &+ 1)
        }
    }

    @Test func theSyntheticSceneCompositesWhatItIsGiven() {
        let scene = SyntheticScene(surfaces: 64)
        let stats = scene.latchAndComposite(now: 0, target: 0)
        #expect(stats.surfaces > 0)
        #expect(stats.damageArea > 0)
    }

    /// A display model that echoed the compositor's targets couldn't test a
    /// predictor.
    @Test func theSyntheticDisplayKeepsItsOwnVblankGrid() throws {
        let period: UInt64 = 10_000_000
        var o = SyntheticOutput(periodNs: period, commitLatencyNs: 1_000)
        let t0 = Mono.now()
        o.submit(target: t0 &+ period, at: t0)
        _ = o.drainRegardlessOfTime()
        o.submit(target: t0 &+ period &* 100 &+ 12_345, at: t0 &+ period)
        let drained = o.drainRegardlessOfTime()
        let flip = try #require(drained)
        #expect((flip.vblank &- t0) % period == 0)
    }
}

@Suite struct InputLatencyTests {
    @Test func countsFramePeriodsToTheVblankThatShowedIt() {
        let p: UInt64 = 16_666_666
        #expect(InputLatencies.frames(inputAt: 1_000, shownAt: 1_000 + p / 2, periodNs: p) == 1)
        #expect(InputLatencies.frames(inputAt: 1_000, shownAt: 1_000 + p, periodNs: p) == 1)
        #expect(InputLatencies.frames(inputAt: 1_000, shownAt: 1_000 + p + 1, periodNs: p) == 2)
        #expect(InputLatencies.frames(inputAt: 1_000, shownAt: 999, periodNs: p) == 1)
        var l = InputLatencies()
        for f in [1, 1, 2, 1, 3] { l.record(inputAt: 0, shownAt: UInt64(f) * p, periodNs: p) }
        #expect(l.count == 5)
        #expect(l.framesPercentile(50) == 1)
        #expect(l.framesPercentile(99) == 3)
    }

    struct Scripted: Output {
        var refuse: Set<Int> = []
        var frame = 0
        var pending: [Flip] = []
        var periodHintNs: UInt64 { 16_666_666 }
        mutating func submit(target: UInt64, at now: UInt64) {
            pending.append(Flip(target: target, vblank: target, done: now, missed: false,
                                refused: refuse.contains(frame)))
            frame += 1
        }
        mutating func pollFlip() -> Flip? { pending.isEmpty ? nil : pending.removeFirst() }
        mutating func waitUntil(deadlineNs: UInt64) {}
    }

    struct Stamping: FrameSink {
        var stampOn: Int, frame = 0
        mutating func latchAndComposite(now: UInt64, target: UInt64) -> FrameStats {
            defer { frame += 1 }
            return FrameStats(inputAt: frame == stampOn ? target &- 8_333_333 : 0)
        }
    }

    struct Replying: FrameSink {
        var replyOn: Int, frame = 0
        mutating func latchAndComposite(now: UInt64, target: UInt64) -> FrameStats {
            defer { frame += 1 }
            return FrameStats(replyAt: frame == replyOn ? target &- 8_333_333 : 0)
        }
    }

    /// A reply is timed to its own flip, apart from `inputLatency`, and not
    /// to a refused one.
    @Test func followsAReplyToItsFlipAndPastARefusal() {
        let rec = FlightRecorder(capacity: 64)
        var out = Scripted(), sink = Replying(replyOn: 5)
        var m = Metronome<Scripted, Replying>(periodHintNs: 16_666_666)
        for _ in 0..<10 { m.step(output: &out, sink: &sink, recorder: rec) }
        #expect(m.replyLatency.count == 1 && m.replyLatency.sample(0).frames == 1)
        #expect(m.inputLatency.count == 0)

        var out2 = Scripted(refuse: [5]), sink2 = Replying(replyOn: 5)
        var m2 = Metronome<Scripted, Replying>(periodHintNs: 16_666_666)
        for _ in 0..<10 { m2.step(output: &out2, sink: &sink2, recorder: rec) }
        #expect(m2.replyLatency.count == 1)
        #expect(m2.replyLatency.sample(0).frames >= 2)
    }

    struct ReplyingAs: FrameSink {
        let kind: ReplyKind
        var frame = 0
        mutating func latchAndComposite(now: UInt64, target: UInt64) -> FrameStats {
            defer { frame += 1 }
            return FrameStats(replyAt: frame == 3 ? target &- 8_333_333 : 0, replyKind: kind)
        }
    }

    /// Each kind of reply is timed apart.
    @Test(arguments: [ReplyKind.menu, .switching, .pointer])
    func keepsEachKindOfReplyApart(_ kind: ReplyKind) {
        var out = Scripted(), sink = ReplyingAs(kind: kind)
        var m = Metronome<Scripted, ReplyingAs>(periodHintNs: 16_666_666)
        for _ in 0..<8 { m.step(output: &out, sink: &sink, recorder: FlightRecorder(capacity: 16)) }
        #expect(m.replyLatency.count == (kind == .menu ? 1 : 0))
        #expect(m.switchLatency.count == (kind == .switching ? 1 : 0))
        #expect(m.pointerLatency.count == (kind == .pointer ? 1 : 0))
    }

    /// Motion comes faster than replies: it keeps the first unanswered one's
    /// time and takes no wait from a key or a press, while those take any.
    @Test func motionDoesNotMoveOrTakeAWaitForAReply() {
        let surface = UnsafeMutablePointer<wlr_surface>.allocate(capacity: 1)
        defer { surface.deallocate() }
        let watch = ReplyWatch()
        #expect(watch.mayAwaitPointer(now: 5))
        watch.arm(surface, kind: .pointer, inputAt: 5)
        #expect(!watch.mayAwaitPointer(now: 6))
        #expect(!watch.mayAwaitPointer(now: 5 + 1_000_000_000))
        #expect(watch.mayAwaitPointer(now: 6 + 1_000_000_000), "one a second old gets no answer")
        for kind in [ReplyKind.menu, .switching] {
            watch.arm(surface, kind: kind, inputAt: 5)
            #expect(!watch.mayAwaitPointer(now: 6 + 1_000_000_000) && watch.kind == kind)
        }
        watch.committed(newContent: false)
        #expect(watch.take(surface) == 0)
        watch.committed(newContent: true)
        #expect(watch.take(surface) == 5 && watch.mayAwaitPointer(now: 6))
    }

    /// The frame clock follows an input to the flip that showed it, and a
    /// refused flip doesn't count as shown.
    @Test func followsAnInputToItsFlipAndPastARefusal() {
        let rec = FlightRecorder(capacity: 64)
        var out = Scripted(), sink = Stamping(stampOn: 5)
        var m = Metronome<Scripted, Stamping>(periodHintNs: 16_666_666)
        for _ in 0..<10 { m.step(output: &out, sink: &sink, recorder: rec) }
        #expect(m.inputLatency.count == 1)
        #expect(m.inputLatency.sample(0).frames == 1)

        var out2 = Scripted(refuse: [5]), sink2 = Stamping(stampOn: 5)
        var m2 = Metronome<Scripted, Stamping>(periodHintNs: 16_666_666)
        for _ in 0..<10 { m2.step(output: &out2, sink: &sink2, recorder: rec) }
        #expect(m2.inputLatency.count == 1)
        #expect(m2.inputLatency.sample(0).frames >= 2, "a refused frame showed nothing")
    }
}
