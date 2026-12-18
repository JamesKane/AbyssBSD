// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct ScreenEffectsPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.screeneffects.\(UUID().uuidString)") }

    @Test func theDefaultsAreTheReferences() {
        let m = ScreenEffectsModel(store())
        #expect(ScreenEffectsModel.modules[m.module] == "Flurry")
        #expect(m.seconds == 1200 && !m.asksForPassword && m.corners == [0, 0, 0, 0])
    }

    @Test func aModelRoundTripsThroughTheStore() {
        let s = store()
        var m = ScreenEffectsModel()
        m.module = 5; m.stop = 7; m.asksForPassword = true; m.corners = [1, 2, 0, 1]
        m.write(to: s)
        #expect(ScreenEffectsModel(s) == m)
        #expect(s.int(ScreenEffectsKeys.idleTime, default: -1) == 2400)
        #expect(s.string(ScreenEffectsKeys.module, default: "") == "Forest")
    }

    @Test func theSliderStopsAreFiveMinutesApartAndEndInNever() {
        var m = ScreenEffectsModel()
        m.stop = 0
        #expect(m.seconds == 300)
        m.stop = 11
        #expect(m.seconds == 3600)
        m.stop = 12
        #expect(m.seconds == 0)
        #expect(ScreenEffectsModel.stop(forSeconds: 0) == 12)
        #expect(ScreenEffectsModel.stop(forSeconds: 99999) == 12)
        #expect(ScreenEffectsModel.stop(forSeconds: 1) == 0)
        #expect(ScreenEffectsModel.stop(forSeconds: 3600) == 11)
        for stop in 0..<ScreenEffectsModel.stops {
            var n = ScreenEffectsModel(); n.stop = stop
            #expect(ScreenEffectsModel.stop(forSeconds: n.seconds) == stop)
        }
    }

    @Test func storedValuesOutOfRangeAreClamped() {
        let s = store()
        s.set(9, for: ScreenEffectsKeys.corners[0])
        s.set("Unknown", for: ScreenEffectsKeys.module)
        let m = ScreenEffectsModel(s)
        #expect(m.corners[0] == 2 && m.module == 1)
    }

    @Test func theControlsSaveAtOnce() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = ScreenEffectsPane(store: s)
        pane.ensureMainView()
        // The list.
        pane.list.selectRowIndexes(IndexSet(integer: 3), byExtendingSelection: false)
        #expect(ScreenEffectsModel(s).module == 3)
        // The slider, by the action.
        let slider = try #require(pane.slider)
        slider.doubleValue = 6
        NSApp.sendAction(Selector("idleChanged:"), to: pane, from: slider)
        #expect(ScreenEffectsModel(s).seconds == 2100)
        // The password radios.
        NSApp.sendAction(Selector("passwordChosen:"), to: pane, from: pane.passwordButtons[1])
        #expect(pane.passwordButtons.map { $0.state == .on } == [false, true])
        #expect(ScreenEffectsModel(s).asksForPassword)
        // A corner reports its mode (a click goes round: empty, check, minus).
        let box = pane.cornerBoxes[2]
        box.onChange(1)
        #expect(ScreenEffectsModel(s).corners == [0, 0, 1, 0])
    }

    @Test func energySaverIsAskedForByName() {
        _ = NSApplication.shared
        let pane = ScreenEffectsPane(store: store())
        pane.ensureMainView()
        var asked: [String] = []
        pane.openPane = { asked.append($0) }
        NSApp.sendAction(Selector("openEnergySaver:"), to: pane, from: nil)
        #expect(asked == ["energySaver"])
    }

    @Test func aSceneCanAskForATab() {
        _ = NSApplication.shared
        let pane = ScreenEffectsPane(store: store())
        pane.selectTab(2)
        #expect(pane.tabs?.selectedTabViewItem?.label == "Hot Corners")
        #expect(pane.mainView?.frame.height == ScreenEffectsPane.height)
    }
}
