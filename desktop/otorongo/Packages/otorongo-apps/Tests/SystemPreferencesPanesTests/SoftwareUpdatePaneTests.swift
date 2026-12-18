// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct SoftwareUpdatePaneTests {
    @Test func bothTabsSayUpdatesAreNotAvailable() {
        _ = NSApplication.shared
        let pane = SoftwareUpdatePane()
        pane.ensureMainView()
        #expect(pane.tabs?.tabViewItems.map(\.label) == SoftwareUpdateModel.tabs)
        #expect(pane.messages.map(\.stringValue) == [SoftwareUpdateModel.notAvailable, SoftwareUpdateModel.noneInstalled])
        #expect(pane.checkNow?.isEnabled == false && pane.automatically?.isEnabled == false)
        pane.selectTab(1)
        #expect(pane.tabs?.selectedTabViewItem?.label == "Installed Updates")
    }
}
