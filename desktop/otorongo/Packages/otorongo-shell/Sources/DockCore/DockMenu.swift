// SPDX-License-Identifier: BSD-2-Clause
//
// What a tile's menu offers: held down, or pressed with the other button
// (PHASE4 S3.6). Its windows, then what can be done with the application.
// "Show In Finder" isn't there yet. The Finder's own tile offers neither to
// quit it nor to take it out. No 10.2 reference shows a Dock
// menu: refcheck/dock-menu.md.

@_spi(Otorongo) import AppKit

package enum DockCommand: Equatable, Sendable {
    case window(UInt32)
    case open, quit, keep, remove
}

@MainActor
package struct DockMenu {
    package let menu: NSMenu
    private let commands: [ObjectIdentifier: DockCommand]

    /// Nil for a tile with nothing to offer (the Trash).
    package init?(for tile: DockTile) {
        guard tile.kind == .application else { return nil }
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
        guard !rows.isEmpty else { return nil }
        let menu = NSMenu(title: tile.name)
        menu.autoenablesItems = false
        var commands: [ObjectIdentifier: DockCommand] = [:]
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
