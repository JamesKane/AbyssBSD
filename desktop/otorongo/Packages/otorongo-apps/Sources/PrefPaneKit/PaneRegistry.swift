// SPDX-License-Identifier: BSD-2-Clause
//
// The panes System Preferences lists and how it groups them: the Show All view
// of Jaguar's `menu-1`, in four groups. Classic is not here (Classic is a
// non-goal: VISION §6).

@_spi(Otorongo) import AppKit
import Foundation

public enum PaneGroup: Int, CaseIterable, Sendable {
    case personal, hardware, internetNetwork, system

    public var title: String {
        switch self {
        case .personal: "Personal"
        case .hardware: "Hardware"
        case .internetNetwork: "Internet & Network"
        case .system: "System"
        }
    }
}

public struct PaneDescriptor: Identifiable {
    public let id: String
    /// What the icon's caption and the window's title say.
    public let title: String
    public let group: PaneGroup
    /// The theme's icon (`icons/prefs.dl`); nil where there is none yet.
    public let iconName: String?
    public let make: @MainActor () -> NSPreferencePane

    public init(id: String, title: String, group: PaneGroup, iconName: String?,
                make: @escaping @MainActor () -> NSPreferencePane) {
        self.id = id; self.title = title; self.group = group; self.iconName = iconName; self.make = make
    }
}

/// A pane that is listed and not built yet: it says so and changes nothing.
@MainActor
public final class PlaceholderPane: NSPreferencePane {
    public let title: String
    public init(title: String) { self.title = title; super.init() }

    public override func loadMainView() -> NSView {
        let v = NSView(frame: NSRect(x: 0, y: 0, width: 595, height: 200))
        let l = NSTextField(labelWithString: "The \(title) preferences are not built yet.")
        l.font = NSFont.systemFont(ofSize: 13)
        l.alignment = .center
        l.frame = NSRect(x: 0, y: 92, width: 595, height: 16)
        v.addSubview(l)
        return v
    }
}

@MainActor
public final class PaneRegistry {
    public private(set) var panes: [PaneDescriptor] = []

    public init(_ panes: [PaneDescriptor] = []) { self.panes = panes }

    public func pane(_ id: String) -> PaneDescriptor? { panes.first { $0.id == id } }
    public func panes(in group: PaneGroup) -> [PaneDescriptor] { panes.filter { $0.group == group } }

    /// Put a built pane in the place of a listed one (or add it at the end).
    public func register(_ d: PaneDescriptor) {
        if let i = panes.firstIndex(where: { $0.id == d.id }) { panes[i] = d } else { panes.append(d) }
    }

    /// Jaguar's list, every pane a placeholder until it is built (PHASE6 §2 S2).
    public static func standard() -> PaneRegistry {
        func p(_ id: String, _ title: String, _ group: PaneGroup, _ icon: String?) -> PaneDescriptor {
            PaneDescriptor(id: id, title: title, group: group, iconName: icon) { PlaceholderPane(title: title) }
        }
        return PaneRegistry([
            p("desktop", "Desktop", .personal, "icon.desktop"),
            p("dock", "Dock", .personal, "icon.dock"),
            p("general", "General", .personal, "icon.general"),
            p("international", "International", .personal, "icon.international"),
            p("loginItems", "Login Items", .personal, "icon.loginItems"),
            p("myAccount", "My Account", .personal, "icon.myAccount"),
            p("screenEffects", "Screen Effects", .personal, "icon.screenEffects"),
            p("cdsDvds", "CDs & DVDs", .hardware, "icon.cdsDvds"),
            p("colorSync", "ColorSync", .hardware, nil),
            p("displays", "Displays", .hardware, "icon.displays"),
            p("energySaver", "Energy Saver", .hardware, "icon.energySaver"),
            p("keyboard", "Keyboard", .hardware, "icon.keyboard"),
            p("mouse", "Mouse", .hardware, "icon.mouse"),
            p("sound", "Sound", .hardware, "icon.sound"),
            p("internet", "Internet", .internetNetwork, "icon.internetIcon"),
            p("network", "Network", .internetNetwork, "icon.network"),
            p("quickTime", "QuickTime", .internetNetwork, nil),
            p("sharing", "Sharing", .internetNetwork, "icon.sharing"),
            p("accounts", "Accounts", .system, "icon.accounts"),
            p("dateTime", "Date & Time", .system, "icon.dateTime"),
            p("softwareUpdate", "Software Update", .system, "icon.softwareUpdate"),
            p("speech", "Speech", .system, nil),
            p("startupDisk", "Startup Disk", .system, "icon.startupDisk"),
            p("universalAccess", "Universal Access", .system, "icon.universalAccess"),
        ])
    }
}
