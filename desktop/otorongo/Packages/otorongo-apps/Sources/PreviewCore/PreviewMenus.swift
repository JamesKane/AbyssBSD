// SPDX-License-Identifier: BSD-2-Clause
//
// Preview's menu: Preview, File, Edit, View, Tools, Window. No reference
// shows it; it is Jaguar's menu's shape with the items this Preview has.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
public enum PreviewMenus {
    public static func makeMainMenu(appName: String = "Preview") -> NSMenu {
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
        let file = NSMenu(title: "File")
        item(file, "Open\u{2026}", "openDocument:", "o")
        file.addItem(NSMenuItem.separator())
        item(file, "Close", "performClose:", "w")
        add(file)
        let edit = NSMenu(title: "Edit")
        item(edit, "Copy", "copy:", "c")
        item(edit, "Select All", "selectAll:", "a")
        add(edit)
        let view = NSMenu(title: "View")
        item(view, "Actual Size", "actualSize:", "0")
        item(view, "Zoom In", "zoomIn:", "+")
        item(view, "Zoom Out", "zoomOut:", "-")
        item(view, "Zoom to Fit", "zoomToFit:", "9")
        add(view)
        let tools = NSMenu(title: "Tools")
        item(tools, "Rotate Left", "rotateLeft:", "l")
        item(tools, "Rotate Right", "rotateRight:", "r")
        add(tools)
        let window = NSMenu(title: "Window")
        item(window, "Minimize", "performMiniaturize:", "m")
        item(window, "Zoom", "performZoom:")
        add(window)
        return main
    }
}
