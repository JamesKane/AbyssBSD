// SPDX-License-Identifier: BSD-2-Clause
//
// The application's one object of its own: it registers the document types,
// builds the menu, opens the files it is given (or an untitled document) and
// answers the menu's own actions.

import AppKit
import Foundation

@MainActor
@Responder
public final class TextEditAppDelegate: NSObject, NSApplicationDelegate, NSServicesProviding {
    public let controller: NSDocumentController

    public init(controller: NSDocumentController = .shared) {
        self.controller = controller
        super.init()
        controller.registerDocumentType(TextEditDocument.rtfType, extensions: TextEditDocument.richExtensions) {
            TextEditDocument(rich: true)
        }
        controller.registerDocumentType(TextEditDocument.plainType, extensions: TextEditDocument.plainExtensions) {
            TextEditDocument(rich: false)
        }
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = TextEditMenus.makeMainMenu()
        NSApp.servicesProvider = self
        if controller.documents.isEmpty { controller.openUntitledDocumentAndDisplay(true) }
    }

    public func application(_ sender: NSApplication, openFile filename: String) -> Bool {
        (try? controller.openDocument(withContentsOf: URL(fileURLWithPath: filename), display: true)) != nil
    }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { controller.openUntitledDocumentAndDisplay(true) }
        return false
    }

    /// Quitting asks about each edited document in turn; "Cancel" stops the quit, and
    /// when all have answered the quit is asked again, this time without questions.
    private var quitApproved = false
    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if quitApproved || !controller.hasEditedDocuments { return .terminateNow }
        controller.reviewUnsavedDocuments { [self] ok in
            guard ok else { return }
            quitApproved = true
            NSApp.terminate(nil)
        }
        return .terminateLater
    }

    // MARK: Services provided (NSServices in the bundle's Info.plist)

    /// The `NSMessage` of "New Window Containing Selection".
    public static let newWindowMessage = "newWindowContainingSelection"

    public func performService(_ message: String, pasteboard: NSPasteboard, userData: String) throws {
        switch message {
        case Self.newWindowMessage:
            guard let text = pasteboard.string(forType: .string), !text.isEmpty else {
                throw NSServiceError("There is no text to put in a window.")
            }
            guard let document = controller.openUntitledDocumentAndDisplay(true) as? TextEditDocument else {
                throw NSServiceError("A window couldn\u{2019}t be made.")
            }
            document.textStorage.setAttributedString(NSAttributedString(
                string: text, attributes: TextEditDocument.defaultAttributes(rich: document.isRichText)))
            document.updateChangeCount(.changeDone)
            NSApp.activate()
            Self.trace("service \(message): \(text.count) characters, \(controller.documents.count) documents")
        default:
            throw NSServiceError("TextEdit does not provide \(message).")
        }
    }

    /// A line appended to the file `OTO_TEXTEDIT_TRACE` names, when it names one:
    /// how a smoke script sees what the application did, which it can't ask
    /// the menus (there is no window list yet).
    public static func trace(_ line: String) {
        guard let path = ProcessInfo.processInfo.environment["OTO_TEXTEDIT_TRACE"],
              let handle = FileHandle(forWritingAtPath: path) ?? {
                  FileManager.default.createFile(atPath: path, contents: nil)
                  return FileHandle(forWritingAtPath: path)
              }() else { return }
        handle.seekToEndOfFile()
        handle.write(Data((line + "\n").utf8))
        try? handle.close()
    }

    // MARK: Actions the menu sends to the application

    @IBAction public func showFindPanel(_ sender: Any?) { TextEditFindPanel.shared.show() }
    @IBAction public func orderFrontColorPanel(_ sender: Any?) { NSColorPanel.shared.orderFront(sender) }
}
