// SPDX-License-Identifier: BSD-2-Clause
//
// The panes that are built, put in the places of their placeholders.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

@MainActor
public enum StandardPanes {
    public static func registry(store: PreferenceStore = PreferenceStore()) -> PaneRegistry {
        let r = PaneRegistry.standard()
        func build(_ id: String, _ make: @escaping @MainActor () -> NSPreferencePane) {
            guard let d = r.pane(id) else { return }
            r.register(PaneDescriptor(id: id, title: d.title, group: d.group, iconName: d.iconName, make: make))
        }
        build("general") { GeneralPane(store: store) }
        return r
    }
}
