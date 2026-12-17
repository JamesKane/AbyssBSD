// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesCore

@MainActor
final class SpyPane: NSPreferencePane {
    nonisolated(unsafe) static var log: [String] = []
    let tag: String
    init(_ tag: String) { self.tag = tag; super.init() }
    override func loadMainView() -> NSView { SpyPane.log.append("\(tag) load"); return NSView(frame: NSRect(x: 0, y: 0, width: 595, height: 222)) }
    override func mainViewDidLoad() { SpyPane.log.append("\(tag) loaded") }
    override func willSelect() { SpyPane.log.append("\(tag) willSelect") }
    override func didSelect() { SpyPane.log.append("\(tag) didSelect") }
    override func willUnselect() { SpyPane.log.append("\(tag) willUnselect") }
    override func didUnselect() { SpyPane.log.append("\(tag) didUnselect") }
}

@MainActor
@Suite struct SystemPreferencesTests {
    func controller() -> SystemPreferencesWindowController {
        _ = NSApplication.shared
        let r = PaneRegistry.standard()
        for id in ["general", "dock"] {
            let d = r.pane(id)!
            r.register(PaneDescriptor(id: id, title: d.title, group: d.group, iconName: d.iconName) { SpyPane(id) })
        }
        return SystemPreferencesWindowController(registry: r)
    }

    @Test func theRegistryGroupsPanesAsMenu1Does() {
        let r = PaneRegistry.standard()
        #expect(r.panes(in: .personal).map(\.title) == ["Desktop", "Dock", "General", "International", "Login Items", "My Account", "Screen Effects"])
        #expect(r.panes(in: .hardware).map(\.title) == ["CDs & DVDs", "ColorSync", "Displays", "Energy Saver", "Keyboard", "Mouse", "Sound"])
        #expect(r.panes(in: .internetNetwork).map(\.title) == ["Internet", "Network", "QuickTime", "Sharing"])
        #expect(r.panes(in: .system).map(\.title) == ["Accounts", "Date & Time", "Software Update", "Speech", "Startup Disk", "Universal Access"])
    }

    @Test func showAllHasAnIconForEveryPane() {
        let c = controller()
        #expect(c.showAll.icons.count == c.registry.panes.count)
    }

    @Test func selectingAPaneLoadsItOnceAndTellsItsLifeInOrder() {
        SpyPane.log = []
        let c = controller()
        c.select("general")
        #expect(SpyPane.log == ["general willSelect", "general load", "general loaded", "general didSelect"])
        #expect(c.panel.title == "General" && c.currentID == "general")
        c.select("dock")
        #expect(Array(SpyPane.log.dropFirst(4)) == ["general willUnselect", "dock willSelect", "dock load", "dock loaded", "general didUnselect", "dock didSelect"])
    }

    @Test func aPaneSizesTheWindowAndShowAllRestoresIt() {
        let c = controller()
        c.select("general")
        #expect(c.panel.contentView?.frame.height == 222)
        c.showAllPanes(nil)
        #expect(c.panel.contentView === c.showAll && c.panel.title == "System Preferences" && c.current == nil)
    }

    @Test func theToolbarHasShowAllADividerAndThePanesTheUserKeeps() {
        let c = controller()
        let ids = c.toolbarDefaultItemIdentifiers(NSToolbar(identifier: "x")).map(\.rawValue)
        #expect(ids == ["showAll", NSToolbarItem.Identifier.separator.rawValue, "displays", "sound", "network", "startupDisk"])
    }

    @Test func theToolbarsActionsReachTheControllerThroughTheApplication() {
        let c = controller()
        c.select("general")
        // As the toolbar's items send them: by selector, to the target, through NSApplication.
        #expect(NSApp.sendAction(Selector("showAllPanes:"), to: c, from: nil))
        #expect(c.current == nil)
        let item = NSToolbarItem(itemIdentifier: NSToolbarItem.Identifier("dock"))
        #expect(NSApp.sendAction(Selector("selectPane:"), to: c, from: item))
        #expect(c.currentID == "dock")
    }

    @Test func aPlaceholderSaysSoAndSelectingNothingKnownDoesNothing() {
        let c = controller()
        c.select("nonesuch")
        #expect(c.current == nil)
        c.select("sound")
        #expect(c.current is PlaceholderPane)
    }
}
