// SPDX-License-Identifier: BSD-2-Clause
//
// The menu at the left end of the bar (PHASE4 S2.5), where Jaguar's Apple
// menu is. Its mark is a placeholder until the owner supplies one (P4.0e).
// About This Computer, System Preferences, Restart, Shut Down, Lock Screen and Log Out work; the rest are shown
// disabled (D13). That these are Jaguar's items in Jaguar's order is from memory and
// ADE's, unverified: no gallery shot shows the menu (its §5 record is S2.9).

@_spi(Otorongo) import AppKit

package enum SystemCommand: String, Sendable {
    case aboutThisComputer, systemPreferences, restart, shutDown, lockScreen, logOut
}

@MainActor
package enum SystemMenu {
    /// The application the menu's System Preferences… starts, through lsd as the Dock starts one.
    package nonisolated static let preferencesIdentifier = "com.otorongo.systempreferences"
    /// System Profiler, which About This Computer's More Info… starts (backlog D42).
    package nonisolated static let profilerIdentifier = "com.otorongo.systemprofiler"

    package static func command(of item: NSMenuItem) -> SystemCommand? {
        (item.representedObject as? String).flatMap(SystemCommand.init(rawValue:))
    }

    package static func make() -> NSMenu {
        let menu = NSMenu(title: "System")
        menu.autoenablesItems = false
        func add(_ title: String, _ command: SystemCommand? = nil, submenu: Bool = false) {
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            item.representedObject = command?.rawValue
            item.isEnabled = command != nil
            // Empty, for its arrow; disabled, so it never opens.
            if submenu { item.submenu = NSMenu(title: title) }
            menu.addItem(item)
        }
        func rule() { menu.addItem(NSMenuItem.separator()) }
        add("About This Computer", .aboutThisComputer)
        rule()
        add("Software Update\u{2026}")
        rule()
        add("System Preferences\u{2026}", .systemPreferences)
        add("Dock", submenu: true)
        add("Location", submenu: true)
        rule()
        add("Recent Items", submenu: true)
        rule()
        add("Force Quit\u{2026}")
        rule()
        add("Sleep")
        add("Restart\u{2026}", .restart)
        add("Shut Down\u{2026}", .shutDown)
        rule()
        // Not in Jaguar's menu (it had no screen lock to ask for); next to Log Out, where later releases put it.
        add("Lock Screen", .lockScreen)
        add("Log Out\u{2026}", .logOut)
        return menu
    }
}
