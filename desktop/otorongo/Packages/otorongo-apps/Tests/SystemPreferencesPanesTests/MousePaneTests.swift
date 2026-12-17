// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct MousePaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.mouse.\(UUID().uuidString)") }

    @Test func theDefaultsPutTheKnobsWhereTheReferenceHasThem() {
        let m = MouseModel(store())
        // mouse.png: tracking on the fourth of eight ticks, double-click on the seventh.
        #expect(m.trackingStep == 3 && m.doubleClickStep == 6)
    }

    @Test func aModelRoundTripsThroughTheStore() {
        let s = store()
        var m = MouseModel()
        m.trackingStep = 7; m.doubleClickStep = 0
        m.write(to: s)
        #expect(MouseModel(s) == m)
        #expect(s.double(MouseKeys.tracking, default: 0) == 3)
        #expect(s.double(MouseKeys.doubleClick, default: 0) == 1.5)
    }

    @Test func anOutsideValueFindsTheNearestTick() {
        let s = store()
        s.set(0.9, for: MouseKeys.tracking)
        s.set(0.58, for: MouseKeys.doubleClick)
        let m = MouseModel(s)
        #expect(m.trackingStep == 4 && m.doubleClickStep == 4)
    }

    @Test func theSlidersSaveAtOnce() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = MousePane(store: s)
        pane.ensureMainView()
        let t = try #require(pane.trackingSlider), d = try #require(pane.doubleClickSlider)
        #expect(t.doubleValue == 3 && d.doubleValue == 6)
        t.doubleValue = 6
        NSApp.sendAction(Selector("trackingChanged:"), to: pane, from: t)
        d.doubleValue = 1
        NSApp.sendAction(Selector("doubleClickChanged:"), to: pane, from: d)
        let m = MouseModel(s)
        #expect(m.trackingStep == 6 && m.doubleClickStep == 1)
    }

    @Test func aDoubleClickTurnsTheTestBoxOver() throws {
        _ = NSApplication.shared
        let pane = MousePane(store: store())
        pane.ensureMainView()
        let f = try #require(pane.testField)
        var heard = 0
        f.onDoubleClick = { heard += 1 }
        func click(_ n: Int) -> NSEvent {
            NSEvent.mouseEvent(with: .leftMouseDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
                               context: nil, eventNumber: 0, clickCount: n, pressure: 1)!
        }
        f.mouseDown(with: click(1))
        #expect(!f.isHeard && heard == 0)
        f.mouseDown(with: click(2))
        #expect(f.isHeard && heard == 1)
        f.mouseDown(with: click(2))
        #expect(!f.isHeard)
    }
}
