// SPDX-License-Identifier: BSD-2-Clause
//
// System Profiler's menus. No reference shows them: composed from Jaguar's
// usual application, File, Edit and Window menus, with Refresh where Apple
// System Profiler has Commands' "Refresh" (refcheck/systemprofiler-composed.md).

import AppKit

@MainActor
enum SystemProfilerMenus {
    @discardableResult
    static func item(_ menu: NSMenu, _ title: String, _ action: String?, _ key: String = "",
                     _ mask: NSEvent.ModifierFlags = .command) -> NSMenuItem {
        let i = menu.addItem(withTitle: title, action: action.map { Selector($0) }, keyEquivalent: key)
        i.keyEquivalentModifierMask = mask
        return i
    }

    static func makeMainMenu() -> NSMenu {
        let main = NSMenu(title: "Main")
        let name = "System Profiler"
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

        let file = NSMenu(title: "File")
        item(file, "Close", "performClose:", "w")
        add(file)

        let edit = NSMenu(title: "Edit")
        item(edit, "Copy", "copy:", "c")
        add(edit)

        let commands = NSMenu(title: "Commands")
        item(commands, "Refresh", "refreshReport:", "r")
        add(commands)

        let window = NSMenu(title: "Window")
        item(window, "Minimize", "performMiniaturize:", "m")
        item(window, name, "showProfile:", "1")
        add(window)
        return main
    }
}
