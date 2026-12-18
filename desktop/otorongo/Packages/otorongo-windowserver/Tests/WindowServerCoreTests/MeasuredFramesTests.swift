// SPDX-License-Identifier: BSD-2-Clause
//
// What the effect benches read from the server (oto-effectbench): the frames
// since `beginMeasurement`, how many missed, and the composite cost
// percentiles.

import Testing
@testable import WindowServerCore

extension Wlroots {
@Suite struct MeasuredFramesTests {
    @Test func theMeasuredFramesAreTheOnesSinceBeginMeasurement() throws {
        let h = try Harness()
        h.spin(frames: 12)
        h.server.beginMeasurement()
        #expect(h.server.measuredFrames().frames == 0)
        h.spin(frames: 20)
        let m = h.server.measuredFrames()
        #expect(m.frames == 20)
        #expect(m.missed <= m.frames)
        #expect(m.costP50Ns <= m.costP99Ns)
    }
}
}
