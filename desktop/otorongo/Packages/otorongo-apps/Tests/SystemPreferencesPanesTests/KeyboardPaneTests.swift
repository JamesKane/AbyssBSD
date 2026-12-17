// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct KeyboardPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.keyboard.\(UUID().uuidString)") }

    @Test func theDefaultsPutTheKnobsWhereTheReferenceHasThem() {
        let m = KeyboardModel(store())
        // keyboard-1: rate at 5 of 6, delay at 4 of 6; access off.
        #expect(m.rateStep == 5 && m.delayStep == 4 && !m.fullAccess && !m.allControls)
    }

    @Test func aModelRoundTripsThroughTheStore() {
        let s = store()
        var m = KeyboardModel()
        m.rateStep = 1; m.delayStep = 0; m.fullAccess = true; m.allControls = true
        m.write(to: s)
        #expect(KeyboardModel(s) == m)
        #expect(s.int(KeyboardKeys.repeatInterval, default: 0) == 60)
        #expect(s.int(KeyboardKeys.initialDelay, default: -1) == 0)
        #expect(s.int(KeyboardKeys.uiMode, default: 0) == 3)
    }

    @Test func theChoiceOfControlsSurvivesAccessBeingOff() {
        let s = store()
        var m = KeyboardModel()
        m.allControls = true
        m.write(to: s)
        #expect(s.int(KeyboardKeys.uiMode, default: -1) == 0)
        #expect(KeyboardModel(s).allControls)
    }

    @Test func anOutsideValueFindsTheNearestTick() {
        let s = store()
        s.set(7, for: KeyboardKeys.repeatInterval)        // between 6 and 12
        s.set(40, for: KeyboardKeys.initialDelay)         // nearest 35
        let m = KeyboardModel(s)
        #expect(m.rateStep == 4 && m.delayStep == 4)
        s.set(-3, for: KeyboardKeys.initialDelay)         // off
        #expect(KeyboardModel(s).delayStep == 0)
    }

    @Test func theSlidersAndBoxesSaveAtOnce() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = KeyboardPane(store: s)
        pane.ensureMainView()
        let rate = try #require(pane.rateSlider), delay = try #require(pane.delaySlider)
        #expect(rate.doubleValue == 5 && delay.doubleValue == 4)
        rate.doubleValue = 2
        NSApp.sendAction(Selector("rateChanged:"), to: pane, from: rate)
        delay.doubleValue = 0
        NSApp.sendAction(Selector("delayChanged:"), to: pane, from: delay)
        #expect(KeyboardModel(s).rateStep == 2 && KeyboardModel(s).delayStep == 0)

        pane.selectTab(1)
        #expect(pane.tabView?.selectedTabViewItem?.label == "Full Keyboard Access")
        let box = try #require(pane.accessBox)
        box.state = .on
        NSApp.sendAction(Selector("accessChanged:"), to: pane, from: box)
        NSApp.sendAction(Selector("highlightChosen:"), to: pane, from: pane.highlightButtons[1])
        #expect(pane.highlightButtons.map { $0.state == .on } == [false, true])
        let saved = KeyboardModel(s)
        #expect(saved.fullAccess && saved.allControls)
        #expect(s.int(KeyboardKeys.uiMode, default: 0) == 3)
    }
}
