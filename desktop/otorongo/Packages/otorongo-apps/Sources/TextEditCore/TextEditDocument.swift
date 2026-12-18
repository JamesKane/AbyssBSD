// SPDX-License-Identifier: BSD-2-Clause
//
// A TextEdit document (PHASE5 T4): rich text (RTF) or plain text. The text is
// in a text storage the document owns, so the window can come and go; the
// file's bytes are read and written here.
//
// Rich text is Helvetica 12 to begin with and plain text is Monaco 10, as
// in Jaguar's TextEdit. "Make Plain Text" drops the styling (and the undo
// history, which would otherwise undo into styles that are gone) and keeps
// the characters; "Make Rich Text" turns plain text into text with the default
// style.

import AppKit
import Foundation
import OtoRTF

@MainActor
@Responder
public final class TextEditDocument: NSDocument, NSMenuItemValidation {
    public static let rtfType = "public.rtf"
    public static let plainType = "public.plain-text"
    public static let richExtensions = ["rtf"]
    public static let plainExtensions = ["txt", "text"]

    public let textStorage = NSTextStorage()
    public private(set) var isRichText: Bool

    public init(rich: Bool = true) {
        isRichText = rich
        super.init()
        fileType = rich ? Self.rtfType : Self.plainType
        textStorage.setAttributedString(NSAttributedString(string: "", attributes: Self.defaultAttributes(rich: rich)))
    }

    /// What typing starts with.
    public static func defaultAttributes(rich: Bool) -> [NSAttributedString.Key: Any] {
        let font = rich ? NSFont(name: "Helvetica", size: 12) : NSFont(name: "Monaco", size: 10)
        return [.font: font ?? NSFont.userFont(ofSize: 12) as Any, .foregroundColor: NSColor.black]
    }

    // MARK: Types

    public override class var writableTypes: [String] { [rtfType, plainType] }

    public override func fileNameExtension(forType type: String, saveOperation: NSDocumentSaveOperation) -> String? {
        type == Self.rtfType ? "rtf" : "txt"
    }

    // MARK: The file

    public override func read(from data: Data, ofType typeName: String) throws {
        let rich = typeName == Self.rtfType
        let content: NSAttributedString
        if rich {
            guard let s = NSTextStorage(rtf: data) else { throw CocoaError(.fileReadCorruptFile) }
            content = s
        } else {
            content = NSAttributedString(string: PlainText.decode(data), attributes: Self.defaultAttributes(rich: false))
        }
        isRichText = rich
        fileType = typeName
        textStorage.setAttributedString(content)
        for c in windowControllers { (c as? TextEditWindowController)?.documentTypeChanged() }
    }

    public override func data(ofType typeName: String) throws -> Data {
        TextEditAppDelegate.trace("write \(typeName) \(textStorage.length)")
        if typeName == Self.rtfType {
            guard let d = textStorage.rtf(from: NSRange(location: 0, length: textStorage.length)) else {
                throw CocoaError(.fileWriteUnknown)
            }
            return d
        }
        return PlainText.encode(textStorage.string)
    }

    public override func canClose(then done: @escaping (Bool) -> Void) {
        TextEditAppDelegate.trace("close \(displayName) edited=\(isDocumentEdited)")
        super.canClose(then: { ok in TextEditAppDelegate.trace("close answered \(ok)"); done(ok) })
    }

    public override func read(from url: URL, ofType typeName: String) throws {
        try super.read(from: url, ofType: typeName)
        TextEditAppDelegate.trace("read \(url.path) \(typeName) \(textStorage.length)")
    }

    public override func write(to url: URL, ofType typeName: String) throws {
        do { try super.write(to: url, ofType: typeName); TextEditAppDelegate.trace("wrote \(url.path)") }
        catch { TextEditAppDelegate.trace("write to \(url.path) failed: \(error)"); throw error }
    }

    // MARK: Rich and plain

    public func makePlainText() {
        guard isRichText else { return }
        isRichText = false
        fileType = Self.plainType
        let text = textStorage.string
        textStorage.setAttributedString(NSAttributedString(string: text, attributes: Self.defaultAttributes(rich: false)))
        undoManager?.removeAllActions()
        updateChangeCount(.changeDone)
        for c in windowControllers { (c as? TextEditWindowController)?.documentTypeChanged() }
    }

    public func makeRichText() {
        guard !isRichText else { return }
        isRichText = true
        fileType = Self.rtfType
        let text = textStorage.string
        textStorage.setAttributedString(NSAttributedString(string: text, attributes: Self.defaultAttributes(rich: true)))
        undoManager?.removeAllActions()
        updateChangeCount(.changeDone)
        for c in windowControllers { (c as? TextEditWindowController)?.documentTypeChanged() }
    }

    /// Format ▸ Make Plain Text / Make Rich Text.
    @IBAction public func toggleRich(_ sender: Any?) {
        if isRichText { makePlainText() } else { makeRichText() }
    }

    public func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action?.name {
        case "toggleRich:": menuItem.title = isRichText ? "Make Plain Text" : "Make Rich Text"; return true
        case "revertToSaved:": return fileURL != nil && isDocumentEdited
        default: return true
        }
    }

    // MARK: Windows

    public override func makeWindowControllers() {
        addWindowController(TextEditWindowController(document: self))
    }

    public var windowController: TextEditWindowController? { windowControllers.first as? TextEditWindowController }
}
