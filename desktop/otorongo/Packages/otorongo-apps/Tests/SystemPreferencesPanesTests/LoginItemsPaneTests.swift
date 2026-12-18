// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
struct FixedChooser: LoginItemChooser {
    var urls: [URL]
    func chooseItems() -> [URL] { urls }
}

@MainActor
@Suite struct LoginItemsPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.loginitems.\(UUID().uuidString)") }

    @Test func theModelKeepsOrderAndRefusesDuplicates() {
        var m = LoginItemsModel()
        let first = m.add("/Applications/Mail.app"), second = m.add("/Applications/Chess.app")
        #expect(first && second)
        let again = m.add("/Applications/Mail.app"), empty = m.add("")
        #expect(!again && !empty)
        #expect(m.paths == ["/Applications/Mail.app", "/Applications/Chess.app"])
        m.remove(at: 0)
        m.remove(at: 7)
        #expect(m.paths == ["/Applications/Chess.app"])
    }

    @Test func theTitleDropsDotApp() {
        #expect(LoginItemsModel.title("/Applications/Mail.app") == "Mail")
        #expect(LoginItemsModel.title("/home/jim/script.sh") == "script.sh")
    }

    @Test func aModelRoundTripsAsAnArrayOfPaths() {
        let s = store()
        var m = LoginItemsModel()
        m.add("/a/One.app"); m.add("/a/Two.app")
        m.write(to: s)
        #expect(LoginItemsModel(s) == m)
        #expect(s.defaults.object(forKey: LoginItemsKeys.items) as? [String] == ["/a/One.app", "/a/Two.app"])
    }

    @Test func addAndRemoveAreSavedAtOnce() {
        _ = NSApplication.shared
        let s = store()
        let urls = [URL(fileURLWithPath: "/a/One.app"), URL(fileURLWithPath: "/a/Two.app"), URL(fileURLWithPath: "/a/One.app")]
        let pane = LoginItemsPane(store: s, chooser: FixedChooser(urls: urls))
        pane.ensureMainView()
        #expect(pane.rowCount == 0 && !pane.canRemove)
        NSApp.sendAction(Selector("addItem:"), to: pane, from: nil)
        #expect(pane.rowCount == 2)
        #expect(LoginItemsModel(s).paths == ["/a/One.app", "/a/Two.app"])
        pane.selectRow(0)
        #expect(pane.canRemove)
        NSApp.sendAction(Selector("removeItem:"), to: pane, from: nil)
        #expect(LoginItemsModel(s).paths == ["/a/Two.app"])
        #expect(pane.rowCount == 1)
    }

    @Test func aCancelledPanelChangesNothing() {
        _ = NSApplication.shared
        let s = store()
        let pane = LoginItemsPane(store: s, chooser: FixedChooser(urls: []))
        pane.ensureMainView()
        NSApp.sendAction(Selector("addItem:"), to: pane, from: nil)
        #expect(pane.rowCount == 0 && s.defaults.object(forKey: LoginItemsKeys.items) == nil)
    }

    @Test func itemsAreRestoredFromTheStore() {
        _ = NSApplication.shared
        let s = store()
        s.defaults.set(["/a/One.app"], forKey: LoginItemsKeys.items)
        let pane = LoginItemsPane(store: s, chooser: FixedChooser(urls: []))
        pane.ensureMainView()
        #expect(pane.rowCount == 1)
    }
}
