// SPDX-License-Identifier: BSD-2-Clause
//
// System Preferences' application object: the window, and a menu of the
// usual shape (Jaguar's menu is not shown by any reference; this is inferred).

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

@MainActor
public final class SystemPreferencesAppDelegate: NSObject, NSApplicationDelegate {
    public let controller: SystemPreferencesWindowController

    public init(registry: PaneRegistry = .standard()) {
        controller = SystemPreferencesWindowController(registry: registry)
        super.init()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = Self.makeMainMenu()
        if let path = ProcessInfo.processInfo.environment["OTO_PREFS_TRACE"] {
            controller.trace = { line in
                if let h = FileHandle(forWritingAtPath: path) ?? { FileManager.default.createFile(atPath: path, contents: nil); return FileHandle(forWritingAtPath: path) }() {
                    h.seekToEndOfFile(); h.write(Data((line + "\n").utf8)); h.closeFile()
                }
            }
        }
        controller.window?.center()
        controller.showPreferences()
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    static func makeMainMenu(appName: String = "System Preferences") -> NSMenu {
        let main = NSMenu(title: "MainMenu")
        func add(_ m: NSMenu) { let i = NSMenuItem(title: m.title, action: nil, keyEquivalent: ""); i.submenu = m; main.addItem(i) }
        func item(_ m: NSMenu, _ title: String, _ action: String?, _ key: String = "", _ mask: NSEvent.ModifierFlags = .command) {
            let i = m.addItem(withTitle: title, action: action.map { Selector($0) }, keyEquivalent: key)
            i.keyEquivalentModifierMask = mask
        }
        let app = NSMenu(title: appName)
        item(app, "About \(appName)", "orderFrontStandardAboutPanel:")
        app.addItem(NSMenuItem.separator())
        item(app, "Hide \(appName)", "hide:", "h")
        item(app, "Hide Others", "hideOtherApplications:", "h", [.command, .option])
        item(app, "Show All", "unhideAllApplications:")
        app.addItem(NSMenuItem.separator())
        item(app, "Quit \(appName)", "terminate:", "q")
        add(app)
        let edit = NSMenu(title: "Edit")
        item(edit, "Cut", "cut:", "x"); item(edit, "Copy", "copy:", "c"); item(edit, "Paste", "paste:", "v")
        item(edit, "Select All", "selectAll:", "a")
        add(edit)
        let view = NSMenu(title: "View")
        item(view, "Show All Preferences", "showAllPanes:", "l")
        add(view)
        let window = NSMenu(title: "Window")
        item(window, "Minimize", "performMiniaturize:", "m")
        item(window, "Close", "performClose:", "w")
        add(window)
        return main
    }
}
