// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct UniversalAccessPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.ua.\(UUID().uuidString)") }

    @Test func theDefaultsAreTheReferences() {
        let m = UniversalAccessModel(store())
        // accessibility-1: only text-to-speech is checked.
        #expect(!m.shortcuts && !m.assistiveDevices && m.speech)
        #expect(!m.zoom && !m.whiteOnBlack && !m.grayscale && !m.flashScreen)
        #expect(!m.stickyKeys && !m.slowKeys && !m.mouseKeys && m.stickyBeep && m.stickyShow && m.slowClick)
        // The sliders sit at the middle in accessibility-3 and -4.
        #expect(m.slowDelay == 2 && m.initialDelay == 2 && m.maxSpeed == 5)
    }

    @Test func aModelRoundTripsThroughTheStore() {
        let s = store()
        var m = UniversalAccessModel()
        m.shortcuts = true; m.assistiveDevices = true; m.speech = false; m.zoom = true; m.whiteOnBlack = true
        m.grayscale = true; m.flashScreen = true; m.stickyKeys = true; m.stickyBeep = false; m.stickyShow = false
        m.slowKeys = true; m.slowClick = false; m.slowDelay = 4; m.mouseKeys = true; m.initialDelay = 0; m.maxSpeed = 10
        m.write(to: s)
        #expect(UniversalAccessModel(s) == m)
        #expect(s.int(UniversalAccessKeys.slowDelay, default: 0) == 100)
    }

    @Test func aStoredNumberFindsTheNearestStop() {
        let s = store()
        s.set(310, for: UniversalAccessKeys.slowDelay)
        s.set(5000, for: UniversalAccessKeys.mouseInitialDelay)
        s.set(-3, for: UniversalAccessKeys.mouseMaxSpeed)
        let m = UniversalAccessModel(s)
        #expect(m.slowDelay == 2 && m.initialDelay == 4 && m.maxSpeed == 0)
    }

    @Test func theBigButtonsChangeTheirWordsAndSave() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = UniversalAccessPane(store: s)
        pane.ensureMainView()
        let zoom = try #require(pane.bigButton("zoom"))
        #expect(zoom.title == "Turn On Zoom" && pane.bigButton("zoomOptions")?.isEnabled == false)
        NSApp.sendAction(Selector("bigButton:"), to: pane, from: zoom)
        #expect(zoom.title == "Turn Off Zoom" && pane.bigButton("zoomOptions")?.isEnabled == true)
        #expect(UniversalAccessModel(s).zoom)
        NSApp.sendAction(Selector("bigButton:"), to: pane, from: pane.bigButton("whiteOnBlack"))
        #expect(pane.bigButton("whiteOnBlack")?.title == "Switch to Black on White")
        NSApp.sendAction(Selector("bigButton:"), to: pane, from: pane.bigButton("grayscale"))
        #expect(pane.bigButton("grayscale")?.title == "Set Display to Color")
        let m = UniversalAccessModel(s)
        #expect(m.whiteOnBlack && m.grayscale)
        // And back.
        NSApp.sendAction(Selector("bigButton:"), to: pane, from: zoom)
        #expect(zoom.title == "Turn On Zoom" && !UniversalAccessModel(s).zoom)
    }

    @Test func theSwitchesRadiosAndSlidersAreSaved() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = UniversalAccessPane(store: s)
        pane.ensureMainView()
        let shortcuts = try #require(pane.checkbox("shortcuts"))
        shortcuts.state = .on
        NSApp.sendAction(Selector("switchChanged:"), to: pane, from: shortcuts)
        let speech = try #require(pane.checkbox("speech"))
        speech.state = .off
        NSApp.sendAction(Selector("switchChanged:"), to: pane, from: speech)
        let flash = try #require(pane.checkbox("flashScreen"))
        flash.state = .on
        NSApp.sendAction(Selector("switchChanged:"), to: pane, from: flash)
        // Radios: On is the first.
        NSApp.sendAction(Selector("stickyChosen:"), to: pane, from: pane.stickyButtons[0])
        #expect(pane.stickyButtons.map { $0.state == .on } == [true, false])
        NSApp.sendAction(Selector("mouseChosen:"), to: pane, from: pane.mouseButtons[0])
        NSApp.sendAction(Selector("slowChosen:"), to: pane, from: pane.slowButtons[1])
        let slider = try #require(pane.slider("maxSpeed"))
        slider.doubleValue = 8
        NSApp.sendAction(Selector("sliderChanged:"), to: pane, from: slider)
        let m = UniversalAccessModel(s)
        #expect(m.shortcuts && !m.speech && m.flashScreen && m.stickyKeys && m.mouseKeys && !m.slowKeys)
        #expect(UniversalAccessModel.speeds[m.maxSpeed] == 650)
    }

    @Test func theLinksAskForTheirPanes() {
        _ = NSApplication.shared
        let pane = UniversalAccessPane(store: store())
        pane.ensureMainView()
        var asked: [String] = []
        pane.openPane = { asked.append($0) }
        NSApp.sendAction(Selector("openSound:"), to: pane, from: nil)
        NSApp.sendAction(Selector("openKeyboard:"), to: pane, from: nil)
        #expect(asked == ["sound", "keyboard"])
    }

    @Test func aSceneCanAskForATab() {
        _ = NSApplication.shared
        let pane = UniversalAccessPane(store: store())
        pane.selectTab(3)
        #expect(pane.tabs?.selectedTabViewItem?.label == "Mouse")
    }
}
