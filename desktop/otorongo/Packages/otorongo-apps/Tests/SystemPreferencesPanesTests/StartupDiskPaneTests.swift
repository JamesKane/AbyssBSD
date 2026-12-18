// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

struct FixedFinder: SystemFolderFinder {
    var list: [SystemFolder]
    func folders() -> [SystemFolder] { list }
}

@MainActor
@Suite struct StartupDiskPaneTests {
    let folders = [SystemFolder(name: "This system", path: "/"), SystemFolder(name: "Other", path: "/Volumes/Other")]
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.startup.\(UUID().uuidString)") }

    @Test func theFirstFolderIsChosenAtFirst() {
        let m = StartupDiskModel(folders: folders, store: store())
        #expect(m.selected == "/" && m.selectedIndex == 0)
    }

    @Test func aStoredChoiceIsKeptOnlyIfItIsStillFound() {
        let s = store()
        s.set("/Volumes/Other", for: StartupDiskKeys.selected)
        #expect(StartupDiskModel(folders: folders, store: s).selected == "/Volumes/Other")
        s.set("/Volumes/Gone", for: StartupDiskKeys.selected)
        #expect(StartupDiskModel(folders: folders, store: s).selected == "/")
        #expect(StartupDiskModel(folders: [], store: s).selected == nil)
    }

    @Test func choosingARowIsSaved() {
        _ = NSApplication.shared
        let s = store()
        let pane = StartupDiskPane(store: s, finder: FixedFinder(list: folders))
        pane.ensureMainView()
        #expect(pane.table?.selectedRow == 0 && pane.restartButton?.isEnabled == false)
        pane.selectRow(1)
        #expect(pane.model.selected == "/Volumes/Other")
        #expect(s.string(StartupDiskKeys.selected, default: "") == "/Volumes/Other")
    }

    @Test func theLocalFinderAlwaysHasThisSystem() {
        #expect(LocalSystemFolderFinder().folders().first == SystemFolder(name: "This system", path: "/"))
    }
}
