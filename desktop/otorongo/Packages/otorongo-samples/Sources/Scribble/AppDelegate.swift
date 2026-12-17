// SPDX-License-Identifier: BSD-2-Clause
//
// The window (the canvas and a row of controls: tool, colour, pen size,
// Clear, and a position read-out) and the main menu, built in code.

import AppKit
#if canImport(OtorongoActions)
import OtorongoActions
#endif

@MainActor
@Responder
final class AppDelegate: NSObject, NSApplicationDelegate {
    var window: NSWindow!
    let canvas = CanvasView(frame: NSRect(x: 0, y: 56, width: 560, height: 364))
    var toolPopUp: NSPopUpButton!
    var colorWell: NSColorWell!
    var sizeSlider: NSSlider!
    var sizeLabel: NSTextField!
    var positionLabel: NSTextField!
    private var colorObserver: (any NSObjectProtocol)?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = AppDelegate.makeMainMenu()
        window = makeWindow()
        window.makeKeyAndOrderFront(nil)
        _ = window.makeFirstResponder(canvas)
        trace("launched")
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    // MARK: The window

    func makeWindow() -> NSWindow {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 560, height: 420),
                         styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        w.title = "Scribble"
        w.acceptsMouseMovedEvents = true
        let content = w.contentView!
        content.addSubview(canvas)
        canvas.onPointer = { [weak self] p in
            guard let self, let p else { return }
            self.positionLabel.stringValue = "\(Int(p.x)), \(Int(p.y))"
        }
        canvas.onDropColor = { [weak self] c in self?.colorWell.color = c.nsColor }

        toolPopUp = NSPopUpButton(frame: NSRect(x: 12, y: 16, width: 110, height: 26), pullsDown: false)
        toolPopUp.addItems(withTitles: ShapeKind.allCases.map(\.title))
        toolPopUp.target = self
        toolPopUp.action = Selector("toolChanged:")
        content.addSubview(toolPopUp)

        colorWell = NSColorWell(frame: NSRect(x: 132, y: 14, width: 44, height: 28))
        colorWell.color = canvas.color.nsColor
        colorWell.target = self
        colorWell.action = Selector("colorChanged:")
        content.addSubview(colorWell)
        // The colour panel changes the active well; either way the pen follows.
        colorObserver = NotificationCenter.default.addObserver(
            forName: NSColorPanel.colorDidChangeNotification, object: nil, queue: nil
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.colorWell.isActive else { return }
                self.canvas.color = RGB(NSColorPanel.shared.color)
            }
        }

        sizeSlider = NSSlider(frame: NSRect(x: 190, y: 18, width: 120, height: 20))
        sizeSlider.minValue = 1
        sizeSlider.maxValue = 24
        sizeSlider.doubleValue = canvas.lineWidth
        sizeSlider.target = self
        sizeSlider.action = Selector("sizeChanged:")
        content.addSubview(sizeSlider)
        sizeLabel = label("Size 3", frame: NSRect(x: 316, y: 19, width: 52, height: 17))
        content.addSubview(sizeLabel)

        let clear = NSButton(frame: NSRect(x: 372, y: 12, width: 76, height: 32))
        clear.title = "Clear"
        clear.bezelStyle = .rounded
        clear.target = self
        clear.action = Selector("clearCanvas:")
        content.addSubview(clear)

        positionLabel = label("", frame: NSRect(x: 456, y: 19, width: 92, height: 17))
        positionLabel.alignment = .right
        content.addSubview(positionLabel)

        w.center()
        return w
    }

    func label(_ text: String, frame: NSRect) -> NSTextField {
        let l = NSTextField(frame: frame)
        l.stringValue = text
        l.isEditable = false
        l.isSelectable = false
        l.isBezeled = false
        l.isBordered = false
        l.drawsBackground = false
        return l
    }

    // MARK: Actions

    @IBAction func toolChanged(_ sender: Any?) {
        canvas.tool = ShapeKind(rawValue: toolPopUp.indexOfSelectedItem) ?? .freehand
    }

    @IBAction func colorChanged(_ sender: Any?) {
        canvas.color = RGB(colorWell.color)
    }

    @IBAction func sizeChanged(_ sender: Any?) {
        let size = Int(sizeSlider.doubleValue.rounded())
        canvas.lineWidth = Double(size)
        sizeLabel.stringValue = "Size \(size)"
    }

    @IBAction func clearCanvas(_ sender: Any?) { canvas.clear() }

    // MARK: The main menu

    // MARK: Undo and Redo

    // Edit > Undo and Redo go up the responder chain; Otorongo's AppKit answers
    // them in text fields and text views only (a Mac's AppKit answers them in
    // the window), so the delegate, last in the chain, answers for the front
    // window's undo manager. On a Mac it is simply never reached first.
    @IBAction func undo(_ sender: Any?) { NSApp.keyWindow?.undoManager?.undo() }
    @IBAction func redo(_ sender: Any?) { NSApp.keyWindow?.undoManager?.redo() }

    static func makeMainMenu() -> NSMenu {
        let main = NSMenu(title: "MainMenu")
        func add(_ submenu: NSMenu) {
            let item = NSMenuItem(title: submenu.title, action: nil, keyEquivalent: "")
            item.submenu = submenu
            main.addItem(item)
        }
        let app = NSMenu(title: "Scribble")
        app.addItem(withTitle: "About Scribble", action: Selector("orderFrontStandardAboutPanel:"), keyEquivalent: "")
        app.addItem(NSMenuItem.separator())
        app.addItem(withTitle: "Hide Scribble", action: Selector("hide:"), keyEquivalent: "h")
        app.addItem(NSMenuItem.separator())
        app.addItem(withTitle: "Quit Scribble", action: Selector("terminate:"), keyEquivalent: "q")
        add(app)

        // Undo goes up the responder chain to the window's undo manager.
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector("undo:"), keyEquivalent: "z")
        let redo = edit.addItem(withTitle: "Redo", action: Selector("redo:"), keyEquivalent: "Z")
        redo.keyEquivalentModifierMask = [.command, .shift]
        edit.addItem(NSMenuItem.separator())
        edit.addItem(withTitle: "Clear", action: Selector("clearCanvas:"), keyEquivalent: "")
        add(edit)

        let window = NSMenu(title: "Window")
        window.addItem(withTitle: "Minimize", action: Selector("performMiniaturize:"), keyEquivalent: "m")
        add(window)
        return main
    }
}

extension AppDelegate: NSMenuItemValidation {
    /// Undo and Redo are available when the front window's undo manager has something to do,
    /// and say what it is ("Undo Add Item").
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        let manager = NSApp.keyWindow?.undoManager
        if menuItem.action == Selector("undo:") {
            menuItem.title = manager?.undoMenuItemTitle ?? "Undo"
            return manager?.canUndo ?? false
        }
        if menuItem.action == Selector("redo:") {
            menuItem.title = manager?.redoMenuItemTitle ?? "Redo"
            return manager?.canRedo ?? false
        }
        return true
    }
}
