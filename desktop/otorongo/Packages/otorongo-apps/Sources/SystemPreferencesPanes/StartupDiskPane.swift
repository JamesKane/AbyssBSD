// SPDX-License-Identifier: BSD-2-Clause
//
// Startup Disk (PHASE6 S2), composed (`refcheck/sysprefs-startupdisk-composed.md`):
// the system folders found, one chosen, as Jaguar lists them. The choice is
// remembered in the defaults. **Restarting from another system is not built**:
// the pane says so, and its Restart button is dimmed.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum StartupDiskKeys {
    public static let selected = "OtoStartupDisk"   // the chosen system folder's path
}

public struct SystemFolder: Equatable, Sendable {
    public var name: String
    public var path: String
    public init(name: String, path: String) { self.name = name; self.path = path }
}

/// Where the system folders are looked for; a test supplies its own.
public protocol SystemFolderFinder {
    func folders() -> [SystemFolder]
}

/// The running system (`/`) and any volume under `/Volumes` that holds a `System` folder.
public struct LocalSystemFolderFinder: SystemFolderFinder {
    public init() {}
    public func folders() -> [SystemFolder] {
        var out = [SystemFolder(name: "This system", path: "/")]
        let fm = FileManager.default
        for v in ((try? fm.contentsOfDirectory(atPath: "/Volumes")) ?? []).sorted() {
            var isDir: ObjCBool = false
            if unsafe fm.fileExists(atPath: "/Volumes/\(v)/System", isDirectory: &isDir), isDir.boolValue {
                out.append(SystemFolder(name: v, path: "/Volumes/\(v)"))
            }
        }
        return out
    }
}

public struct StartupDiskModel: Equatable {
    public static let notBuilt = "Restarting from another system is not built. Your choice is remembered only."
    public var folders: [SystemFolder]
    public var selected: String?

    public init(folders: [SystemFolder], store: PreferenceStore) {
        self.folders = folders
        let saved = store.defaults.string(forKey: StartupDiskKeys.selected)
        selected = folders.contains { $0.path == saved } ? saved : folders.first?.path
    }

    public var selectedIndex: Int? { folders.firstIndex { $0.path == selected } }

    public mutating func select(index: Int) {
        if folders.indices.contains(index) { selected = folders[index].path }
    }

    public func write(to store: PreferenceStore) {
        if let s = selected { store.set(s, for: StartupDiskKeys.selected) }
    }
}

@MainActor
@Responder
public final class StartupDiskPane: NSPreferencePane, NSTableViewDataSource, NSTableViewDelegate {
    public static let height: CGFloat = 300
    public private(set) var model: StartupDiskModel
    public let store: PreferenceStore
    private(set) var table: NSTableView?
    private(set) var restartButton: NSButton?

    public init(store: PreferenceStore = PreferenceStore(), finder: SystemFolderFinder = LocalSystemFolderFinder()) {
        self.store = store
        model = StartupDiskModel(folders: finder.folders(), store: store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        c.label("Select the system you want to use to start up your computer:", [26, 24, 543, 16])
        let t = PanePieces.table(c, columns: [("name", "System", 160), ("path", "Folder", 350)], [26, 48, 543, 140], dataSource: self, delegate: self)
        table = t
        if let i = model.selectedIndex { t.selectRowIndexes(IndexSet(integer: i), byExtendingSelection: false) }
        restartButton = PanePieces.button(c, "Restart\u{2026}", [469, 200, 100, 23], target: nil, action: "restart:")
        restartButton?.isEnabled = false
        PanePieces.note(c, [StartupDiskModel.notBuilt], x: 26, y: 240, width: 543)
        return c
    }

    public func numberOfRows(in tableView: NSTableView) -> Int { model.folders.count }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        guard model.folders.indices.contains(row) else { return nil }
        return tableColumn?.identifier.rawValue == "path" ? model.folders[row].path : model.folders[row].name
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        guard let t = table, t.selectedRow >= 0 else { return }
        model.select(index: t.selectedRow)
        model.write(to: store)
    }

    /// For tests: choose a row as a click would.
    public func selectRow(_ i: Int) { table?.selectRowIndexes(IndexSet(integer: i), byExtendingSelection: false) }
}
