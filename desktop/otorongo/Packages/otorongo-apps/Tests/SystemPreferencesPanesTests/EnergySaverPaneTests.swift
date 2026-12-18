// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct EnergySaverPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.energy.\(UUID().uuidString)") }

    @Test func theDefaultsAreFifteenMinutesAndTenForTheDisplay() {
        let m = EnergySaverModel(store())
        #expect(m.systemMinutes == 15 && m.displayMinutes == 10)
        #expect(m.separateDisplay && m.diskSleep && !m.restartAfterPowerFailure)
    }

    @Test func theMarksRunFromOneMinuteToNever() {
        #expect(EnergySaverModel.minutes.first == 1 && EnergySaverModel.minutes.last == 0)
        #expect(EnergySaverModel.minutes.count == 16)
        #expect(EnergySaverModel.caption(1) == "1 min" && EnergySaverModel.caption(15) == "15 min")
        #expect(EnergySaverModel.caption(60) == "1 hr" && EnergySaverModel.caption(180) == "3 hrs" && EnergySaverModel.caption(0) == "Never")
    }

    @Test func theDisplayNeverSleepsAfterTheComputer() {
        var m = EnergySaverModel()
        m.setSystem(index: 1)                 // 5 min
        #expect(m.displayIndex == 1)          // pulled down from 10 min
        m.setDisplay(index: 9)                // asks for 60 min
        #expect(m.displayIndex == 1)
        m.setSystem(index: 15)                // never
        m.setDisplay(index: 9)
        #expect(m.displayMinutes == 60)
        m.separateDisplay = false
        #expect(m.displayMinutes == 0)        // follows the computer: never
    }

    @Test func aModelRoundTripsThroughTheStore() {
        let s = store()
        var m = EnergySaverModel()
        m.setSystem(index: 9); m.setDisplay(index: 4)
        m.separateDisplay = false; m.diskSleep = false; m.restartAfterPowerFailure = true
        m.write(to: s)
        #expect(EnergySaverModel(s) == m)
        #expect(s.int(EnergySaverKeys.systemSleep, default: -1) == 60)
    }

    @Test func aStoredValueOffTheScaleFallsBack() {
        let s = store()
        s.set(7, for: EnergySaverKeys.systemSleep)
        #expect(EnergySaverModel(s).systemMinutes == 15)
    }

    @Test func theControlsSaveAtOnce() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = EnergySaverPane(store: s)
        pane.ensureMainView()
        let system = try #require(pane.systemSlider)
        system.doubleValue = 9
        NSApp.sendAction(Selector("sleepChanged:"), to: pane, from: system)
        #expect(EnergySaverModel(s).systemMinutes == 60)
        let display = try #require(pane.displaySlider)
        display.doubleValue = 12              // past the computer's mark: held there
        NSApp.sendAction(Selector("sleepChanged:"), to: pane, from: display)
        #expect(EnergySaverModel(s).displayMinutes == 60)
        #expect(display.doubleValue == 9)
        let separate = try #require(pane.separateBox)
        separate.state = .off
        NSApp.sendAction(Selector("separateChanged:"), to: pane, from: separate)
        #expect(!EnergySaverModel(s).separateDisplay && !display.isEnabled)
        let disk = try #require(pane.diskBox)
        disk.state = .off
        NSApp.sendAction(Selector("diskChanged:"), to: pane, from: disk)
        #expect(!EnergySaverModel(s).diskSleep)
        let restart = try #require(pane.restartBox)
        restart.state = .on
        NSApp.sendAction(Selector("restartChanged:"), to: pane, from: restart)
        #expect(EnergySaverModel(s).restartAfterPowerFailure)
    }

    @Test func theScreenEffectsButtonAsksForThatPane() {
        _ = NSApplication.shared
        let pane = EnergySaverPane(store: store())
        var asked: [String] = []
        pane.openPane = { asked.append($0) }
        NSApp.sendAction(Selector("screenEffects:"), to: pane, from: nil)
        #expect(asked == ["screenEffects"])
    }

    @Test func theOptionsTabCanBeShown() {
        _ = NSApplication.shared
        let pane = EnergySaverPane(store: store())
        pane.ensureMainView()
        pane.selectTab(1)
        #expect(pane.tabs?.selectedTabViewItem === pane.tabs?.tabViewItem(at: 1))
    }
}
