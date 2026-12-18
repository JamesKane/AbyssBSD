// SPDX-License-Identifier: BSD-2-Clause
//
// Tally's model, its file format and the document's undo, with no window and
// no run loop.

import Testing
import AppKit
@testable import Tally

@MainActor @Suite struct TallyTests {
    @Test func theFileRoundTripsAndIsStable() throws {
        let list = ItemList(items: [Item(name: "Apples", quantity: 3), Item(name: "Pears \u{1F350}", quantity: 0)])
        let data = try list.encoded()
        #expect(String(decoding: data, as: UTF8.self) ==
            #"{"format":"org.otorongo.samples.tally","items":[{"name":"Apples","quantity":3},{"name":"Pears 🍐","quantity":0}],"version":1}"#)
        #expect(try ItemList(decoding: data) == list)
    }

    @Test func foreignAndNewerFilesAreRefusedWithAReason() {
        #expect(throws: TallyError.notATallyFile) { try ItemList(decoding: Data("[]".utf8)) }
        #expect(throws: TallyError.notATallyFile) { try ItemList(decoding: Data(#"{"format":"x","items":[],"version":1}"#.utf8)) }
        #expect(throws: TallyError.newerVersion(2)) {
            try ItemList(decoding: Data(#"{"format":"org.otorongo.samples.tally","items":[],"version":2}"#.utf8))
        }
    }

    @Test func removeKeepsRowsAndInsertRestoresThem() {
        var list = ItemList(items: ["a", "b", "c", "d"].map { Item(name: $0, quantity: 1) })
        let gone = list.remove(rows: IndexSet([1, 3, 9]))
        #expect(gone.map(\.row) == [1, 3])
        #expect(list.items.map(\.name) == ["a", "c"])
        for entry in gone { list.insert(entry.item, at: entry.row) }
        #expect(list.items.map(\.name) == ["a", "b", "c", "d"])
    }

    /// One undo group, as the event loop would close it after each click.
    /// Without a run loop nothing closes the implicit per-event group Apple's
    /// manager opens, so the groups here are explicit and the implicit one is off.
    private func edit(_ doc: TallyDocument, _ change: () -> Void) {
        doc.undoManager?.groupsByEvent = false
        doc.undoManager?.beginUndoGrouping()
        change()
        doc.undoManager?.endUndoGrouping()
    }

    @Test func eachChangeUndoesAndRedoes() throws {
        let doc = TallyDocument()
        let undo = try #require(doc.undoManager)
        edit(doc) { doc.addItem(Item(name: "Milk", quantity: 1)) }
        edit(doc) { doc.addItem(Item(name: "Eggs", quantity: 12)) }
        edit(doc) { doc.adjustQuantity(row: 1, by: -2) }
        #expect(doc.list.items.map(\.quantity) == [1, 10])
        #expect(undo.undoActionName == "Decrease Quantity")
        #expect(doc.isDocumentEdited)

        undo.undo()
        #expect(doc.list.items.map(\.quantity) == [1, 12])
        undo.undo()
        #expect(doc.list.items.map(\.name) == ["Milk"])
        undo.redo()
        #expect(doc.list.items.map(\.name) == ["Milk", "Eggs"])

        edit(doc) { doc.removeRows(IndexSet(integer: 0)) }
        #expect(doc.list.items.map(\.name) == ["Eggs"])
        undo.undo()
        #expect(doc.list.items.map(\.name) == ["Milk", "Eggs"])
    }

    @Test func aDocumentReadsAndWritesItsBytes() throws {
        let doc = TallyDocument()
        let bytes = try ItemList(items: [Item(name: "Tea", quantity: 2)]).encoded()
        try doc.read(from: bytes, ofType: TallyDocument.typeName)
        #expect(doc.list.items == [Item(name: "Tea", quantity: 2)])
        #expect(try doc.data(ofType: TallyDocument.typeName) == bytes)
        #expect(throws: TallyError.notATallyFile) { try doc.read(from: Data("nope".utf8), ofType: TallyDocument.typeName) }
    }

    @Test func theCountLineAndTheMenus() {
        #expect(TallyUI.summaryText(for: ItemList()) == "0 items, 0 in all")
        #expect(TallyUI.summaryText(for: ItemList(items: [Item(name: "a", quantity: 4)])) == "1 item, 4 in all")
        let menu = AppDelegate.makeMainMenu()
        #expect(menu.items.map(\.title) == ["Tally", "File", "Edit", "Window"])
        #expect(menu.items[1].submenu!.items.contains { $0.keyEquivalent == "s" && $0.action == saveAction })
    }
}
