// SPDX-License-Identifier: BSD-2-Clause
//
// The Installer's application object: its menus (Installer, File, Edit,
// Help, as in the references' menu bar) and its one window. Closing the
// window quits it, as Jaguar's did.

import AppKit
import Foundation

@MainActor
@Responder
public final class InstallerAppDelegate: NSObject, NSApplicationDelegate {
    public private(set) var controller: InstallerWindowController?

    public override init() { super.init() }

    public func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = Self.makeMainMenu()
        let c = InstallerWindowController()
        controller = c
        c.window?.center()
        c.showWindow(nil)
        NSApp.activate()
        // The boot case's drive (InstallerDriver): a script of what to choose.
        if let path = ProcessInfo.processInfo.environment["ABYSS_INSTALLER_DRIVE"], !path.isEmpty {
            guard let bytes = FileManager.default.contents(atPath: path).map({ [UInt8]($0) }),
                  let script = DriveScript(propertyList: bytes) else {
                FileHandle.standardError.write(Data("Installer: stopped: cannot read the drive script \(path)\n".utf8))
                return
            }
            let d = InstallerDriver(controller: c, script: script)
            driver = d
            d.run()
        }
    }

    private var driver: InstallerDriver?

    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    static func makeMainMenu() -> NSMenu {
        let main = NSMenu(title: "Main")
        func add(_ menu: NSMenu) {
            let i = NSMenuItem(title: menu.title, action: nil, keyEquivalent: "")
            i.submenu = menu
            main.addItem(i)
        }
        func item(_ menu: NSMenu, _ title: String, _ action: String?, _ key: String = "") {
            menu.addItem(withTitle: title, action: action.map { Selector($0) }, keyEquivalent: key)
        }
        let app = NSMenu(title: "Installer")
        item(app, "About Installer", "orderFrontStandardAboutPanel:")
        app.addItem(NSMenuItem.separator())
        item(app, "Hide Installer", "hide:", "h")
        item(app, "Show All", "unhideAllApplications:")
        app.addItem(NSMenuItem.separator())
        item(app, "Quit Installer", "terminate:", "q")
        add(app)
        let file = NSMenu(title: "File")
        item(file, "Close", "performClose:", "w")
        add(file)
        let edit = NSMenu(title: "Edit")
        item(edit, "Cut", "cut:", "x")
        item(edit, "Copy", "copy:", "c")
        item(edit, "Paste", "paste:", "v")
        item(edit, "Select All", "selectAll:", "a")
        add(edit)
        let help = NSMenu(title: "Help")
        item(help, "Installer Help", nil)
        add(help)
        return main
    }
}
