// SPDX-License-Identifier: BSD-2-Clause
//
// Terminal's one application object: it builds the menu, opens a window with
// the user's shell, opens another for New Shell and quits when the last
// window closes (PHASE5 T5).

import AppKit
import Foundation

@MainActor
@Responder
public final class TerminalAppDelegate: NSObject, NSApplicationDelegate {
    public private(set) var controllers: [TerminalWindowController] = []

    public private(set) var inspector: TerminalInspector?
    public let preferencesController: TerminalPreferencesController
    public var preferences: TerminalPreferences { preferencesController.preferences }

    public override init() {
        preferencesController = TerminalPreferencesController()
        super.init()
    }

    /// For tests and tools: preferences kept in another defaults domain.
    public init(defaults: UserDefaults) {
        preferencesController = TerminalPreferencesController(defaults: defaults)
        super.init()
    }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = TerminalMenus.makeMainMenu()
        newShell(nil)
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { newShell(nil) }
        return false
    }

    @IBAction public func newShell(_ sender: Any?) {
        let prefs = preferences
        let controller = TerminalWindowController()
        controller.exitBehavior = prefs.exitBehavior
        controller.session.scrollbackLimit = prefs.scrollbackLines
        controller.setSize(columns: prefs.columns, rows: prefs.rows)
        controllers.append(controller)
        controller.onClose = { [weak self] c in self?.controllers.removeAll { $0 === c } }
        do { try controller.startShell(command: prefs.startupArguments(shell: TerminalSession.defaultShell())) }
        catch { controller.session.display(Array("could not start a shell: \(error)\r\n".utf8)) }
        controller.showWindow(nil)
    }

    /// The Terminal window the inspector speaks of: the front one.
    var frontController: TerminalWindowController? {
        if let w = NSApp.mainWindow, let c = controllers.first(where: { $0.window === w }) { return c }
        return controllers.last
    }

    @IBAction public func showInfo(_ sender: Any?) {
        let panel = inspector ?? TerminalInspector()
        inspector = panel
        panel.inspect(frontController)
        panel.showWindow(nil)
    }

    @IBAction public func showPreferences(_ sender: Any?) {
        preferencesController.showWindow(nil)
    }
}
