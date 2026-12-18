// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct DesktopPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.desktop.\(UUID().uuidString)") }

    @Test func theDefaults() {
        let m = DesktopModel(store())
        #expect(m.collection == 0 && m.path.isEmpty && !m.changes && m.interval == 0 && !m.random)
        #expect(m.caption == "Apple Background Pictures")
    }

    @Test func aModelRoundTripsThroughTheStore() {
        let s = store()
        var m = DesktopModel()
        m.choose(folder: "/home/me/Pictures/Trip")
        m.changes = true; m.interval = 4; m.random = true
        m.write(to: s)
        #expect(DesktopModel(s) == m)
        #expect(m.caption == "Trip")
        #expect(DesktopModel.collections[m.collection] == "Pictures Folder")
        #expect(s.int(DesktopKeys.interval, default: -9) == 900)
    }

    @Test func wakingFromSleepIsStoredAsMinusOne() {
        let s = store()
        var m = DesktopModel()
        m.interval = DesktopModel.intervals.count - 1
        m.write(to: s)
        #expect(s.int(DesktopKeys.interval, default: 0) == -1)
        #expect(DesktopModel(s).interval == m.interval)
    }

    @Test func theControlsSaveAtOnce() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = DesktopPane(store: s)
        pane.chooseFolder = { "/data/Wallpapers" }
        pane.ensureMainView()
        let schedule = try #require(pane.intervalPopUp)
        #expect(!schedule.isEnabled)
        let change = try #require(pane.changeCheckbox)
        change.state = .on
        NSApp.sendAction(Selector("changeToggled:"), to: pane, from: change)
        #expect(schedule.isEnabled && pane.randomCheckbox?.isEnabled == true)
        schedule.selectItem(at: 3)
        NSApp.sendAction(Selector("intervalChanged:"), to: pane, from: schedule)
        let random = try #require(pane.randomCheckbox)
        random.state = .on
        NSApp.sendAction(Selector("randomToggled:"), to: pane, from: random)
        let m = DesktopModel(s)
        #expect(m.changes && m.random && DesktopModel.intervals[m.interval] == 300)
        // The collection list.
        pane.list.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        #expect(DesktopModel(s).collection == 1)
        // A chosen folder becomes the Pictures Folder collection and names the well.
        NSApp.sendAction(Selector("chooseFolderClicked:"), to: pane, from: nil)
        #expect(DesktopModel(s).path == "/data/Wallpapers" && pane.list.selectedRow == 4)
        #expect(pane.caption?.stringValue == "Wallpapers")
        // A collection of the theme's own forgets the folder.
        pane.list.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: false)
        #expect(DesktopModel(s).path.isEmpty && pane.caption?.stringValue == "Abstract")
    }

    @Test func aCancelledChooserChangesNothing() {
        _ = NSApplication.shared
        let s = store()
        let pane = DesktopPane(store: s)
        pane.chooseFolder = { nil }
        pane.ensureMainView()
        NSApp.sendAction(Selector("chooseFolderClicked:"), to: pane, from: nil)
        #expect(DesktopModel(s).path.isEmpty)
    }
}
