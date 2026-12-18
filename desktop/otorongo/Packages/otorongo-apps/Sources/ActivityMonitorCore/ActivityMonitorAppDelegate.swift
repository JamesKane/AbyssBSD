// SPDX-License-Identifier: BSD-2-Clause
//
// Activity Monitor's one application object: it builds the menu, opens the
// Process Listing window and quits when it closes (PHASE5 T7).

import AppKit
import Foundation

@MainActor
@Responder
public final class ActivityMonitorAppDelegate: NSObject, NSApplicationDelegate {
    public private(set) var controller: ActivityMonitorWindowController?

    public override init() { super.init() }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = ActivityMonitorMenus.makeMainMenu()
        showListing(nil)
    }

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { showListing(nil) }
        return false
    }

    @IBAction public func showListing(_ sender: Any?) {
        if controller == nil { controller = ActivityMonitorWindowController() }
        controller?.showWindow(nil)
        NSApp.activate()
    }

    @IBAction public func quitProcess(_ sender: Any?) { controller?.quitSelected(force: false) }
    @IBAction public func forceQuitProcess(_ sender: Any?) { controller?.quitSelected(force: true) }
    @IBAction public func sampleNow(_ sender: Any?) { controller?.sampleNow() }
}
