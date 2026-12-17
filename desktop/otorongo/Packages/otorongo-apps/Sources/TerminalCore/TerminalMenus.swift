// SPDX-License-Identifier: BSD-2-Clause
//
// Terminal's main menu as Jaguar's has it: Terminal, Shell, Edit, Scrollback,
// Window and Help (PHASE5 T5). Copy, Paste, Select All and Clear Scrollback
// go up the responder chain to the terminal view in front.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
public enum TerminalMenus {
    public static func makeMainMenu(appName: String = "Terminal") -> NSMenu {
        let main = NSMenu(title: "MainMenu")
        add(app(appName), to: main)
        add(shell(), to: main)
        add(edit(), to: main)
        add(scrollback(), to: main)
        add(windowMenu(), to: main)
        add(help(appName), to: main)
        return main
    }

    static func add(_ submenu: NSMenu, to main: NSMenu) {
        let item = NSMenuItem(title: submenu.title, action: nil, keyEquivalent: "")
        item.submenu = submenu
        main.addItem(item)
    }

    @discardableResult
    static func item(_ menu: NSMenu, _ title: String, _ action: String?, _ key: String = "",
                     _ mask: NSEvent.ModifierFlags = .command) -> NSMenuItem {
        let i = menu.addItem(withTitle: title, action: action.map { Selector($0) }, keyEquivalent: key)
        i.keyEquivalentModifierMask = mask
        return i
    }

    static func app(_ name: String) -> NSMenu {
        let m = NSMenu(title: name)
        item(m, "About \(name)", "orderFrontStandardAboutPanel:")
        item(m, "Preferences\u{2026}", "showPreferences:", ",")
        m.addItem(NSMenuItem.separator())
        // Where Jaguar has it: after Preferences, before Hide.
        let services = item(m, "Services", nil)
        let servicesMenu = NSMenu(title: "Services")
        services.submenu = servicesMenu
        NSApp.servicesMenu = servicesMenu
        m.addItem(NSMenuItem.separator())
        item(m, "Hide \(name)", "hide:", "h")
        item(m, "Hide Others", "hideOtherApplications:", "h", [.command, .option])
        item(m, "Show All", "unhideAllApplications:")
        m.addItem(NSMenuItem.separator())
        item(m, "Quit \(name)", "terminate:", "q")
        return m
    }

    static func shell() -> NSMenu {
        let m = NSMenu(title: "Shell")
        item(m, "New Shell", "newShell:", "n")
        item(m, "Close Window", "performClose:", "w")
        return m
    }

    static func edit() -> NSMenu {
        let m = NSMenu(title: "Edit")
        item(m, "Copy", "copy:", "c")
        item(m, "Paste", "paste:", "v")
        item(m, "Select All", "selectAll:", "a")
        return m
    }

    static func scrollback() -> NSMenu {
        let m = NSMenu(title: "Scrollback")
        item(m, "Clear Scrollback", "clearScrollback:", "k")
        return m
    }

    static func windowMenu() -> NSMenu {
        let m = NSMenu(title: "Window")
        item(m, "Minimize", "performMiniaturize:", "m")
        item(m, "Zoom", "performZoom:")
        item(m, "Show Info", "showInfo:", "i")
        m.addItem(NSMenuItem.separator())
        item(m, "Bring All to Front", "arrangeInFront:")
        return m
    }

    static func help(_ name: String) -> NSMenu {
        let m = NSMenu(title: "Help")
        let i = item(m, "\(name) Help", nil, "?")
        i.isEnabled = false
        return m
    }
}
