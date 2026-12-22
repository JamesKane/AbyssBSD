// SPDX-License-Identifier: BSD-2-Clause
//
// The panes that are built, put in the places of their placeholders.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

@MainActor
public enum StandardPanes {
    public static func registry(store given: PreferenceStore? = nil, sceneClock: Date? = nil) -> PaneRegistry {
        let store = given ?? PreferenceStore()
        let r = PaneRegistry.standard()
        func build(_ id: String, _ make: @escaping @MainActor () -> NSPreferencePane) {
            guard let d = r.pane(id) else { return }
            r.register(PaneDescriptor(id: id, title: d.title, group: d.group, iconName: d.iconName, make: make))
        }
        build("general") { GeneralPane(store: store) }
        build("energySaver") { EnergySaverPane(store: store) }
        build("international") { InternationalPane(store: store) }
        // A scene (`oto-prefsscene`) fixes the clock and opens the padlock, as the references show.
        build("dateTime") {
            sceneClock.map { c in DateTimePane(store: store, sender: { _ in (.failed, "scene") }, now: { c },
                                               timeZone: "America/Los_Angeles", startsUnlocked: true) }
                ?? DateTimePane(store: store)
        }
        build("displays") { DisplaysPane(store: store) }
        build("keyboard") { KeyboardPane(store: store) }
        build("mouse") { MousePane(store: store) }
        build("myAccount") { MyAccountPane() }
        build("accounts") { AccountsPane() }
        build("loginItems") { LoginItemsPane(store: store) }
        build("sound") { SoundPane(store: store) }
        build("network") { NetworkPane() }
        build("sharing") { SharingPane() }
        build("softwareUpdate") { SoftwareUpdatePane() }
        build("startupDisk") { StartupDiskPane(store: store) }
        // Its own domain when run for real: the menu bar's process reads it to lock the screen when idle.
        build("screenEffects") { ScreenEffectsPane(store: given ?? PreferenceStore(suiteName: ScreenEffectsKeys.domain)) }
        build("universalAccess") { UniversalAccessPane(store: store) }
        build("desktop") { DesktopPane(store: store) }
        build("dock") { DockPane() }
        build("cdsDvds") { CDsDVDsPane(store: store) }
        build("colorSync") { ColorSyncPane(store: store) }
        build("internet") { InternetPane(store: store) }
        build("quickTime") { QuickTimePane(store: store) }
        build("speech") { SpeechPane(store: store) }
        return r
    }

    /// Clicks `pane`'s padlock, for a scene.
    public static func clickPadlock(of pane: NSPreferencePane?) {
        ((pane as? SharingPane)?.strip ?? (pane as? DateTimePane)?.strip)?.onToggle()
    }
}
