// SPDX-License-Identifier: BSD-2-Clause
//
// PHASE5 T3: the document family. An app opens and saves through a sheet.

import Foundation
import Testing
@testable @_spi(Otorongo) import AppKit

@MainActor
private final class TextDoc: NSDocument {
    var text = ""
    override class var writableTypes: [String] { ["txt"] }
    override func fileNameExtension(forType type: String, saveOperation: NSDocumentSaveOperation) -> String? { "txt" }
    override func read(from data: Data, ofType typeName: String) throws { text = String(decoding: data, as: UTF8.self) }
    override func data(ofType typeName: String) throws -> Data { Data(text.utf8) }
    override func makeWindowControllers() {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        addWindowController(NSWindowController(window: w))
    }
    func edit(_ t: String) {
        let old = text
        undoManager?.beginUndoGrouping()
        undoManager?.registerUndo(withTarget: self) { $0.text = old }
        undoManager?.endUndoGrouping()
        text = t
    }
}

@MainActor
private func newController() -> NSDocumentController {
    let c = NSDocumentController()
    c.registerDocumentType("txt", extensions: ["txt"]) { TextDoc() }
    return c
}

@MainActor
private func folder() -> URL {
    let u = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".cache/otorongo-tmp/doc-\(UUID().uuidString)/Root")
    try? FileManager.default.createDirectory(at: u, withIntermediateDirectories: true)
    return u
}

@MainActor @Suite(.serialized)
final class DocumentTests {
    let dir = folder()
    deinit { try? FileManager.default.removeItem(at: dir.deletingLastPathComponent()) }

    @Test func aNewDocumentIsUntitledAndItsWindowSaysSo() {
        _ = freshApp()
        let doc = newController().openUntitledDocumentAndDisplay(true) as? TextDoc
        #expect(doc?.windowControllers.count == 1)
        #expect(doc?.windowControllers.first?.window?.title == "Untitled")
        #expect(doc?.isDocumentEdited == false)
    }

    @Test func editsCountAndUndoingMovesTheDot() {
        _ = freshApp()
        let doc = newController().openUntitledDocumentAndDisplay(true) as! TextDoc
        let w = doc.windowControllers[0].window!
        doc.edit("a")
        #expect(doc.isDocumentEdited && w.isDocumentEdited)
        doc.undoManager?.undo()
        #expect(doc.text == "" && doc.changeCount == 0 && !w.isDocumentEdited)
    }

    @Test func openingAFileReadsItAndAskingAgainBringsTheSameDocument() throws {
        _ = freshApp()
        let url = dir.appendingPathComponent("Note.txt")
        try Data("hello".utf8).write(to: url)
        let c = newController()
        let doc = try c.openDocument(withContentsOf: url, display: true) as! TextDoc
        #expect(doc.text == "hello" && doc.displayName == "Note" && doc.windowControllers[0].window?.title == "Note")
        let again = try c.openDocument(withContentsOf: url, display: true)
        #expect(again === doc && c.documents.count == 1)
        #expect(throws: (any Error).self) { try c.openDocument(withContentsOf: self.dir.appendingPathComponent("x.bin"), display: false) }
    }

    @Test func saveOfAnUntitledDocumentAsksThroughASheetAndWrites() throws {
        _ = freshApp()
        let c = newController()
        let doc = c.openUntitledDocumentAndDisplay(true) as! TextDoc
        let w = doc.windowControllers[0].window!
        doc.edit("saved text")
        w.makeKeyAndOrderFront(nil)
        doc.save(nil)
        let sheet = try #require(w.attachedSheet as? NSSavePanel)
        sheet.directoryURL = dir
        sheet.nameFieldStringValue = "Out"
        sheet.ok(nil)
        let url = dir.appendingPathComponent("Out.txt")
        let written = try String(contentsOf: url, encoding: .utf8)
        #expect(written == "saved text")
        #expect(doc.fileURL?.standardizedFileURL == url.standardizedFileURL && !doc.isDocumentEdited && w.attachedSheet == nil)
        #expect(w.title == "Out" && w.representedURL == doc.fileURL)
        // Saving again goes straight to the file.
        doc.edit("again"); doc.save(nil)
        let now = try String(contentsOf: url, encoding: .utf8)
        #expect(w.attachedSheet == nil && now == "again")
    }

    @Test func openDocumentShowsTheOpenPanelAsASheetAndOpensItsChoice() throws {
        _ = freshApp()
        let url = dir.appendingPathComponent("Pick.txt")
        try Data("picked".utf8).write(to: url)
        let c = newController()
        let first = c.openUntitledDocumentAndDisplay(true) as! TextDoc
        let w = first.windowControllers[0].window!
        w.makeKeyAndOrderFront(nil); w.makeMain()
        c.currentDirectory = dir
        c.openDocument(nil)
        let panel = try #require(w.attachedSheet as? NSOpenPanel)
        panel._browser.selectRow((0..<panel._browser.numberOfRows(inColumn: panel._browser.lastColumn)).first {
            (panel._browser.item(atRow: $0, inColumn: panel._browser.lastColumn) as? _PanelNode)?.name == "Pick.txt" }!, inColumn: panel._browser.lastColumn)
        panel.browserChose(nil)
        panel.ok(nil)
        #expect((c.documents.last as? TextDoc)?.text == "picked" && c.documents.count == 2)
    }

    @Test func closingAnEditedDocumentAsksAndDontSaveCloses() {
        _ = freshApp()
        let c = newController()
        let doc = c.openUntitledDocumentAndDisplay(true) as! TextDoc
        let w = doc.windowControllers[0].window!
        w.makeKeyAndOrderFront(nil)
        doc.edit("x")
        w.performClose(nil)
        #expect(w.attachedSheet != nil && w.isVisible)
        let alert = w.attachedSheet!
        // Buttons are Save, Cancel, Don't Save; the third.
        let buttons = alert.contentView!.subviews.compactMap { $0 as? NSButton }
        let dont = buttons.first { $0.title.hasPrefix("Don") }!
        _ = dont.sendAction(dont.action, to: dont.target)
        #expect(!w.isVisible && c.documents.isEmpty)
    }

    @Test func cancelKeepsTheWindowAndTheDocument() {
        _ = freshApp()
        let c = newController()
        let doc = c.openUntitledDocumentAndDisplay(true) as! TextDoc
        let w = doc.windowControllers[0].window!
        w.makeKeyAndOrderFront(nil)
        doc.edit("x")
        w.performClose(nil)
        let cancel = w.attachedSheet!.contentView!.subviews.compactMap { $0 as? NSButton }.first { $0.title == "Cancel" }!
        _ = cancel.sendAction(cancel.action, to: cancel.target)
        #expect(w.isVisible && c.documents.count == 1 && w.attachedSheet == nil)
    }

    @Test func aCleanDocumentClosesWithNoQuestion() {
        _ = freshApp()
        let c = newController()
        let doc = c.openUntitledDocumentAndDisplay(true) as! TextDoc
        let w = doc.windowControllers[0].window!
        w.makeKeyAndOrderFront(nil)
        w.performClose(nil)
        #expect(!w.isVisible && w.attachedSheet == nil)
        _ = doc
    }

    @Test func revertReadsTheFileAgain() throws {
        _ = freshApp()
        let url = dir.appendingPathComponent("R.txt")
        try Data("one".utf8).write(to: url)
        let doc = try newController().openDocument(withContentsOf: url, display: false) as! TextDoc
        doc.edit("two")
        doc.revertToSaved(nil)
        #expect(doc.text == "one" && !doc.isDocumentEdited)
    }
}
