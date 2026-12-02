// SPDX-License-Identifier: BSD-2-Clause
//
// What the executable's measurement modes run. From ADE's undertowbin
// (e329b0c2^/381a0bc4), relicensed BSD-2-Clause by the owner: the binary is
// its own bench, flags in and a verdict out, so the gate lives in one place
// and the harness needn't know what a percentile is. P2.13 builds the bench
// lane on these.
//
// Changed from ADE: `bench-alloc` measures the **real** scene (node list,
// latch, cull, present-on-damage signature) behind a synthetic display, where
// ADE measured only a synthetic scene.

import CWlroots

package struct BenchReport {
    package var lines: [String] = []
    package var failures: [String] = []
    package var ok: Bool { failures.isEmpty }
    package init() {}
    package mutating func say(_ s: String) { lines.append(s) }
    package mutating func fail(_ s: String) { failures.append(s) }
}

/// ns → "1234.56 us".
package func microseconds(_ ns: UInt64) -> String {
    let hundredths = (ns &* 100) / 1000
    let frac = hundredths % 100
    return "\(hundredths / 100).\(frac < 10 ? "0" : "")\(frac) us"
}

package enum Bench {
    /// C1's cadence on a synthetic display: missed flips and composite cost
    /// after a warm-up (the margin starts optimistic and discovers the
    /// display's latency by missing once or twice).
    package static func metronome(hz: UInt64, frames: Int, surfaces: Int,
                                  maxMissedPermille: Int?, maxCostP99Us: UInt64?) -> BenchReport {
        let periodNs = 1_000_000_000 / hz
        var output = SyntheticOutput(periodNs: periodNs)
        var scene = SyntheticScene(surfaces: surfaces)
        let recorder = FlightRecorder(capacity: max(frames, 1))
        var m = Metronome<SyntheticOutput, SyntheticScene>(periodHintNs: periodNs)
        let warmup = min(max(frames / 8, 16), 240)
        m.run(frames: warmup, output: &output, sink: &scene, recorder: FlightRecorder(capacity: warmup))
        let began = Mono.now()
        m.run(frames: frames, output: &output, sink: &scene, recorder: recorder)
        let elapsed = Mono.since(began, Mono.now())

        var r = BenchReport()
        let missed = recorder.missedCount
        let permille = recorder.retained > 0 ? missed * 1000 / recorder.retained : 0
        let p99 = recorder.costPercentileNs(99)
        r.say("bench-metronome: \(hz) Hz, \(frames) frames, \(surfaces) surfaces (after \(warmup) warm-up)")
        r.say("  wall clock        \(elapsed / 1_000_000) ms (nominal \(UInt64(frames) &* periodNs / 1_000_000) ms)")
        r.say("  period estimate   \(microseconds(m.predictor.periodNs)) (\(m.predictor.samples) samples)")
        r.say("  latch margin      \(microseconds(m.margin.marginNs))")
        r.say("  composite cost    p50 \(microseconds(recorder.costPercentileNs(50)))  p99 \(microseconds(p99))")
        r.say("  missed flips      \(missed) of \(recorder.retained) (\(permille) per mille)")
        if let limit = maxMissedPermille, permille > limit {
            r.fail("C1: \(missed) missed of \(recorder.retained) (\(permille) per mille), limit \(limit) per mille")
        }
        if let limit = maxCostP99Us, p99 / 1000 > limit {
            r.fail("C1: composite cost p99 \(microseconds(p99)), limit \(limit) us")
        }
        return r
    }

    /// The real scene, populated for the allocation bench: `nodes` nodes,
    /// alternating textures and fills, across the bands.
    package static func populate(_ scene: SurfaceScene, session: WlrootsSession, nodes: Int) -> [SceneNode] {
        var out: [SceneNode] = []
        let bands: [SceneBand] = [.background, .windows, .windows, .windows, .top, .popups]
        for i in 0..<nodes {
            let band = bands[i % bands.count]
            let x = Int32((i &* 37) % 900), y = Int32((i &* 53) % 600)
            let node: SceneNode?
            if i % 2 == 0, let t = unsafe session.solidTexture(width: 8, height: 8, argb: 0xFF80_8080 | UInt32(i & 0xFF)) {
                node = unsafe scene.add(.texture(t), band: band, x: x, y: y, width: 160, height: 120)
            } else {
                node = scene.add(.fill(wlr_render_color(r: 0.5, g: 0.5, b: Float(i % 7) / 7, a: 1)),
                                 band: band, x: x, y: y, width: 160, height: 120)
            }
            if let node { out.append(node) }
        }
        return out
    }

    /// C2's precondition: no allocation on the frame path. The positive
    /// control comes first and is fatal: a blind probe reports a comfortable
    /// zero, indistinguishable from success (ADE HANDOFF §2.37). Then the real
    /// scene's latch runs `frames` times behind a synthetic display, with a
    /// node moved before every frame so each latch does the full work
    /// (signature, cull) rather than the unchanged path.
    package static func allocations(frames: Int, nodes: Int, probeWorks: () -> Bool,
                                    arm: () -> Void, count: () -> UInt, disarm: () -> Void) -> BenchReport {
        var r = BenchReport()
        guard probeWorks() else {
            r.fail("the allocation probe is blind: it did not see a deliberate allocation. It only works in an "
                   + "executable, never in an .xctest bundle, and must wrap every allocator entry point Swift uses.")
            return r
        }
        r.say("bench-alloc: \(frames) frames, \(nodes) nodes, the real scene behind a synthetic display")
        r.say("  probe             live (the positive control saw its own allocations)")
        let session: WlrootsSession
        do {
            session = try WlrootsSession(headlessOutputs: 1, width: 1024, height: 768, refreshMilliHz: 60_000)
        } catch {
            r.fail("no headless session for textures: \(error)")
            return r
        }
        let scene = SurfaceScene(display: DisplayBox(name: "BENCH", x: 0, y: 0, width: 1024, height: 768))
        let placed = populate(scene, session: session, nodes: nodes)
        guard let moving = placed.first else { r.fail("no nodes"); return r }
        var output = SyntheticOutput(periodNs: 16_666_666)
        var config = Metronome<SyntheticOutput, SurfaceScene>.Config()
        config.freeRun = true
        var m = Metronome<SyntheticOutput, SurfaceScene>(periodHintNs: 16_666_666, config: config)
        let recorder = FlightRecorder(capacity: 1024)
        var sink = scene
        // Warm every path once: first touches are legitimately one-off.
        for i in 0..<64 {
            scene.move(moving, x: Int32(i & 63), y: 0)
            m.step(output: &output, sink: &sink, recorder: recorder)
            _ = output.drainRegardlessOfTime()
        }
        arm()
        for i in 0..<frames {
            scene.move(moving, x: Int32(i & 63), y: 0)
            scene.noteInput(at: UInt64(i) &+ 1)
            m.step(output: &output, sink: &sink, recorder: recorder)
            _ = output.drainRegardlessOfTime()
        }
        let allocations = count()
        disarm()
        r.say("  frames measured   \(frames), \(scene.count) entries a frame")
        r.say("  allocations       \(allocations)")
        if allocations != 0 {
            r.fail("C2: the frame path allocated \(allocations) times in \(frames) frames")
        }
        return r
    }

    /// The bridge on real wlroots: frames composited from the real scene,
    /// committed to a headless output, and their present events fed back.
    package static func headless(width: Int32, height: Int32, hz: UInt64, frames: Int, nodes: Int,
                                 maxMissedPermille: Int?) -> BenchReport {
        var r = BenchReport()
        let session: WlrootsSession
        do {
            session = try WlrootsSession(headlessOutputs: 1, width: width, height: height,
                                         refreshMilliHz: Int32(hz &* 1000))
        } catch {
            r.fail("\(error)")
            return r
        }
        var output = unsafe WlrootsOutput(session.outputs[0], session: session)
        let scene = SurfaceScene(display: DisplayBox(name: output.name, x: 0, y: 0, width: width, height: height))
        let placed = populate(scene, session: session, nodes: nodes)
        output.scene = scene
        var sink = scene
        let recorder = FlightRecorder(capacity: max(frames, 1))
        var m = Metronome<WlrootsOutput, SurfaceScene>(periodHintNs: output.periodHintNs)
        let warmup = min(max(frames / 8, 16), 240)
        let warm = FlightRecorder(capacity: warmup)
        for i in 0..<warmup {
            if let n = placed.first { scene.move(n, x: Int32(i & 63), y: 0) }
            m.step(output: &output, sink: &sink, recorder: warm)
        }
        let began = Mono.now()
        for i in 0..<frames {
            if let n = placed.first { scene.move(n, x: Int32(i & 63), y: 0) }
            m.step(output: &output, sink: &sink, recorder: recorder)
        }
        let elapsed = Mono.since(began, Mono.now())
        let missed = recorder.missedCount
        let permille = recorder.retained > 0 ? missed * 1000 / recorder.retained : 0
        let presented = recorder.percentile(50) { $0.actualVblank } > 0
        r.say("headless: \(output.name) \(output.width)x\(output.height) @ \(hz) Hz, \(frames) frames, \(nodes) nodes")
        r.say("  wall clock        \(elapsed / 1_000_000) ms (nominal \(UInt64(frames) * 1000 / hz) ms)")
        r.say("  period estimate   \(microseconds(m.predictor.periodNs)) (\(m.predictor.samples) samples)")
        r.say("  latch margin      \(microseconds(m.margin.marginNs))")
        r.say("  composite cost    p50 \(microseconds(recorder.costPercentileNs(50)))  p99 \(microseconds(recorder.costPercentileNs(99)))")
        r.say("  missed flips      \(missed) of \(recorder.retained) (\(permille) per mille)")
        r.say("  commits           \(output.commitsMade) made, \(output.commitsRefused) refused")
        r.say("  renderer          \(session.rendererName)")
        r.say("  vblank source     " + (output.sawHardwareClock ? "hardware clock"
                                        : "nominal grid (this backend reports no hardware clock)"))
        if !presented { r.fail("no present events: frames were committed and never landed") }
        if m.predictor.samples == 0 { r.fail("the predictor never received a sample") }
        if let limit = maxMissedPermille, permille > limit {
            r.fail("C1: \(missed) missed of \(recorder.retained) (\(permille) per mille), limit \(limit)")
        }
        return r
    }
}

extension WlrootsSession {
    /// A solid `width` × `height` texture (premultiplied ARGB8888), made by
    /// this session's renderer.
    package func solidTexture(width: Int32, height: Int32, argb: UInt32) -> UnsafeMutablePointer<wlr_texture>? {
        let pixels = [UInt32](repeating: argb, count: Int(width * height))
        return unsafe pixels.withUnsafeBytes {
            // DRM_FORMAT_ARGB8888 ('AR24'); the fourcc macro doesn't import.
            unsafe wlr_texture_from_pixels(renderer, 0x3432_5241, UInt32(width * 4), UInt32(width), UInt32(height),
                                    $0.baseAddress)
        }
    }
}
