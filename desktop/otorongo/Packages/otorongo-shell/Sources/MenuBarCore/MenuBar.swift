// SPDX-License-Identifier: BSD-2-Clause
//
// The menu bar (PHASE4 S2.5): what it shows for the application in front,
// where each title is, and what choosing does. Drawing is MenuBarView's.
//
// Left to right: the system menu, then the front application's menus, the
// first under the application's name in bold. An application with no menus
// has its name alone, and with no application in front the name is "Finder",
// whose menus arrive with it (S5).

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import OtoText
import WaylandClient

/// The bar's geometry, measured from the 10.2 references `empty` and `full`
/// (Themes/Aqua/METRICS.md, "Menu bar titles"); not yet judged against them
/// (S2.9).
package enum MenuBarMetrics {
    package static let height: CGFloat = 22
    /// The system menu's title, which holds its mark.
    package static let systemX: CGFloat = 11
    package static let systemWidth: CGFloat = 34
    /// The mark itself, from the title's left and the bar's top.
    package static let markRect = CGRect(x: 9, y: 3, width: 15, height: 16)
    /// Titles touch; each has this much either side of its text.
    package static let titlePadding: CGFloat = 9
    package static let fontSize: CGFloat = 14
    /// The text's baseline, from the bar's top.
    package static let baseline: CGFloat = 16
}

@MainActor
package final class MenuBar {
    /// One title, as drawn.
    package struct Item {
        package let text: String
        package let isSystem: Bool
        package let isBold: Bool
        package let menu: NSMenu
        /// In the bar window's base coordinates.
        package let frame: NSRect
    }

    package private(set) var items: [Item] = []
    package let tracker: MenuBarTracker
    /// The titles, or which is open, changed.
    package var onChange: (() -> Void)?
    /// One line for each change of state, for tests and the session log.
    package var trace: ((String) -> Void)?
    /// A choice in the system menu.
    package var onSystemCommand: ((SystemCommand) -> Void)?

    private let calls: any MenuCalls
    private let system = SystemMenu.make()
    /// The application's name, when it has no menus to open under it.
    private let nameOnly = NSMenu(title: "")
    private var application: AppMenus?
    private var front = ShellFocus(app: 0, appID: "", menuAddress: "")
    private var traced = ""

    package init(window: NSWindow, calls: any MenuCalls) {
        self.calls = calls
        tracker = MenuBarTracker(window: window)
        tracker.onOpen = { [weak self] menu in
            guard let self else { return }
            if menu !== self.system { self.application?.validate() }
        }
        tracker.onChoose = { [weak self] item in self?.chose(item) }
        tracker.onOpenChange = { [weak self] in
            guard let self else { return }
            self.trace?(self.tracker.openIndex.map { "open \($0)" } ?? "closed")
            self.onChange?()
        }
        layOut()
    }

    /// Another application came to the front, or the front one's menus moved.
    package func follow(_ new: ShellFocus) {
        guard new != front else { return }
        let sameMenus = new.menuAddress == front.menuAddress
        front = new
        if !sameMenus {
            application?.close()
            application = nil
            if !new.menuAddress.isEmpty {
                let menus = AppMenus(address: new.menuAddress, calls: calls)
                application = menus
                menus.onChange = { [weak self] in
                    self?.layOut()
                    self?.tracker.itemsChanged()
                }
                menus.start()
            }
        }
        layOut()
    }

    /// The name in bold: the application's own, or what its id suggests.
    package var applicationName: String {
        if let name = application?.appName, !name.isEmpty { return name }
        guard front.app != 0 else { return "Finder" }
        return Self.name(fromAppID: front.appID)
    }

    /// `org.example.draw` is called "Draw".
    package static func name(fromAppID id: String) -> String {
        let bytes = Array(id.utf8)
        var last = bytes.split(separator: UInt8(ascii: ".")).last.map(Array.init) ?? []
        if let first = last.first, (UInt8(ascii: "a")...UInt8(ascii: "z")).contains(first) { last[0] = first - 32 }
        return last.isEmpty ? "Application" : String(decoding: last, as: UTF8.self)
    }

    private func layOut() {
        var out = [Item(text: "", isSystem: true, isBold: false, menu: system,
                        frame: NSRect(x: MenuBarMetrics.systemX, y: 0, width: MenuBarMetrics.systemWidth,
                                      height: MenuBarMetrics.height))]
        var x = MenuBarMetrics.systemX + MenuBarMetrics.systemWidth
        func add(_ text: String, _ menu: NSMenu, bold: Bool) {
            let width = (Self.width(of: text, bold: bold) + 2 * MenuBarMetrics.titlePadding).rounded()
            out.append(Item(text: text, isSystem: false, isBold: bold, menu: menu,
                            frame: NSRect(x: x, y: 0, width: width, height: MenuBarMetrics.height)))
            x += width
        }
        let menus = application?.menus ?? []
        add(applicationName, menus.first ?? nameOnly, bold: true)
        for menu in menus.dropFirst() { add(menu.title, menu, bold: false) }
        items = out
        tracker.setTitles(out.map { MenuBarTracker.Title(menu: $0.menu, frame: $0.frame) })
        let now = "titles " + out.dropFirst().map(\.text).joined(separator: " | ")
        if now != traced {
            traced = now
            trace?(now)
        }
        onChange?()
    }

    static func width(of text: String, bold: Bool) -> CGFloat {
        Shaper.shape(text, size: MenuBarMetrics.fontSize, fonts: Appearance.fonts(.chrome, bold: bold)).width
    }

    private func chose(_ item: NSMenuItem) {
        if let command = SystemMenu.command(of: item) {
            trace?("chose \(command.rawValue)")
            onSystemCommand?(command)
        } else if application?.choose(item) == true {
            trace?("chose \(item.title)")
        }
    }
}
