// SPDX-License-Identifier: BSD-2-Clause
//
// The application's one object of its own: it registers the document types,
// builds the menu, opens the files it is given (or an untitled document) and
// answers the menu's own actions.

import AppKit
import Foundation

@MainActor
@Responder
public final class TextEditAppDelegate: NSObject, NSApplicationDelegate {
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

    // MARK: Actions the menu sends to the application

    @IBAction public func showFindPanel(_ sender: Any?) { TextEditFindPanel.shared.show() }
    @IBAction public func orderFrontColorPanel(_ sender: Any?) { NSColorPanel.shared.orderFront(sender) }
}
