// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct DockPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.dock.\(UUID().uuidString)") }

    @Test func theDefaultsAreJaguars() {
        let m = DockModel(store())
        #expect(m.tileSize == 64 && !m.magnification && m.largeSize == 128 && m.position == 1 && m.effect == 0)
        #expect(m.animatesLaunch && !m.autohides)
    }

    @Test func aModelRoundTripsUnderJaguarsKeys() {
        let s = store()
        var m = DockModel()
        m.tileSize = 40; m.magnification = true; m.largeSize = 90; m.position = 2; m.effect = 1
        m.animatesLaunch = false; m.autohides = true
        m.write(to: s)
        #expect(DockModel(s) == m)
        #expect(s.string("orientation", default: "") == "right")
        #expect(s.string("mineffect", default: "") == "scale")
        #expect(s.int("tilesize", default: 0) == 40 && s.int("largesize", default: 0) == 90)
        #expect(s.bool("magnification", default: false))
    }

    /// What is posted to a running Dock; DockCore's `DockSettingsTests` reads this very line.
    @Test func theLinePostedToTheDockIsTheWholeChoice() {
        var m = DockModel()
        m.tileSize = 40; m.magnification = true; m.largeSize = 90; m.position = 2; m.effect = 1
        m.animatesLaunch = false; m.autohides = true
        #expect(m.encoded == "tilesize=40;magnification=1;largesize=90;orientation=right;mineffect=scale;launchanim=0;autohide=1")
        #expect(DockKeys.changed.rawValue == "org.otorongo.dock.prefchanged")
    }

    @Test func sizesAreClamped() {
        let s = store()
        s.set(5, for: DockKeys.tileSize)
        s.set(900, for: DockKeys.largeSize)
        s.set("top", for: DockKeys.orientation)
        let m = DockModel(s)
        #expect(m.tileSize == 16 && m.largeSize == 128 && m.position == 1)
    }

    @Test func theControlsSaveAtOnce() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = DockPane(store: s)
        pane.ensureMainView()
        let size = try #require(pane.sizeSlider)
        size.doubleValue = 33.4
        NSApp.sendAction(Selector("sizeChanged:"), to: pane, from: size)
        #expect(DockModel(s).tileSize == 33)
        // The magnification slider waits for the check box.
        let mag = try #require(pane.magnificationSlider)
        #expect(!mag.isEnabled)
        let box = try #require(pane.magnificationCheckbox)
        box.state = .on
        NSApp.sendAction(Selector("magnificationChanged:"), to: pane, from: box)
        #expect(mag.isEnabled && DockModel(s).magnification)
        mag.doubleValue = 100
        NSApp.sendAction(Selector("largeChanged:"), to: pane, from: mag)
        #expect(DockModel(s).largeSize == 100)
        NSApp.sendAction(Selector("positionChosen:"), to: pane, from: pane.positionButtons[0])
        #expect(pane.positionButtons.map { $0.state == .on } == [true, false, false])
        #expect(DockModel(s).position == 0)
        let effect = try #require(pane.effectPopUp)
        effect.selectItem(at: 1)
        NSApp.sendAction(Selector("effectChanged:"), to: pane, from: effect)
        let animate = try #require(pane.animateCheckbox)
        animate.state = .off
        NSApp.sendAction(Selector("animateChanged:"), to: pane, from: animate)
        let hide = try #require(pane.autohideCheckbox)
        hide.state = .on
        NSApp.sendAction(Selector("autohideChanged:"), to: pane, from: hide)
        let m = DockModel(s)
        #expect(m.effect == 1 && !m.animatesLaunch && m.autohides)
    }

    @Test func thePaneShowsWhatIsStored() throws {
        _ = NSApplication.shared
        let s = store()
        var m = DockModel()
        m.magnification = true; m.position = 2
        m.write(to: s)
        let pane = DockPane(store: s)
        pane.ensureMainView()
        #expect(pane.magnificationSlider?.isEnabled == true)
        #expect(pane.positionButtons.map { $0.state == .on } == [false, false, true])
    }
}
