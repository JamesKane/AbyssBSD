// SPDX-License-Identifier: BSD-2-Clause
//
// TextEdit without a screen: plain text as bytes, documents read and written,
// undo across a save, the menu, the Find panel.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoUndo
@testable import TextEditCore

@Suite struct PlainTextTests {
    @Test func readsWhatItIsGiven() {
        #expect(PlainText.decode(Data("caf\u{E9}".utf8)) == "caf\u{E9}")
        #expect(PlainText.decode(Data([0xEF, 0xBB, 0xBF, 0x61])) == "a")
        #expect(PlainText.decode(Data([0xFF, 0xFE, 0x61, 0x00, 0x62, 0x00])) == "ab")
        #expect(PlainText.decode(Data([0xFE, 0xFF, 0x00, 0x61])) == "a")
        #expect(PlainText.decode(Data("a\r\nb\rc\n".utf8)) == "a\nb\nc\n")
        // Not UTF-8: every byte is a character, none lost.
        #expect(PlainText.decode(Data([0x63, 0x61, 0x66, 0xE9])) == "caf\u{E9}")
    }
}

@MainActor private func controller() -> (NSDocumentController, TextEditAppDelegate) {
    let app = NSApplication.shared
    app._backend = OffscreenBackendProvider()
    let c = NSDocumentController()
    return (c, TextEditAppDelegate(controller: c))
}

@MainActor private func folder() -> URL {
    let u = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".cache/otorongo-tmp/textedit-\(UUID().uuidString)")
    try? FileManager.default.createDirectory(at: u, withIntermediateDirectories: true)
    return u
}

@MainActor @Suite(.serialized) final class TextEditDocumentTests {
    let dir = folder()
    deinit { try? FileManager.default.removeItem(at: dir) }

    @Test func aNewDocumentIsRichWithAWindowOfTheReferencesSizeAndARuler() throws {
        let (c, _) = controller()
        let doc = try #require(c.openUntitledDocumentAndDisplay(true) as? TextEditDocument)
        #expect(doc.isRichText && doc.fileType == TextEditDocument.rtfType)
        let w = try #require(doc.windowController?.window)
        #expect(w.title == "Untitled")
        #expect(w.frame.size == NSSize(width: 475, height: 473))
        #expect(doc.windowController?.scrollView.rulersVisible == true)
        #expect(doc.windowController?.textView.isRichText == true)
        #expect(w.firstResponder === doc.windowController?.textView)
    }

    @Test func richTextSavesAndReopensWithItsStyles() throws {
        let (c, _) = controller()
        let doc = try #require(c.openUntitledDocumentAndDisplay(true) as? TextEditDocument)
        let tv = try #require(doc.windowController?.textView)
        tv.insertText("Hello world", replacementRange: NSRange(location: NSNotFound, length: 0))
        tv.selectedRange = NSRange(location: 0, length: 5)
        NSFontManager.shared().addFontTrait(MenuTag(Int(NSFontTraitMask.boldFontMask.rawValue)))
        tv.underline(nil)
        let url = dir.appendingPathComponent("a.rtf")
        doc.fileURL = url
        var saved = false
        doc.save { saved = $0 }
        #expect(saved && !doc.isDocumentEdited)
        let bytes = try Data(contentsOf: url)
        #expect(bytes.starts(with: Data("{\\rtf1".utf8)))

        // The same file asked for again is the open document; closed, it is read afresh.
        #expect(try c.openDocument(withContentsOf: url, display: false) === doc)
        doc.close()
        let back = try #require(try c.openDocument(withContentsOf: url, display: true) as? TextEditDocument)
        #expect(back !== doc)
        #expect(back.textStorage.string == "Hello world")
        let f = back.textStorage.attribute(.font, at: 1, effectiveRange: nil) as? NSFont
        #expect(f?.isBold == true)
        #expect((back.textStorage.attribute(.font, at: 8, effectiveRange: nil) as? NSFont)?.isBold == false)
        #expect((back.textStorage.attribute(.underlineStyle, at: 1, effectiveRange: nil) as? Int ?? 0) != 0)
        #expect(back.windowController?.window?.title == "a")
    }

    @Test func aParagraphsWritingDirectionSurvivesSavingAndReopening() throws {
        let (c, _) = controller()
        let doc = try #require(c.openUntitledDocumentAndDisplay(true) as? TextEditDocument)
        let tv = try #require(doc.windowController?.textView)
        tv.insertText("one\n\u{5E9}\u{5DC}\u{5D5}\u{5DD}", replacementRange: NSRange(location: NSNotFound, length: 0))
        tv.selectedRange = NSRange(location: 6, length: 0)
        tv.makeBaseWritingDirectionRightToLeft(nil)
        let url = dir.appendingPathComponent("rtl.rtf")
        doc.fileURL = url
        var saved = false
        doc.save { saved = $0 }
        #expect(saved)
        #expect(String(decoding: try Data(contentsOf: url), as: UTF8.self).contains("\\rtlpar"))
        doc.close()
        let back = try #require(try c.openDocument(withContentsOf: url, display: true) as? TextEditDocument)
        func base(_ i: Int) -> NSWritingDirection? { (back.textStorage.attribute(.paragraphStyle, at: i, effectiveRange: nil) as? NSParagraphStyle)?.baseWritingDirection }
        #expect(back.textStorage.string == "one\n\u{5E9}\u{5DC}\u{5D5}\u{5DD}")
        #expect(base(5) == .rightToLeft && base(0) != .rightToLeft)
    }

    @Test func plainTextSavesAndReopensAsBytes() throws {
        let (c, _) = controller()
        let url = dir.appendingPathComponent("n.txt")
        try Data("one\r\ntwo \u{E9}".utf8).write(to: url)
        let doc = try #require(try c.openDocument(withContentsOf: url, display: true) as? TextEditDocument)
        #expect(!doc.isRichText && doc.textStorage.string == "one\ntwo \u{E9}")
        let tv = try #require(doc.windowController?.textView)
        #expect(!tv.isRichText)
        tv.selectedRange = NSRange(location: 0, length: 0)
        tv.insertText("0 ", replacementRange: NSRange(location: NSNotFound, length: 0))
        doc.save(then: nil)
        #expect(try Data(contentsOf: url) == Data("0 one\ntwo \u{E9}".utf8))
        let f = doc.textStorage.attribute(.font, at: 0, effectiveRange: nil) as? NSFont
        #expect(f?.isFixedPitch == true && f?.pointSize == 10)
    }

    @Test func undoAndRedoWorkAcrossASave() throws {
        let (c, _) = controller()
        let doc = try #require(c.openUntitledDocumentAndDisplay(true) as? TextEditDocument)
        let tv = try #require(doc.windowController?.textView)
        tv.insertText("abc", replacementRange: NSRange(location: NSNotFound, length: 0))
        tv.undoManager?.closeEventGroup()      // the run loop does this after each event
        #expect(doc.isDocumentEdited)
        doc.fileURL = dir.appendingPathComponent("u.rtf")
        doc.save(then: nil)
        #expect(!doc.isDocumentEdited)
        let um = try #require(tv.undoManager)
        #expect(um.canUndo)
        um.undo()
        #expect(doc.textStorage.string == "" && doc.isDocumentEdited)
        um.redo()
        #expect(doc.textStorage.string == "abc")
        #expect(tv.window?.undoManager === doc.undoManager)
    }

    @Test func makePlainTextKeepsTheCharactersAndTheMenuSaysWhatIsNext() throws {
        let (c, _) = controller()
        let doc = try #require(c.openUntitledDocumentAndDisplay(true) as? TextEditDocument)
        let tv = try #require(doc.windowController?.textView)
        tv.insertText("bold?", replacementRange: NSRange(location: NSNotFound, length: 0))
        let item = NSMenuItem(title: "", action: Selector("toggleRich:"), keyEquivalent: "")
        #expect(doc.validateMenuItem(item) && item.title == "Make Plain Text")
        doc.toggleRich(nil)
        #expect(!doc.isRichText && doc.textStorage.string == "bold?" && doc.fileType == TextEditDocument.plainType)
        #expect(tv.undoManager?.canUndo == false)
        #expect(doc.validateMenuItem(item) && item.title == "Make Rich Text")
        doc.toggleRich(nil)
        #expect(doc.isRichText)
    }

    @Test func notRTFIsRefusedNotShown() throws {
        let (c, _) = controller()
        let url = dir.appendingPathComponent("bad.rtf")
        try Data("plain".utf8).write(to: url)
        #expect(throws: (any Error).self) { try c.openDocument(withContentsOf: url, display: true) }
        #expect(c.documents.isEmpty)
    }

    @Test func theMenuHasTheJaguarMenusAndFormatActsOnTheTextInFront() throws {
        let main = TextEditMenus.makeMainMenu()
        #expect(main.items.map(\.title) == ["TextEdit", "File", "Edit", "Format", "Window", "Help"])
        let (c, _) = controller()
        let doc = try #require(c.openUntitledDocumentAndDisplay(true) as? TextEditDocument)
        let tv = try #require(doc.windowController?.textView)
        tv.insertText("x", replacementRange: NSRange(location: NSNotFound, length: 0))
        tv.selectedRange = NSRange(location: 0, length: 1)
        let text = try #require(main.item(withTitle: "Format")?.submenu?.item(withTitle: "Text")?.submenu)
        let center = try #require(text.item(withTitle: "Center"))
        #expect(NSApp.sendAction(center.action!, to: nil, from: center))
        let style = tv.textStorage?.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle
        #expect(style?.alignment == .center)
    }

    @Test func formatTextHasWritingDirectionAndItActsOnTheParagraph() throws {
        let main = TextEditMenus.makeMainMenu()
        let (c, _) = controller()
        let doc = try #require(c.openUntitledDocumentAndDisplay(true) as? TextEditDocument)
        let tv = try #require(doc.windowController?.textView)
        tv.insertText("one\ntwo", replacementRange: NSRange(location: NSNotFound, length: 0))
        tv.selectedRange = NSRange(location: 5, length: 0)
        let text = try #require(main.item(withTitle: "Format")?.submenu?.item(withTitle: "Text")?.submenu)
        let dir = try #require(text.item(withTitle: "Writing Direction")?.submenu)
        #expect(dir.items.compactMap { $0.action?.name }.sorted() == [
            "makeBaseWritingDirectionLeftToRight:", "makeBaseWritingDirectionNatural:", "makeBaseWritingDirectionRightToLeft:",
            "makeTextWritingDirectionLeftToRight:", "makeTextWritingDirectionNatural:", "makeTextWritingDirectionRightToLeft:"])
        let rtl = try #require(dir.item(withTitle: "Paragraph: Right to Left"))
        #expect(NSApp.sendAction(rtl.action!, to: nil, from: rtl))
        func base(_ i: Int) -> NSWritingDirection? { (tv.textStorage?.attribute(.paragraphStyle, at: i, effectiveRange: nil) as? NSParagraphStyle)?.baseWritingDirection }
        #expect(base(5) == .rightToLeft && base(0) != .rightToLeft)
        #expect(tv.validateMenuItem(rtl) && rtl.state == .on)
    }

    @Test func theFindPanelDrivesTheTextInFront() throws {
        let (c, _) = controller()
        let doc = try #require(c.openUntitledDocumentAndDisplay(true) as? TextEditDocument)
        let tv = try #require(doc.windowController?.textView)
        tv.insertText("one two one", replacementRange: NSRange(location: NSNotFound, length: 0))
        tv.selectedRange = NSRange(location: 0, length: 0)
        doc.windowController?.window?.makeKeyAndOrderFront(nil)
        let panel = TextEditFindPanel.shared
        panel.findField.stringValue = "one"
        panel.replaceField.stringValue = "1"
        let all = NSButton(frame: .zero)
        all.tag = NSFindPanelAction.next.rawValue
        panel.press(all)
        #expect(tv.selectedRange == NSRange(location: 0, length: 3))
        all.tag = NSFindPanelAction.replaceAll.rawValue
        panel.press(all)
        #expect(tv.string == "1 two 1")
    }
}

/// A sender whose tag the font manager reads, as a menu item's.
@MainActor private func MenuTag(_ tag: Int) -> NSMenuItem {
    let i = NSMenuItem(title: "", action: nil, keyEquivalent: "")
    i.tag = tag
    return i
}

@MainActor @Suite struct ServicesProvidedTests {
    @Test func newWindowContainingSelectionOpensADocumentWithTheText() throws {
        let (c, delegate) = controller()
        let board = NSPasteboard(name: .init("test.textedit.services"))
        _ = board.clearContents()
        _ = board.setString("from elsewhere", forType: .string)
        try delegate.performService(TextEditAppDelegate.newWindowMessage, pasteboard: board, userData: "")
        let doc = try #require(c.documents.last as? TextEditDocument)
        #expect(doc.textStorage.string == "from elsewhere")
        #expect(doc.isRichText)
    }

    @Test func noTextOrAnotherMessageIsRefusedWithAReason() {
        let (c, delegate) = controller()
        let board = NSPasteboard(name: .init("test.textedit.services.none"))
        _ = board.clearContents()
        #expect(throws: NSServiceError.self) {
            try delegate.performService(TextEditAppDelegate.newWindowMessage, pasteboard: board, userData: "")
        }
        #expect(throws: NSServiceError.self) { try delegate.performService("other", pasteboard: board, userData: "") }
        #expect(c.documents.isEmpty)
    }

    @Test func theAppMenuHoldsTheServicesMenu() {
        _ = controller()
        let menu = TextEditMenus.app("TextEdit")
        let item = menu.items.first { $0.title == "Services" }
        #expect(item?.submenu === NSApp.servicesMenu)
    }
}
