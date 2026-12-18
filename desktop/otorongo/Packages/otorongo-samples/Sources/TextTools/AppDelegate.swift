// SPDX-License-Identifier: BSD-2-Clause
//
// The app: a log window, the main menu (with a Services menu, so the app can
// use other applications' services too), the services it provides and the
// menu the Dock shows for its icon. The two SDKs differ in how a service
// provider is called; that is in Shim.swift.

import AppKit
#if canImport(OtorongoActions)
import OtorongoActions
#endif

@MainActor
@Responder
final class AppDelegate: NSObject, NSApplicationDelegate {
    var log = RequestLog()
    var window: NSWindow!
    var logView: NSTextView!

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = makeMainMenu()
        window = makeWindow()
        window.makeKeyAndOrderFront(nil)
        installServicesProvider()
        trace("launched")
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { window.makeKeyAndOrderFront(nil) }
        return false
    }

    // MARK: The window

    func makeWindow() -> NSWindow {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 420, height: 260),
                         styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        w.title = "TextTools"
        w.isReleasedWhenClosed = false
        let scroll = NSScrollView(frame: NSRect(x: 16, y: 56, width: 388, height: 188))
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        logView = NSTextView(frame: NSRect(x: 0, y: 0, width: 372, height: 188))
        logView.isEditable = false
        scroll.documentView = logView
        w.contentView!.addSubview(scroll)

        let clear = NSButton(frame: NSRect(x: 16, y: 14, width: 84, height: 32))
        clear.title = "Clear"
        clear.bezelStyle = .rounded
        clear.target = self
        clear.action = Selector("clearLog:")
        w.contentView!.addSubview(clear)
        w.center()
        return w
    }

    func refreshLog() { logView?.string = log.text }

    /// Called by both SDKs' service entry points (Shim.swift): the request's
    /// text in, what goes back (if anything) out.
    func handle(message: String, text: String?) throws(ServiceFailure) -> String? {
        let outcome = try serve(message: message, text: text, log: &log)
        refreshLog()
        trace("service \(message): \(outcome.summary)")
        return outcome.replacement
    }

    // MARK: The main menu

    func makeMainMenu() -> NSMenu {
        let main = NSMenu(title: "MainMenu")
        func add(_ submenu: NSMenu) {
            let item = NSMenuItem(title: submenu.title, action: nil, keyEquivalent: "")
            item.submenu = submenu
            main.addItem(item)
        }
        let app = NSMenu(title: "TextTools")
        app.addItem(withTitle: "About TextTools", action: Selector("orderFrontStandardAboutPanel:"), keyEquivalent: "")
        app.addItem(NSMenuItem.separator())
        let services = NSMenuItem(title: "Services", action: nil, keyEquivalent: "")
        let servicesMenu = NSMenu(title: "Services")
        services.submenu = servicesMenu
        NSApp.servicesMenu = servicesMenu
        app.addItem(services)
        app.addItem(NSMenuItem.separator())
        app.addItem(withTitle: "Hide TextTools", action: Selector("hide:"), keyEquivalent: "h")
        app.addItem(NSMenuItem.separator())
        app.addItem(withTitle: "Quit TextTools", action: Selector("terminate:"), keyEquivalent: "q")
        add(app)

        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Copy", action: Selector("copy:"), keyEquivalent: "c")
        edit.addItem(withTitle: "Select All", action: Selector("selectAll:"), keyEquivalent: "a")
        edit.addItem(NSMenuItem.separator())
        edit.addItem(withTitle: "Clear Log", action: Selector("clearLog:"), keyEquivalent: "")
        add(edit)

        let window = NSMenu(title: "Window")
        window.addItem(withTitle: "Minimize", action: Selector("performMiniaturize:"), keyEquivalent: "m")
        window.addItem(withTitle: "TextTools", action: Selector("showLogWindow:"), keyEquivalent: "")
        add(window)
        return main
    }

    // MARK: The Dock menu

    /// The menu over the application's icon in the Dock. Built on each
    /// request, so what is enabled is what is true now.
    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        let menu = NSMenu(title: "TextTools")
        menu.autoenablesItems = false
        let show = menu.addItem(withTitle: "Show Log", action: Selector("showLogWindow:"), keyEquivalent: "")
        show.target = self
        let copy = menu.addItem(withTitle: "Copy Last Result", action: Selector("copyLastResult:"), keyEquivalent: "")
        copy.target = self
        copy.isEnabled = log.lastResult != nil
        let clear = menu.addItem(withTitle: "Clear Log", action: Selector("clearLog:"), keyEquivalent: "")
        clear.target = self
        clear.isEnabled = !log.lines.isEmpty
        menu.addItem(NSMenuItem.separator())

        let clipboard = NSMenu(title: "Run on Clipboard")
        for (i, tool) in TextTool.allCases.enumerated() {
            let item = clipboard.addItem(withTitle: tool.title, action: Selector("runOnClipboard:"), keyEquivalent: "")
            item.target = self
            item.tag = i
        }
        let submenu = NSMenuItem(title: "Run on Clipboard", action: nil, keyEquivalent: "")
        submenu.submenu = clipboard
        menu.addItem(submenu)
        return menu
    }

    // MARK: Actions

    @IBAction func showLogWindow(_ sender: Any?) {
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @IBAction func clearLog(_ sender: Any?) {
        log.clear()
        refreshLog()
        trace("log cleared")
    }

    @IBAction func copyLastResult(_ sender: Any?) {
        guard let result = log.lastResult else { return }
        let board = NSPasteboard.general
        _ = board.clearContents()
        _ = board.setString(result, forType: .string)
        trace("copied last result: \(result.count) characters")
    }

    /// Dock ▸ Run on Clipboard ▸ a tool: the clipboard's text goes through
    /// the same path as a request from another application.
    @IBAction func runOnClipboard(_ sender: Any?) {
        guard let item = sender as? NSMenuItem, TextTool.allCases.indices.contains(item.tag) else { return }
        let board = NSPasteboard.general
        do {
            if let out = try handle(message: TextTool.allCases[item.tag].rawValue, text: board.string(forType: .string)) {
                _ = board.clearContents()
                _ = board.setString(out, forType: .string)
            }
        } catch {
            trace("clipboard: \(error)")
        }
    }
}
