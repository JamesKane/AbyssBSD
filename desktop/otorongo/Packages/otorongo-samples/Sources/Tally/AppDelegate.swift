// SPDX-License-Identifier: BSD-2-Clause
//
// The application delegate: the main menu, and (through Shim.swift) the
// document types and the first document.

import AppKit
#if canImport(OtorongoActions)
import OtorongoActions
#endif

@MainActor
@Responder
final class AppDelegate: NSObject, NSApplicationDelegate {
    /// Set once the person has answered every "save changes?" question (used by Shim.swift).
    var quitApproved = false

    override init() {
        super.init()
        registerDocumentTypes()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = AppDelegate.makeMainMenu()
        openFirstDocument()
    }

    static func makeMainMenu() -> NSMenu {
        let main = NSMenu(title: "MainMenu")
        func add(_ submenu: NSMenu) {
            let item = NSMenuItem(title: submenu.title, action: nil, keyEquivalent: "")
            item.submenu = submenu
            main.addItem(item)
        }

        let app = NSMenu(title: "Tally")
        app.addItem(withTitle: "About Tally", action: Selector("orderFrontStandardAboutPanel:"), keyEquivalent: "")
        app.addItem(NSMenuItem.separator())
        app.addItem(withTitle: "Hide Tally", action: Selector("hide:"), keyEquivalent: "h")
        app.addItem(NSMenuItem.separator())
        app.addItem(withTitle: "Quit Tally", action: Selector("terminate:"), keyEquivalent: "q")
        add(app)

        let file = NSMenu(title: "File")
        file.addItem(withTitle: "New", action: Selector("newDocument:"), keyEquivalent: "n")
        file.addItem(withTitle: "Open\u{2026}", action: Selector("openDocument:"), keyEquivalent: "o")
        file.addItem(NSMenuItem.separator())
        file.addItem(withTitle: "Close", action: Selector("performClose:"), keyEquivalent: "w")
        file.addItem(withTitle: "Save", action: saveAction, keyEquivalent: "s")
        let saveAs = file.addItem(withTitle: "Save As\u{2026}", action: saveAsAction, keyEquivalent: "S")
        saveAs.keyEquivalentModifierMask = [.command, .shift]
        file.addItem(withTitle: "Revert to Saved", action: revertAction, keyEquivalent: "")
        add(file)

        // No target: undo and redo go up the responder chain to the window's
        // undo manager, which is the document's.
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector("undo:"), keyEquivalent: "z")
        let redo = edit.addItem(withTitle: "Redo", action: Selector("redo:"), keyEquivalent: "Z")
        redo.keyEquivalentModifierMask = [.command, .shift]
        add(edit)

        let window = NSMenu(title: "Window")
        window.addItem(withTitle: "Minimize", action: Selector("performMiniaturize:"), keyEquivalent: "m")
        add(window)
        return main
    }
}
