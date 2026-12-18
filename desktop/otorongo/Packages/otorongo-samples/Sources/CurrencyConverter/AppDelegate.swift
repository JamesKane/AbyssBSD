// SPDX-License-Identifier: BSD-2-Clause
//
// The application delegate builds what a nib would hold: the window, its
// fields and button, and the main menu. Every class and method used here
// existed in Mac OS X 10.2 and is spelled as today's SDK spells it
// (samples/TWO-SDK.md has the list).

import AppKit
#if canImport(OtorongoActions)
import OtorongoActions
#endif

// `@MainActor` is written out: Apple's toolchain did not infer it for the
// helper methods from the delegate conformance, as ours does.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let converter = Converter()
    var window: NSWindow!

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = makeMainMenu()
        window = makeWindow()
        window.makeKeyAndOrderFront(nil)
    }

    /// A one-window utility: closing the window ends the app.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    // MARK: The window

    /// Titled, closable and miniaturizable, not resizable: the form has one
    /// sensible size.
    func makeWindow() -> NSWindow {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 380, height: 190),
                         styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        w.title = "Currency Converter"
        let content = w.contentView!

        let rows = ["Exchange Rate per $1:", "Dollars to Convert:", "Amount in Other Currency:"]
        var fields: [NSTextField] = []
        for (i, label) in rows.enumerated() {
            let y = 140 - CGFloat(i) * 32
            content.addSubview(makeLabel(label, frame: NSRect(x: 16, y: y + 2, width: 186, height: 17)))
            let field = NSTextField(frame: NSRect(x: 210, y: y, width: 150, height: 22))
            field.alignment = .right
            content.addSubview(field)
            fields.append(field)
        }
        converter.rateField = fields[0]
        converter.dollarsField = fields[1]
        converter.amountField = fields[2]
        // The result is shown, selectable for copying, never typed into.
        converter.amountField.isEditable = false
        converter.amountField.isSelectable = true

        let line = NSBox(frame: NSRect(x: 16, y: 58, width: 348, height: 5))
        line.boxType = .separator
        content.addSubview(line)

        let convert = NSButton(frame: NSRect(x: 270, y: 14, width: 96, height: 32))
        convert.title = "Convert"
        convert.bezelStyle = .rounded
        convert.keyEquivalent = "\r"            // the default button: Return presses it
        convert.target = converter
        convert.action = Selector("convert:")
        content.addSubview(convert)

        // Tab moves between the two fields a person types into.
        // Apple declares nextKeyView unowned(unsafe), so a Mac build needs the marker.
        unsafe fields[0].nextKeyView = fields[1]
        unsafe fields[1].nextKeyView = fields[0]
        w.initialFirstResponder = fields[0]
        w.center()
        return w
    }

    func makeLabel(_ text: String, frame: NSRect) -> NSTextField {
        let label = NSTextField(frame: frame)
        label.stringValue = text
        label.alignment = .right
        label.isEditable = false
        label.isSelectable = false
        label.isBezeled = false
        label.isBordered = false
        label.drawsBackground = false
        return label
    }

    // MARK: The main menu

    /// The application menu, Edit and Window. Edit's items have no target:
    /// they go up the responder chain to whichever field is being edited.
    func makeMainMenu() -> NSMenu {
        let main = NSMenu(title: "MainMenu")

        let app = NSMenu(title: "CurrencyConverter")
        app.addItem(withTitle: "About CurrencyConverter",
                    action: Selector("orderFrontStandardAboutPanel:"), keyEquivalent: "")
        app.addItem(NSMenuItem.separator())
        app.addItem(withTitle: "Hide CurrencyConverter", action: Selector("hide:"), keyEquivalent: "h")
        app.addItem(NSMenuItem.separator())
        app.addItem(withTitle: "Quit CurrencyConverter", action: Selector("terminate:"), keyEquivalent: "q")
        add(app, to: main)

        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Cut", action: Selector("cut:"), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: Selector("copy:"), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: Selector("paste:"), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: Selector("selectAll:"), keyEquivalent: "a")
        add(edit, to: main)

        let windowMenu = NSMenu(title: "Window")
        windowMenu.addItem(withTitle: "Minimize", action: Selector("performMiniaturize:"), keyEquivalent: "m")
        add(windowMenu, to: main)
        return main
    }

    func add(_ submenu: NSMenu, to main: NSMenu) {
        let item = NSMenuItem(title: submenu.title, action: nil, keyEquivalent: "")
        item.submenu = submenu
        main.addItem(item)
    }
}
