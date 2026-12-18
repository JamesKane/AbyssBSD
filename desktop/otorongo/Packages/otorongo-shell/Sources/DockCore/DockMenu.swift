// SPDX-License-Identifier: BSD-2-Clause
//
// What a tile's menu offers: held down, or pressed with the other button
// (PHASE4 S3.6). Its windows, then what can be done with the application.
// "Show In Finder" isn't there yet. The Finder's own tile offers neither to
// quit it nor to take it out. No 10.2 reference shows a Dock
// menu: refcheck/dock-menu.md.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC

package enum DockCommand: Equatable, Sendable {
    case window(UInt32)
    case open, quit, keep, remove
    /// An item the application itself added (`applicationDockMenu`), by its verb.
    case application(String)
}

/// What a running application added to its tile's menu: the tree, and which
/// commands can be chosen now. Verbs are the application's own.
package struct DockApplicationMenu: Equatable, Sendable {
    package var menu: Menu
    package var enablement: [String: Enablement]
    package init(menu: Menu, enablement: [String: Enablement] = [:]) { self.menu = menu; self.enablement = enablement }
}

@MainActor
package struct DockMenu {
    package let menu: NSMenu
    private let commands: [ObjectIdentifier: DockCommand]

    /// Nil for a tile with nothing to offer (the Trash).
    package init?(for tile: DockTile, extras: DockApplicationMenu? = nil) {
        guard tile.kind == .application else { return nil }
        var commands: [ObjectIdentifier: DockCommand] = [:]
        // The application's own items come first, then a separator.
        var top: [NSMenuItem] = []
        if let extras, tile.isRunning {
            func items(of menu: Menu) -> [NSMenuItem] {
                menu.items.map { entry in
                    switch entry {
                    case .separator:
                        return .separator()
                    case .command(let c):
                        let item = NSMenuItem(title: c.title, action: nil, keyEquivalent: "")
                        item.state = c.state == .on ? .on : c.state == .mixed ? .mixed : .off
                        item.isEnabled = extras.enablement[c.verb].map { $0 == .enabled } ?? true
                        commands[ObjectIdentifier(item)] = .application(c.verb)
                        return item
                    case .submenu(let sub):
                        let item = NSMenuItem(title: sub.title, action: nil, keyEquivalent: "")
                        let inner = NSMenu(title: sub.title)
                        inner.autoenablesItems = false
                        for i in items(of: sub) { inner.addItem(i) }
                        item.submenu = inner
                        return item
                    }
                }
            }
            top = items(of: extras.menu)
            while top.last?.isSeparatorItem == true { top.removeLast() }
        }
        var rows: [(String, DockCommand)?] = tile.windows.map {
            ($0.title.isEmpty ? tile.name : $0.title, .window($0.id))
        }
        if !rows.isEmpty { rows.append(nil) }
        // The Finder stays, and doesn't quit.
        let finder = tile.identifier == finderIdentifier
        // Only what `lsd` knows can be kept, or started again.
        if !tile.identifier.isEmpty, !finder {
            rows.append(tile.isKept ? ("Remove from Dock", .remove) : ("Keep in Dock", .keep))
        }
        if tile.isRunning {
            if !finder { rows.append(("Quit", .quit)) }
        } else if !tile.identifier.isEmpty {
            rows.append(("Open", .open))
        }
        if rows.last.map({ $0 == nil }) == true { rows.removeLast() }
        guard !rows.isEmpty || !top.isEmpty else { return nil }
        let menu = NSMenu(title: tile.name)
        menu.autoenablesItems = false
        for item in top { menu.addItem(item) }
        if !top.isEmpty, !rows.isEmpty { menu.addItem(.separator()) }
        for row in rows {
            guard let (title, command) = row else { menu.addItem(.separator()); continue }
            let item = menu.addItem(withTitle: title, action: nil, keyEquivalent: "")
            commands[ObjectIdentifier(item)] = command
        }
        self.menu = menu
        self.commands = commands
    }

    package func command(of item: NSMenuItem) -> DockCommand? { commands[ObjectIdentifier(item)] }
}
