// SPDX-License-Identifier: BSD-2-Clause
//
// `applicationDockMenu(_:)`: what an application's delegate adds to its Dock
// tile's menu, as the export gives it to the Dock, and choosing an item.

import Testing
import Foundation
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC

@Responder
@MainActor
private final class DockDelegate: NSObject, NSApplicationDelegate {
    var chosen: [String] = []
    var asked = 0
    var items: [(String, Bool)] = [("New Window", true), ("Recent", false)]
    @IBAction func dockAction(_ sender: Any?) { chosen.append((sender as? NSMenuItem)?.title ?? "?") }
    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        asked += 1
        guard !items.isEmpty else { return nil }
        let menu = NSMenu(title: "Dock")
        menu.autoenablesItems = false
        for (title, enabled) in items {
            let item = menu.addItem(withTitle: title, action: "dockAction:", keyEquivalent: "")
            item.target = self
            item.isEnabled = enabled
        }
        menu.addItem(.separator())
        let sub = NSMenuItem(title: "More", action: nil, keyEquivalent: "")
        sub.submenu = NSMenu(title: "More")
        let inner = sub.submenu!.addItem(withTitle: "Deeper", action: "dockAction:", keyEquivalent: "")
        inner.target = self
        menu.addItem(sub)
        return menu
    }
}

@MainActor
private func exporting(_ delegate: DockDelegate, _ body: (MenuExport) throws -> Void) throws {
    _ = freshApp()
    withdrawMenus()
    NSApp.delegate = delegate
    NSApp.mainMenu = NSMenu(title: "Main")   // makes the export; nothing is published
    defer { withdrawMenus(); NSApp.delegate = nil }
    try body(try #require(NSApp._menuExport))
}

@MainActor @Suite(.serialized) struct DockMenuTests {
    @Test func theDelegatesMenuBecomesVerbsInOrderWithEnablement() throws {
        let d = DockDelegate()
        try exporting(d) { export in
            let menu = try #require(export.applicationDockMenu())
            let commands = menu.items.flatMap { item -> [Command] in
                switch item {
                case .command(let c): return [c]
                case .submenu(let sub): return sub.items.compactMap { if case .command(let c) = $0 { return c } else { return nil } }
                case .separator: return []
                }
            }
            #expect(commands.map(\.verb) == ["dock.0", "dock.1", "dock.2"])
            #expect(commands.map(\.title) == ["New Window", "Recent", "Deeper"])
            #expect(menu.items.contains { if case .separator = $0 { true } else { false } })
            #expect(export.applicationDockValidate(commands[0]) == .enabled)
            #expect(export.applicationDockValidate(commands[1]) != .enabled, "a disabled item stays disabled")
            #expect(d.asked == 1, "asked of the delegate once for each request")
        }
    }

    @Test func choosingAnItemSendsItsActionOnATurnOfTheLoop() throws {
        let d = DockDelegate()
        try exporting(d) { export in
            _ = export.applicationDockMenu()
            #expect(export.applicationDockPerform(verb: "dock.2") == .ok(nil))
            var done = false
            _onNextLoopTurn { done = true }
            let deadline = Date(timeIntervalSinceNow: 0.5)
            while !done, Date() < deadline { _ = RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.002)) }
            #expect(d.chosen == ["Deeper"])
            #expect(export.applicationDockPerform(verb: "dock.7") == .refused("that item is no longer in the menu"))
            #expect(d.chosen == ["Deeper"])
        }
    }

    @Test func noMenuMeansNoVerbsAndOldVerbsChooseNothing() throws {
        let d = DockDelegate()
        try exporting(d) { export in
            _ = export.applicationDockMenu()
            d.items = []
            #expect(export.applicationDockMenu() == nil)
            if case .ok = export.applicationDockPerform(verb: "dock.0") { Issue.record("a verb of a menu that went ran") }
            #expect(d.chosen.isEmpty)
        }
    }

    @Test func anApplicationWithNoDelegateOrNoMethodAddsNothing() throws {
        _ = freshApp()
        withdrawMenus()
        NSApp.mainMenu = NSMenu(title: "Main")
        defer { withdrawMenus() }
        #expect(try #require(NSApp._menuExport).applicationDockMenu() == nil)
    }
}
