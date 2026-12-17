// SPDX-License-Identifier: BSD-2-Clause
//
// Login Items (PHASE6 S2), composed (`refcheck/sysprefs-loginitems-composed.md`):
// the applications opened when the user logs in, a list with Add and Remove.
// The list is kept in the defaults as an array of paths; the session reads it
// at login. Add asks through the open panel.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum LoginItemsKeys {
    public static let items = "OtoLoginItems"   // [String]: paths, in the order opened
}

public struct LoginItemsModel: Equatable {
    public private(set) var paths: [String]

    public init(paths: [String] = []) { self.paths = paths }

    public init(_ store: PreferenceStore) {
        paths = (store.defaults.object(forKey: LoginItemsKeys.items) as? [String]) ?? []
    }

    public func write(to store: PreferenceStore) { store.defaults.set(paths, forKey: LoginItemsKeys.items) }

    /// Add a path unless it is there; an empty path is no item. Returns whether it was added.
    @discardableResult
    public mutating func add(_ path: String) -> Bool {
        guard !path.isEmpty, !paths.contains(path) else { return false }
        paths.append(path)
        return true
    }

    public mutating func remove(at index: Int) {
        if paths.indices.contains(index) { paths.remove(at: index) }
    }

    /// What the list shows for a path: the file's name without `.app`.
    public static func title(_ path: String) -> String {
        let n = (path as NSString).lastPathComponent
        return n.hasSuffix(".app") ? String(n.dropLast(4)) : n
    }
}

/// How the pane asks for a file to add; a test supplies its own.
@MainActor
public protocol LoginItemChooser {
    func chooseItems() -> [URL]
}

/// The open panel, for applications.
@MainActor
public struct OpenPanelChooser: LoginItemChooser {
    public init() {}
    public func chooseItems() -> [URL] {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.prompt = "Add"
        return panel.runModal() == .OK ? panel.urls : []
    }
}

@MainActor
@Responder
public final class LoginItemsPane: NSPreferencePane, NSTableViewDataSource, NSTableViewDelegate {
    public static let height: CGFloat = 330
    public private(set) var model: LoginItemsModel
    public let store: PreferenceStore
    private let chooser: LoginItemChooser
    private(set) var table: NSTableView?
    private(set) var removeButton: NSButton?

    public init(store: PreferenceStore = PreferenceStore(), chooser: LoginItemChooser = OpenPanelChooser()) {
        self.store = store
        self.chooser = chooser
        model = LoginItemsModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        c.label("These items will open automatically when you log in:", [26, 24, 543, 16])
        table = PanePieces.table(c, columns: [("item", "Item", 170), ("path", "Path", 340)], [26, 50, 543, 190], dataSource: self, delegate: self)
        PanePieces.button(c, "Add\u{2026}", [26, 252, 90, 23], target: self, action: "addItem:")
        removeButton = PanePieces.button(c, "Remove", [122, 252, 90, 23], target: self, action: "removeItem:")
        PanePieces.note(c, ["Items open in this order. Remove takes an item off the list;",
                            "it does not delete the application."], x: 26, y: 287, width: 543)
        updateButtons()
        return c
    }

    func save() { model.write(to: store) }

    func updateButtons() { removeButton?.isEnabled = (table?.selectedRow ?? -1) >= 0 }

    @IBAction public func addItem(_ sender: Any?) {
        var changed = false
        for u in chooser.chooseItems() where model.add(u.path) { changed = true }
        if changed { save(); table?.reloadData() }
    }

    @IBAction public func removeItem(_ sender: Any?) {
        guard let t = table, t.selectedRow >= 0 else { return }
        model.remove(at: t.selectedRow)
        save()
        t.reloadData()
        updateButtons()
    }

    public func numberOfRows(in tableView: NSTableView) -> Int { model.paths.count }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        guard model.paths.indices.contains(row) else { return nil }
        return tableColumn?.identifier.rawValue == "path" ? model.paths[row] : LoginItemsModel.title(model.paths[row])
    }

    public func tableViewSelectionDidChange(_ notification: Notification) { updateButtons() }

    /// For tests.
    public var rowCount: Int { table?.numberOfRows ?? 0 }
    public func selectRow(_ i: Int) {
        table?.selectRowIndexes(IndexSet(integer: i), byExtendingSelection: false)
        updateButtons()
    }
    public var canRemove: Bool { removeButton?.isEnabled ?? false }
}
