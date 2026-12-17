// SPDX-License-Identifier: BSD-2-Clause
//
// oto-prefsscene: System Preferences' windows showing what the references show,
// for otorongo-refcheck's live scenes (PHASE6). A development tool, not part of
// the product.
//
//   oto-prefsscene --scene showall|NAME
//
// `showall` is `menu-1`; any other name is a pane id, shown as `select` shows it.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import SystemPreferencesCore
import SystemPreferencesPanes

@MainActor final class Scene: NSObject, NSApplicationDelegate {
    let name: String
    private var controller: SystemPreferencesWindowController?
    init(_ name: String) { self.name = name }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let c = SystemPreferencesWindowController(registry: StandardPanes.registry(store: PreferenceStore(suiteName: "com.otorongo.prefsscene")))
        controller = c
        if name != "showall" { c.select(name) }
        c.window?.setFrameOrigin(NSPoint(x: 14, y: 0))
        c.showPreferences()
    }
}

let arguments = CommandLine.arguments
guard arguments.count == 3, arguments[1] == "--scene" else {
    FileHandle.standardError.write(Data("usage: oto-prefsscene --scene NAME\n".utf8))
    exit(2)
}
MainActor.assumeIsolated {
    let scene = Scene(arguments[2])
    NSApplication.shared.delegate = scene
    withExtendedLifetime(scene) { NSApplication.shared.run() }
}
