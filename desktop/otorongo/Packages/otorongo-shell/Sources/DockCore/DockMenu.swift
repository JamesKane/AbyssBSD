// SPDX-License-Identifier: BSD-2-Clause
//
// What a tile's menu offers: held down, or pressed with the other button
// (PHASE4 S3.6). Aqua Human Interface Guidelines (2002), "Dock Menus": "The
// menu lists the application's open windows and contains the Show In Finder
// and Quit commands. If the tile has not been permanently added to the Dock,
// the command Keep In Dock also appears"; an application's own items go
// "above the standard Dock menu items". Its Figure 3-2 (iTunes) shows the
// order: the windows, a separator, the application's items, a separator,
// Show In Finder and Quit (refcheck/dock-menu.md). The Finder's own tile
// offers neither to quit it nor to take it out, nor to show itself.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC

package enum DockCommand: Equatable, Sendable {
    case window(UInt32)
    case open, quit, keep, remove, showInFinder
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
        // What the application itself adds (Figure 3-2: between its windows
        // and the Dock's own items).
        var own: [NSMenuItem] = []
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
            own = items(of: extras.menu)
            while own.first?.isSeparatorItem == true { own.removeFirst() }
            while own.last?.isSeparatorItem == true { own.removeLast() }
        }
        func row(_ title: String, _ command: DockCommand) -> NSMenuItem {
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            commands[ObjectIdentifier(item)] = command
            return item
        }
        let windows = tile.windows.map { row($0.title.isEmpty ? tile.name : $0.title, .window($0.id)) }
        // The Finder stays, doesn't quit, and is not shown in itself.
        let finder = tile.identifier == finderIdentifier
        // Only what `lsd` knows can be kept, shown or started again.
        let known = !tile.identifier.isEmpty && !finder
        var standard: [NSMenuItem] = []
        if known {
            standard.append(tile.isKept ? row("Remove from Dock", .remove) : row("Keep In Dock", .keep))
            standard.append(row("Show In Finder", .showInFinder))
        }
        if tile.isRunning {
            if !finder { standard.append(row("Quit", .quit)) }
        } else if !tile.identifier.isEmpty {
            standard.append(row("Open", .open))
        }
        let groups = [windows, own, standard].filter { !$0.isEmpty }
        guard !groups.isEmpty else { return nil }
        let menu = NSMenu(title: tile.name)
        menu.autoenablesItems = false
        for (n, group) in groups.enumerated() {
            if n > 0 { menu.addItem(.separator()) }
            for item in group { menu.addItem(item) }
        }
        self.menu = menu
        self.commands = commands
    }

    package func command(of item: NSMenuItem) -> DockCommand? { commands[ObjectIdentifier(item)] }
}
