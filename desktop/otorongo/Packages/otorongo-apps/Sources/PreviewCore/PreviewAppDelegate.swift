// SPDX-License-Identifier: BSD-2-Clause
//
// Preview's application object: registers the picture types, builds the menu
// and opens the files it is given. It has no untitled document: with nothing
// to show, it shows the Open panel's way in, the File menu.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
public final class PreviewAppDelegate: NSObject, NSApplicationDelegate {
    public let controller: NSDocumentController

    public init(controller: NSDocumentController = .shared) {
        self.controller = controller
        super.init()
        for (type, extensions) in PreviewDocument.types {
            controller.registerDocumentType(type, extensions: extensions) { PreviewDocument() }
        }
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = PreviewMenus.makeMainMenu()
    }

    public func application(_ sender: NSApplication, openFile filename: String) -> Bool {
        (try? controller.openDocument(withContentsOf: URL(fileURLWithPath: filename), display: true)) != nil
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
}
