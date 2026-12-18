// SPDX-License-Identifier: BSD-2-Clause
//
// Activity Monitor's menus. The references show the window, not the menu
// bar; Process is composed (Quit Process and Force Quit Process, which P5.0i
// puts with this application), recorded as such.

import AppKit

@MainActor
enum ActivityMonitorMenus {
    @discardableResult
    static func item(_ menu: NSMenu, _ title: String, _ action: String?, _ key: String = "",
                     _ mask: NSEvent.ModifierFlags = .command) -> NSMenuItem {
        let i = menu.addItem(withTitle: title, action: action.map { Selector($0) }, keyEquivalent: key)
        i.keyEquivalentModifierMask = mask
        return i
    }

    static func makeMainMenu() -> NSMenu {
        let main = NSMenu(title: "Main")
        let name = "Activity Monitor"
        func add(_ menu: NSMenu) {
            let i = NSMenuItem(title: menu.title, action: nil, keyEquivalent: "")
            i.submenu = menu
            main.addItem(i)
        }
        let app = NSMenu(title: name)
        item(app, "About \(name)", "orderFrontStandardAboutPanel:")
        app.addItem(NSMenuItem.separator())
        item(app, "Hide \(name)", "hide:", "h")
        item(app, "Hide Others", "hideOtherApplications:", "h", [.command, .option])
        item(app, "Show All", "unhideAllApplications:")
        app.addItem(NSMenuItem.separator())
        item(app, "Quit \(name)", "terminate:", "q")
        add(app)

        let process = NSMenu(title: "Process")
        item(process, "Sample Now", "sampleNow:", "r")
        process.addItem(NSMenuItem.separator())
        item(process, "Quit Process\u{2026}", "quitProcess:", "k")
        item(process, "Force Quit Process\u{2026}", "forceQuitProcess:", "k", [.command, .option])
        add(process)

        let window = NSMenu(title: "Window")
        item(window, "Minimize", "performMiniaturize:", "m")
        item(window, "Process Listing", "showListing:", "1")
        add(window)
        return main
    }
}
