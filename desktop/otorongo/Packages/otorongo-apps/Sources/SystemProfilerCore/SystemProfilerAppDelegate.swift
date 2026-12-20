// SPDX-License-Identifier: BSD-2-Clause
//
// System Profiler's one application object: it builds the menus, opens the
// window and quits when it closes (backlog D42). About This Computer's
// More Info… starts it.

import AppKit
import Foundation

@MainActor
@Responder
public final class SystemProfilerAppDelegate: NSObject, NSApplicationDelegate {
    public private(set) var controller: SystemProfilerWindowController?

    public override init() { super.init() }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = SystemProfilerMenus.makeMainMenu()
        showProfile(nil)
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { showProfile(nil) }
        return false
    }

    @IBAction public func showProfile(_ sender: Any?) {
        if controller == nil { controller = SystemProfilerWindowController() }
        controller?.showWindow(nil)
        NSApp.activate()
    }
}
