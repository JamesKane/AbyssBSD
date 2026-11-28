// SPDX-License-Identifier: BSD-2-Clause
//
// The wlroots bridge and the scene on real wlroots, headless (pixman). From
// ADE's UndertowTests (e329b0c2^/381a0bc4), relicensed BSD-2-Clause by the
// owner, with the outputs at 500–1000 Hz so a test takes milliseconds.

import Testing
import CWlroots
@testable import WindowServerCore

/// DRM_FORMAT_ARGB8888 ('AR24'); the fourcc macro doesn't import.
private let argb8888: UInt32 = 0x3432_5241

/// A solid texture, made by the session's renderer.
private func solidTexture(_ session: WlrootsSession, w: Int32, h: Int32,
                          argb: UInt32) throws -> UnsafeMutablePointer<wlr_texture> {
    let pixels = [UInt32](repeating: argb, count: Int(w * h))
    let t = pixels.withUnsafeBytes {
        wlr_texture_from_pixels(session.renderer, argb8888, UInt32(w * 4), UInt32(w), UInt32(h), $0.baseAddress)
    }
    return try #require(t)
}

private func pixel(_ cap: (width: Int, height: Int, rgb: [UInt8]), _ x: Int, _ y: Int) -> (UInt8, UInt8, UInt8) {
    let i = (y * cap.width + x) * 3
    return (cap.rgb[i], cap.rgb[i + 1], cap.rgb[i + 2])
}

/// One wlroots session at a time: wlroots keeps process-wide state (its log,
/// the environment it reads).
@Suite(.serialized) enum Wlroots {}

extension Wlroots {
@Suite struct BackendTests {
    /// A backend with no output is refused in words, not by an assertion
    /// inside wlroots (ADE, 2026-10-02: listeners still hooked at teardown).
    @Test func noOutputIsAnErrorNotAnAbort() {
        #expect(throws: BackendError.noOutput) {
            try WlrootsSession(headlessOutputs: 0, width: 320, height: 240, refreshMilliHz: 60_000)
        }
    }

    /// Every announcement arrives through the C trampoline, so this tests the
    /// one mechanism the whole WindowServer is built on.
    @Test func aSessionComesUpAndAnnouncesItsOutputs() throws {
        let session = try WlrootsSession(headlessOutputs: 2, width: 640, height: 480, refreshMilliHz: 60_000)
        #expect(session.outputs.count == 2)
        let out = WlrootsOutput(session.outputs[0], session: session)
        #expect(out.width == 640 && out.height == 480)
        #expect(out.name.hasPrefix("HEADLESS"))
        #expect(out.backendName == "headless")
        #expect((16_664_000...16_669_000).contains(out.periodHintNs), "the hint comes from the mode")
    }

    /// "It committed" is not the claim; "it presented, and said when" is.
    @Test func framesReachTheBackendAndFeedbackReturns() throws {
        let session = try WlrootsSession(headlessOutputs: 1, width: 64, height: 48, refreshMilliHz: 1_000_000)
        var output = WlrootsOutput(session.outputs[0], session: session)
        var scene = SyntheticScene(surfaces: 8, viewport: (64, 48))
        let recorder = FlightRecorder(capacity: 64)
        var m = Metronome<WlrootsOutput, SyntheticScene>(periodHintNs: output.periodHintNs)
        m.run(frames: 12, output: &output, sink: &scene, recorder: recorder)
        #expect(recorder.count == 12)
        #expect(m.predictor.samples > 0, "no flip feedback reached the predictor")
        #expect((0..<recorder.retained).contains { recorder.retainedRecord($0).actualVblank > 0 })
        #expect(output.commitsMade > 0)
    }

    /// A headless output presents on commit with no hardware clock; snapping
    /// to the nominal grid keeps the estimate honest instead of ratcheting.
    @Test func aClocklessBackendStillPacesAtItsNominalRate() throws {
        let session = try WlrootsSession(headlessOutputs: 1, width: 64, height: 48, refreshMilliHz: 500_000)
        var output = WlrootsOutput(session.outputs[0], session: session)
        var scene = SyntheticScene(surfaces: 4, viewport: (64, 48))
        let recorder = FlightRecorder(capacity: 128)
        var m = Metronome<WlrootsOutput, SyntheticScene>(periodHintNs: output.periodHintNs)
        m.run(frames: 60, output: &output, sink: &scene, recorder: recorder)
        #expect(!output.sawHardwareClock)
        #expect((1_900_000...2_100_000).contains(m.predictor.periodNs), "period \(m.predictor.periodNs)")
    }

    /// A VT switch destroys every DRM output and announces new ones on the
    /// way back (ADE HANDOFF §2.114). The output object survives, detached,
    /// and is re-attached to the new `wlr_output` of the same name, then
    /// draws again.
    @Test func aSessionPauseDetachesAndReattachesTheOutput() throws {
        let session = try WlrootsSession(headlessOutputs: 1, width: 64, height: 48, refreshMilliHz: 1_000_000)
        var output = WlrootsOutput(session.outputs[0], session: session)
        session.onOutputRemoved = { [unowned output] o in if output.isBound(to: o) { output.detach() } }
        session.onOutputAdded = { [unowned output] o in
            if String(cString: o.pointee.name) == output.name { output.attach(o) }
        }
        let name = output.name
        #expect(session.standInVTAway())
        #expect(!output.attached)
        #expect(session.outputs.isEmpty)
        #expect(session.outputsLost == 1)
        // While away, the loop still runs and draws nothing.
        var scene = SyntheticScene(surfaces: 2, viewport: (64, 48))
        var m = Metronome<WlrootsOutput, SyntheticScene>(periodHintNs: output.periodHintNs)
        m.run(frames: 3, output: &output, sink: &scene, recorder: FlightRecorder(capacity: 8))
        #expect(output.commitsMade == 0)

        #expect(session.standInVTBack())
        #expect(output.attached)
        #expect(output.name == name)
        #expect(session.outputsReturned == 1)
        m.run(frames: 6, output: &output, sink: &scene, recorder: FlightRecorder(capacity: 8))
        #expect(output.commitsMade > 0)
    }
}

@Suite struct SceneTests {
    private func scene(_ w: Int32 = 64, _ h: Int32 = 48) -> SurfaceScene {
        SurfaceScene(display: DisplayBox(name: "T", x: 0, y: 0, width: w, height: h), capacity: 16, nodeCapacity: 8)
    }

    @Test func nodesArePaintedByBandThenStacking() throws {
        let s = scene()
        let top = try #require(s.add(.fill(wlr_render_color()), band: .top, x: 0, y: 0, width: 1, height: 1))
        let w1 = try #require(s.add(.fill(wlr_render_color()), band: .windows, x: 0, y: 0, width: 1, height: 1))
        let w2 = try #require(s.add(.fill(wlr_render_color()), band: .windows, x: 0, y: 0, width: 1, height: 1))
        let bg = try #require(s.add(.fill(wlr_render_color()), band: .background, x: 0, y: 0, width: 1, height: 1))
        #expect(s.paintOrder == [bg, w1, w2, top])
        s.raise(w1)
        #expect(s.paintOrder == [bg, w2, w1, top])
        s.lower(w1)
        #expect(s.paintOrder == [bg, w1, w2, top])
        s.place(w1, above: w2)
        #expect(s.paintOrder == [bg, w2, w1, top])
        s.place(w1, above: top)   // another band: refused
        #expect(s.paintOrder == [bg, w2, w1, top])
        s.remove(w2)
        #expect(s.paintOrder == [bg, w1, top])
        #expect(!s.isLive(w2))
    }

    @Test func aFullSceneRefusesRatherThanGrows() {
        let s = scene()
        for _ in 0..<8 { #expect(s.add(.fill(wlr_render_color()), band: .windows, x: 0, y: 0) != nil) }
        #expect(s.add(.fill(wlr_render_color()), band: .windows, x: 0, y: 0) == nil)
    }

    /// Present on damage: a frame that changes nothing is drawn once.
    @Test func anUnchangedSceneIsDrawnOnce() throws {
        let s = scene()
        let n = try #require(s.add(.fill(wlr_render_color(r: 1, g: 0, b: 0, a: 1)), band: .windows,
                                   x: 4, y: 4, width: 10, height: 10))
        #expect(!s.latchAndComposite(now: 0, target: 0).unchanged)
        let again = s.latchAndComposite(now: 0, target: 0)
        #expect(again.unchanged)
        #expect(again.damageArea == 0)
        s.move(n, x: 5, y: 4)
        let moved = s.latchAndComposite(now: 0, target: 0)
        #expect(!moved.unchanged)
        #expect(moved.surfaces == 1 && moved.damageArea == 100)
        s.invalidate()
        #expect(!s.latchAndComposite(now: 0, target: 0).unchanged)
        s.setVisible(n, false)
        #expect(s.latchAndComposite(now: 0, target: 0).surfaces == 0)
    }

    @Test func anInputIsCarriedByTheNextFrameOnly() {
        let s = scene()
        s.noteInput(at: 500)
        s.noteInput(at: 300)
        #expect(s.latchAndComposite(now: 0, target: 0).inputAt == 300, "the earliest input")
        #expect(s.latchAndComposite(now: 0, target: 0).inputAt == 0)
    }

    /// While locked, the lock band and nothing else.
    @Test func lockedShowsOnlyTheLockBand() throws {
        let s = scene()
        _ = try #require(s.add(.fill(wlr_render_color()), band: .windows, x: 0, y: 0, width: 4, height: 4))
        _ = try #require(s.add(.fill(wlr_render_color()), band: .lock, x: 0, y: 0, width: 8, height: 8))
        #expect(s.latchAndComposite(now: 0, target: 0).damageArea == 16)
        s.locked = true
        #expect(s.latchAndComposite(now: 0, target: 0).damageArea == 64)
    }

    /// The scene draws what it latched, in order, on real wlroots: a red
    /// texture under a translucent-free blue fill, over the desktop colour.
    @Test func theCaptureShowsWhatTheSceneDrew() throws {
        let session = try WlrootsSession(headlessOutputs: 1, width: 64, height: 48, refreshMilliHz: 60_000)
        let output = WlrootsOutput(session.outputs[0], session: session)
        let s = scene()
        output.scene = s
        let red = try solidTexture(session, w: 4, h: 4, argb: 0xFFFF_0000)
        defer { wlr_texture_destroy(red) }
        _ = try #require(s.add(.texture(red), band: .windows, x: 10, y: 10, width: 20, height: 20))
        _ = try #require(s.add(.fill(wlr_render_color(r: 0, g: 0, b: 1, a: 1)), band: .top,
                               x: 20, y: 20, width: 20, height: 20))
        let cap = try #require(output.captureRGB())
        #expect(cap.width == 64 && cap.height == 48)
        #expect(pixel(cap, 12, 12) == (255, 0, 0), "the texture, stretched over its rectangle")
        #expect(pixel(cap, 25, 25) == (0, 0, 255), "the fill, above it")
        let bg = pixel(cap, 2, 2)
        #expect(bg.2 > bg.0, "the desktop blue")

        s.locked = true
        let locked = try #require(output.captureRGB())
        #expect(pixel(locked, 12, 12) == pixel(locked, 2, 2), "nothing but the lock colour")
    }
}
}
