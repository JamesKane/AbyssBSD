// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct DisplaysPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.displays.\(UUID().uuidString)") }
    let modes = [DisplayMode(800, 600), DisplayMode(1024, 768), DisplayMode(1280, 1024)]

    @Test func theDefaultsAreWhatTheReferenceShows() {
        let m = DisplaysModel(store())
        #expect(m.modes == [DisplaysModel.fallbackMode] && m.selectedMode == 0)
        #expect(m.depth == 32 && m.recommendedOnly && !m.inMenuBar && m.profile == 0)
        // One rate only: the pop-up is disabled, as in display-1.
        #expect(!m.canChooseRefresh)
        #expect(DisplayMode(1024, 768).title == "1024 x 768")
    }

    @Test func aModelRoundTripsThroughTheStore() {
        let s = store()
        var m = DisplaysModel(modes: modes)
        m.selectedMode = 2; m.depth = 16; m.recommendedOnly = false; m.inMenuBar = true; m.profile = 2
        m.write(to: s)
        #expect(DisplaysModel(s, modes: modes) == m)
    }

    @Test func aSavedModeThatIsGoneFallsBackToTheFirst() {
        let s = store()
        s.set("1600x1200", for: DisplaysKeys.resolution)
        s.set(24, for: DisplaysKeys.colors)
        s.set(99, for: DisplaysKeys.profile)
        let m = DisplaysModel(s, modes: modes)
        #expect(m.selectedMode == 0 && m.depth == 32 && m.profile == DisplaysModel.profiles.count - 1)
    }

    @Test func choosingInThePaneIsSavedAndTheModeIsNotApplied() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = DisplaysPane(store: s, modes: modes)
        pane.ensureMainView()
        let list = try #require(pane.resolutionList)
        list.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        #expect(DisplaysModel(s, modes: modes).selectedMode == 1)

        let colors = try #require(pane.colors)
        colors.selectItem(at: 0)
        NSApp.sendAction(Selector("colorsChanged:"), to: pane, from: colors)
        #expect(DisplaysModel(s, modes: modes).depth == 16)

        let rec = try #require(pane.recommended)
        rec.state = .off
        NSApp.sendAction(Selector("recommendedChanged:"), to: pane, from: rec)
        let bar = try #require(pane.menuBar)
        bar.state = .on
        NSApp.sendAction(Selector("menuBarChanged:"), to: pane, from: bar)
        let saved = DisplaysModel(s, modes: modes)
        #expect(!saved.recommendedOnly && saved.inMenuBar)
        // The refresh pop-up has one rate, so it is disabled.
        #expect(pane.refresh?.isEnabled == false)
    }

    @Test func theColorTabKeepsItsProfile() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = DisplaysPane(store: s, modes: modes)
        pane.ensureMainView()
        pane.selectTab(1)
        #expect(pane.tabView?.selectedTabViewItem?.label == "Color")
        let list = try #require(pane.profileList)
        #expect(list.selectedRow == 0)
        list.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: false)
        #expect(DisplaysModel(s, modes: modes).profile == 2)
        // Calibrate is there and does nothing yet.
        NSApp.sendAction(Selector("calibrate:"), to: pane, from: pane.calibrateButton)
    }
}
