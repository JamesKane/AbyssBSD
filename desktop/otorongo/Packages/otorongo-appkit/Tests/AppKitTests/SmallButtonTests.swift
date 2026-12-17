// SPDX-License-Identifier: BSD-2-Clause
//
// The small push button (accessibility-3 "Set Key Repeat…") and the slider's
// thirteenth by-count tick (screensaver-2): AppKit lays out the theme's parts
// as they are drawn directly.

import Testing
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance

@MainActor
@Suite struct SmallButtonTests {
    @Test func aSmallButtonIsTwentyPixelsHighAndDrawsTheSmallPart() {
        let b = NSButton(frame: NSRect(x: 0, y: 0, width: 113, height: 20))
        b.title = "Set Key Repeat…"
        b.controlSize = .small
        let want = renderPart("button.small", PartState(label: "Set Key Repeat…"), 113, 20)
        #expect(worst(render(b), want) <= 1)
        // The regular one is unchanged.
        let r = NSButton(frame: NSRect(x: 0, y: 0, width: 113, height: 23))
        r.title = "Set Key Repeat…"
        #expect(worst(render(r), renderPart("button", PartState(label: "Set Key Repeat…"), 113, 23)) <= 1)
        #expect(NSButtonCell.smallBezelHeight == 20 && NSButtonCell.bezelHeight == 23)
    }

    @Test func aSliderWithThirteenTicksPlacesThemByCount() {
        let s = NSSlider(frame: NSRect(x: 0, y: 0, width: 350, height: 25))
        s.numberOfTickMarks = 13
        s.doubleValue = 0.25
        let want = renderPart("slider", PartState(parameters: ["value": 0.25, "ticks": 1, "tickCount": 13]), 350, 25)
        #expect(worst(render(s), want) <= 1)
    }
}
