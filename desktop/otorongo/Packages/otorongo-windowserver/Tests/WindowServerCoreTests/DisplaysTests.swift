// SPDX-License-Identifier: BSD-2-Clause
//
// Several outputs: the layout's arithmetic, the scene's projection onto one
// output, and the loop that serves them all. From ADE's DisplaysTests
// (e329b0c2^/381a0bc4), relicensed BSD-2-Clause by the owner. The real-time
// Conductor tests run at high synthetic rates for 150 ms, not ADE's 500 ms.

import Testing
@testable import WindowServerCore

@Suite struct DisplaysTests {
    private let three = DisplayLayout([
        DisplayBox(name: "A", x: 0, y: 0, width: 1024, height: 768),
        DisplayBox(name: "B", x: 1024, y: 0, width: 800, height: 600),
        DisplayBox(name: "C", x: -320, y: 100, width: 320, height: 240),
    ])

    @Test func aRowPlacesOutputsLeftToRight() {
        let l = DisplayLayout.row([("A", 1024, 768), ("B", 800, 600)])
        #expect(l.displays.map(\.x) == [0, 1024])
        #expect(l.main?.name == "A")
        #expect(l.summary == "A 1024x768@0,0 main; B 800x600@1024,0")
    }

    @Test func boundsHoldEveryDisplay() {
        #expect(three.bounds == Rect(x: -320, y: 0, width: 2144, height: 768))
        #expect(DisplayLayout([]).bounds == Rect(x: 0, y: 0, width: 0, height: 0))
    }

    @Test func aPointIsOnADisplayOrInAGap() {
        #expect(three.display(at: 10, 10)?.name == "A")
        #expect(three.display(at: 1024, 0)?.name == "B")
        #expect(three.display(at: -1, 150)?.name == "C")
        #expect(three.display(at: 1500, 700) == nil)
    }

    @Test func thePointerIsKeptOffTheGaps() {
        let (x, y) = three.clamp(1500, 700)
        #expect(three.display(at: x, y)?.name == "B")
        #expect(y == 599)
        #expect(three.clamp(10, 10).0 == 10)
        #expect(three.clamp(5000, 10).0 == 1823)
    }

    @Test func aWindowIsOnTheDisplayHoldingItsCentre() {
        #expect(three.display(for: Rect(x: 900, y: 10, width: 300, height: 200))?.name == "B")
        #expect(three.display(for: Rect(x: 900, y: 10, width: 200, height: 200))?.name == "A")
        #expect(three.display(for: Rect(x: 1300, y: 550, width: 400, height: 400))?.name == "B")
        #expect(three.display(for: Rect(x: 9000, y: 9000, width: 10, height: 10))?.name == "A")
    }

    @Test func anOutputDrawsItsOwnRectangleOfTheLayout() {
        #expect(SurfaceScene.project(Rect(x: 1000, y: 20, width: 100, height: 50), originX: 1024, originY: 0, scale: 1)
                == Rect(x: -24, y: 20, width: 100, height: 50))
        let a = SurfaceScene.project(Rect(x: 1024, y: 0, width: 33, height: 10), originX: 1024, originY: 0, scale: 1.5)
        let b = SurfaceScene.project(Rect(x: 1057, y: 0, width: 33, height: 10), originX: 1024, originY: 0, scale: 1.5)
        #expect(a.x + a.width == b.x, "no seam at a fractional scale")
        #expect(SurfaceScene.project(Rect(x: 10, y: 10, width: 20, height: 20), originX: 0, originY: 0, scale: 2)
                == Rect(x: 20, y: 20, width: 40, height: 40))
    }

    @Test func aRequestIsRefusedInWords() {
        func s(_ n: String, _ w: Int32, _ h: Int32, _ x: Int32, _ y: Int32, scale: Double = 1, on: Bool = true) -> DisplaySetting {
            DisplaySetting(name: n, enabled: on, modeWidth: w, modeHeight: h, refreshMilliHz: 60000, x: x, y: y, scale: scale)
        }
        #expect(s("B", 1024, 768, -1024, 100, scale: 2).box == DisplayBox(name: "B", x: -1024, y: 100, width: 512, height: 384, scale: 2))
        #expect(DisplaysConfig.problems([s("A", 640, 480, 0, 0), s("B", 800, 600, 640, 0)]) == [])
        #expect(DisplaysConfig.problems([s("A", 640, 480, 0, 0), s("B", 800, 600, 600, 0)]) == ["A and B overlap"])
        #expect(DisplaysConfig.problems([s("A", 640, 480, 0, 0), s("B", 1600, 1200, 640, 0, scale: 2)]) == [])
        #expect(DisplaysConfig.problems([]) == ["a configuration must name at least one display"])
    }
}

extension Wlroots {
@Suite(.serialized) struct ConductorTests {
    private func serve(_ c: inout Conductor<SyntheticOutput, SyntheticScene>, forNs ns: UInt64) -> [FlightRecorder] {
        let warm = c.outputs.map { _ in FlightRecorder(capacity: 256) }
        for _ in 0..<10 { c.serveNext(recorders: warm) }
        let recs = c.outputs.map { _ in FlightRecorder(capacity: 4096) }
        let start = Mono.now()
        while Mono.since(start, Mono.now()) < ns { c.serveNext(recorders: recs) }
        return recs
    }

    /// A fast and a slow output on one loop are each served at their own
    /// rate. (A plan re-made every pass starved the slow one entirely.)
    @Test func mixedRatesAreEachServedAtTheirOwn() {
        var c = Conductor(outputs: [SyntheticOutput(periodNs: 5_000_000), SyntheticOutput(periodNs: 2_000_000)],
                          sinks: [SyntheticScene(surfaces: 4, viewport: (640, 480)),
                                  SyntheticScene(surfaces: 4, viewport: (640, 480))])
        let recs = serve(&c, forNs: 150_000_000)
        #expect((25...35).contains(recs[0].retained), "200 Hz made \(recs[0].retained) frames in 150 ms")
        #expect((65...80).contains(recs[1].retained), "500 Hz made \(recs[1].retained) frames in 150 ms")
    }

    /// Equal outputs: none is starved by ties.
    @Test func equalOutputsAreAllServed() {
        var c = Conductor(outputs: (0..<3).map { _ in SyntheticOutput(periodNs: 4_000_000) },
                          sinks: (0..<3).map { _ in SyntheticScene(surfaces: 2, viewport: (320, 240)) })
        let frames = serve(&c, forNs: 150_000_000).map(\.retained)
        #expect((frames.max() ?? 0) - (frames.min() ?? 0) <= 3, "frames per output: \(frames)")
        for f in frames { #expect((32...42).contains(f), "frames per output in 150 ms: \(frames)") }
    }
}
}
