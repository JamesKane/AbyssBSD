// SPDX-License-Identifier: BSD-2-Clause
//
// The document: it owns an ItemList, reads and writes it as JSON, and makes
// every change through methods that register their own inverse with the
// document's undo manager. The window is TallyUI's. Public AppKit only.

import AppKit
#if canImport(OtorongoActions)
import OtorongoActions
#endif

@MainActor
final class TallyDocument: NSDocument {
    /// The type's name as the Info.plist gives it (`CFBundleTypeName`).
    static let typeName = "Tally List"

    private(set) var list = ItemList()
    private let ui = TallyUI()

    // MARK: Reading and writing

    // Apple declares these two nonisolated (a document may be read off the
    // main thread if it opts in; this one does not), so the work is asserted
    // onto the main actor. On Otorongo they are already on it.
    override func read(from data: Data, ofType typeName: String) throws {
        let decoded = try ItemList(decoding: data)
        MainActor.assumeIsolated {
            list = decoded
            ui.reload()
            trace("read \(decoded.items.count) items")
        }
    }

    override func data(ofType typeName: String) throws -> Data {
        try MainActor.assumeIsolated {
            trace("write \(list.items.count) items")
            return try list.encoded()
        }
    }

    // MARK: Windows

    override func makeWindowControllers() {
        ui.document = self
        addWindowController(NSWindowController(window: ui.makeWindow()))
        ui.reload()
    }

    // MARK: Changes, each with its undo

    func addItem(_ item: Item, at index: Int? = nil) {
        let row = max(0, min(index ?? list.items.count, list.items.count))
        list.insert(item, at: row)
        undoManager?.registerUndo(withTarget: self) { target in
            MainActor.assumeIsolated { target.removeRows(IndexSet(integer: row)) }
        }
        undoManager?.setActionName("Add Item")
        ui.reload()
        trace("added \(item.name), \(list.items.count) items")
    }

    func removeRows(_ rows: IndexSet) {
        let gone = list.remove(rows: rows)
        guard !gone.isEmpty else { return }
        undoManager?.registerUndo(withTarget: self) { target in
            MainActor.assumeIsolated { target.restore(gone) }
        }
        undoManager?.setActionName(gone.count == 1 ? "Remove Item" : "Remove Items")
        ui.reload()
        trace("removed \(gone.count), \(list.items.count) items")
    }

    private func restore(_ entries: [(row: Int, item: Item)]) {
        for entry in entries { list.insert(entry.item, at: entry.row) }
        let rows = IndexSet(entries.map(\.row))
        undoManager?.registerUndo(withTarget: self) { target in
            MainActor.assumeIsolated { target.removeRows(rows) }
        }
        undoManager?.setActionName(entries.count == 1 ? "Remove Item" : "Remove Items")
        ui.reload()
        trace("restored \(entries.count), \(list.items.count) items")
    }

    func adjustQuantity(row: Int, by delta: Int) {
        guard list.items.indices.contains(row) else { return }
        list.items[row].quantity += delta
        undoManager?.registerUndo(withTarget: self) { target in
            MainActor.assumeIsolated { target.adjustQuantity(row: row, by: -delta) }
        }
        undoManager?.setActionName(delta > 0 ? "Increase Quantity" : "Decrease Quantity")
        ui.reload()
    }
}
