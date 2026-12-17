// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct SoundPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.sound.\(UUID().uuidString)") }

    @Test func defaultsAndClamping() {
        let s = store()
        #expect(SoundModel(s) == SoundModel())
        s.set(7.5, for: SoundKeys.volume)
        #expect(SoundModel(s).volume == 1)
        s.set(-1.0, for: SoundKeys.volume)
        #expect(SoundModel(s).volume == 0)
        #expect(SoundModel.clamp(.nan) == 0.5)
    }

    @Test func aModelRoundTrips() {
        let s = store()
        var m = SoundModel()
        m.volume = 0.25; m.muted = true
        m.write(to: s)
        #expect(SoundModel(s) == m)
    }

    @Test func theSliderAndTheMuteBoxAreSaved() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = SoundPane(store: s)
        pane.ensureMainView()
        let slider = try #require(pane.slider)
        slider.doubleValue = 0.8
        NSApp.sendAction(Selector("volumeChanged:"), to: pane, from: slider)
        #expect(SoundModel(s).volume == 0.8)
        let box = try #require(pane.muteBox)
        box.state = .on
        NSApp.sendAction(Selector("muteChanged:"), to: pane, from: box)
        #expect(SoundModel(s).muted)
        #expect(pane.tabs?.numberOfTabViewItems == 3)
    }

    @Test func theSavedValuesShowWhenTheViewIsMade() throws {
        _ = NSApplication.shared
        let s = store()
        SoundModel(volume: 0.3, muted: true).write(to: s)
        let pane = SoundPane(store: s)
        pane.ensureMainView()
        #expect(pane.slider?.doubleValue == 0.3 && pane.muteBox?.state == .on)
    }
}

extension SoundModel {
    init(volume: Double, muted: Bool) { self.init(); self.volume = volume; self.muted = muted }
}
