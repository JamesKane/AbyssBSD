// SPDX-License-Identifier: BSD-2-Clause
//
// TextEdit's main menu as Jaguar's has it: TextEdit, File, Edit, Format,
// Window and Help. Items without a target go up the responder chain: Save
// to the document, the text actions to the text view in front.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
public enum TextEditMenus {
    public static func makeMainMenu(appName: String = "TextEdit") -> NSMenu {
        let main = NSMenu(title: "MainMenu")
        add(app(appName), to: main)
        add(file(), to: main)
        add(edit(), to: main)
        add(format(), to: main)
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
                     _ mask: NSEvent.ModifierFlags = .command, tag: Int = 0, target: AnyObject? = nil) -> NSMenuItem {
        let i = menu.addItem(withTitle: title, action: action.map { Selector($0) }, keyEquivalent: key)
        i.keyEquivalentModifierMask = mask
        i.tag = tag
        if let target { i.target = target }
        return i
    }

    static func app(_ name: String) -> NSMenu {
        let m = NSMenu(title: name)
        item(m, "About \(name)", "orderFrontStandardAboutPanel:")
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

    static func file() -> NSMenu {
        let m = NSMenu(title: "File")
        item(m, "New", "newDocument:", "n")
        item(m, "Open\u{2026}", "openDocument:", "o")
        m.addItem(NSMenuItem.separator())
        item(m, "Close", "performClose:", "w")
        item(m, "Save", "save:", "s")
        item(m, "Save As\u{2026}", "saveAs:", "S", [.command, .shift])
        item(m, "Revert to Saved", "revertToSaved:")
        return m
    }

    static func edit() -> NSMenu {
        let m = NSMenu(title: "Edit")
        item(m, "Undo", "undo:", "z")
        item(m, "Redo", "redo:", "Z", [.command, .shift])
        m.addItem(NSMenuItem.separator())
        item(m, "Cut", "cut:", "x")
        item(m, "Copy", "copy:", "c")
        item(m, "Paste", "paste:", "v")
        item(m, "Delete", "delete:")
        item(m, "Select All", "selectAll:", "a")
        m.addItem(NSMenuItem.separator())
        let find = NSMenu(title: "Find")
        item(find, "Find\u{2026}", "showFindPanel:", "f")
        item(find, "Find Next", "performFindPanelAction:", "g", tag: NSFindPanelAction.next.rawValue)
        item(find, "Find Previous", "performFindPanelAction:", "G", [.command, .shift], tag: NSFindPanelAction.previous.rawValue)
        item(find, "Use Selection for Find", "performFindPanelAction:", "e", tag: NSFindPanelAction.setFindString.rawValue)
        let findItem = NSMenuItem(title: "Find", action: nil, keyEquivalent: "")
        findItem.submenu = find
        m.addItem(findItem)
        return m
    }

    static func format() -> NSMenu {
        let m = NSMenu(title: "Format")
        let fm = NSFontManager.shared()
        let font = NSMenu(title: "Font")
        item(font, "Show Fonts", "orderFrontFontPanel:", "t", target: fm)
        item(font, "Bold", "addFontTrait:", "b", tag: Int(NSFontTraitMask.boldFontMask.rawValue), target: fm)
        item(font, "Italic", "addFontTrait:", "i", tag: Int(NSFontTraitMask.italicFontMask.rawValue), target: fm)
        item(font, "Underline", "underline:", "u")
        font.addItem(NSMenuItem.separator())
        item(font, "Bigger", "modifyFont:", "+", tag: 1, target: fm)
        item(font, "Smaller", "modifyFont:", "-", tag: 2, target: fm)
        font.addItem(NSMenuItem.separator())
        item(font, "Show Colors", "orderFrontColorPanel:", "C", [.command, .shift])
        let fontItem = NSMenuItem(title: "Font", action: nil, keyEquivalent: "")
        fontItem.submenu = font
        m.addItem(fontItem)

        let text = NSMenu(title: "Text")
        item(text, "Align Left", "alignLeft:", "{")
        item(text, "Center", "alignCenter:", "|")
        item(text, "Justify", "alignJustified:")
        item(text, "Align Right", "alignRight:", "}")
        // Writing direction: the paragraphs' base direction, then the selected characters' own (the view validates and ticks them).
        text.addItem(NSMenuItem.separator())
        let direction = NSMenu(title: "Writing Direction")
        item(direction, "Paragraph: Natural", "makeBaseWritingDirectionNatural:")
        item(direction, "Paragraph: Left to Right", "makeBaseWritingDirectionLeftToRight:")
        item(direction, "Paragraph: Right to Left", "makeBaseWritingDirectionRightToLeft:")
        direction.addItem(NSMenuItem.separator())
        item(direction, "Selection: Natural", "makeTextWritingDirectionNatural:")
        item(direction, "Selection: Left to Right", "makeTextWritingDirectionLeftToRight:")
        item(direction, "Selection: Right to Left", "makeTextWritingDirectionRightToLeft:")
        let directionItem = NSMenuItem(title: "Writing Direction", action: nil, keyEquivalent: "")
        directionItem.submenu = direction
        text.addItem(directionItem)
        let textItem = NSMenuItem(title: "Text", action: nil, keyEquivalent: "")
        textItem.submenu = text
        m.addItem(textItem)

        m.addItem(NSMenuItem.separator())
        item(m, "Show Ruler", "toggleRuler:", "r")
        // One item, as Jaguar's: its title says what it will do (`validateMenuItem`).
        item(m, "Make Plain Text", "toggleRich:", "T", [.command, .shift])
        return m
    }

    static func windowMenu() -> NSMenu {
        let m = NSMenu(title: "Window")
        item(m, "Minimize", "performMiniaturize:", "m")
        item(m, "Zoom", "performZoom:")
        return m
    }

    static func help(_ name: String) -> NSMenu {
        let m = NSMenu(title: "Help")
        item(m, "\(name) Help", nil, "?")      // there is no help book yet: the item is dimmed
        return m
    }
}
