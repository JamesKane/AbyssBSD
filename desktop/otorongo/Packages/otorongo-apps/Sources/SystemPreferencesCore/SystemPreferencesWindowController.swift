// SPDX-License-Identifier: BSD-2-Clause
//
// The System Preferences window (PHASE6 S1): a toolbar with Show All and the
// panes the user keeps there, over either the Show All view or one pane. The
// window is 595 wide; a pane's own height decides the window's.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

@MainActor
@Responder
public final class SystemPreferencesWindowController: NSWindowController, NSToolbarDelegate {
    public static let width: CGFloat = 595
    public static let showAllHeight: CGFloat = 473   // `menu-1`: title bar, toolbar and the four groups
    public static let toolbarHeight: CGFloat = 56

    public let registry: PaneRegistry
    public let showAll: ShowAllView
    /// The toolbar's panes, after Show All and the divider (`menu-1`).
    public var toolbarPaneIDs = ["displays", "sound", "network", "startupDisk"]
    public private(set) var current: NSPreferencePane?
    public private(set) var currentID: String?
    private let toolbar = NSToolbar(identifier: "preferences")
    /// A line for each pane shown (`select <id>`) and each return to Show All (`showAll`): for the smoke tests.
    public var trace: (String) -> Void = { _ in }

    public init(registry: PaneRegistry = .standard()) {
        self.registry = registry
        showAll = ShowAllView(registry: registry, width: Self.width)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: Self.width,
                                              height: Self.showAllHeight - 23 - Self.toolbarHeight),
                          styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        super.init(window: window)
        window.title = "System Preferences"
        window.isReleasedWhenClosed = false
        toolbar.delegate = self
        window.toolbar = toolbar
        showAll.onSelect = { [weak self] in self?.select($0.id) }
        panel.contentView = showAll
        showAll.frame = NSRect(x: 0, y: 0, width: Self.width, height: Self.showAllHeight - 23 - Self.toolbarHeight)
    }

    public required init?(coder: NSCoder) { nil }

    var panel: NSWindow { window! }
    public func showPreferences() { panel.makeKeyAndOrderFront(nil) }

    /// Show a pane: it is told it will go and has gone, the new one that it will be and is shown.
    public func select(_ id: String) {
        guard let d = registry.pane(id) else { return }
        if currentID == id { return }
        trace("select \(id)")
        current?.willUnselect()
        let pane = d.make()
        pane.openPane = { [weak self] id in self?.select(id) }
        pane.willSelect()
        let view = pane.ensureMainView()
        let h = view.frame.height
        panel.contentView = view
        panel.setContentSize(NSSize(width: Self.width, height: h))
        view.frame = NSRect(x: 0, y: 0, width: Self.width, height: h)
        panel.title = d.title
        let old = current
        current = pane
        currentID = id
        old?.didUnselect()
        pane.didSelect()
    }

    @IBAction public func showAllPanes(_ sender: Any?) {
        guard current != nil else { return }
        trace("showAll")
        current?.willUnselect()
        let old = current
        let h = Self.showAllHeight - 23 - Self.toolbarHeight
        panel.contentView = showAll
        panel.setContentSize(NSSize(width: Self.width, height: h))
        showAll.frame = NSRect(x: 0, y: 0, width: Self.width, height: h)
        panel.title = "System Preferences"
        current = nil
        currentID = nil
        old?.didUnselect()
    }

    @IBAction public func selectPane(_ sender: Any?) {
        guard let item = sender as? NSToolbarItem else { return }
        select(item.itemIdentifier.rawValue)
    }

    // MARK: Toolbar

    public func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [NSToolbarItem.Identifier("showAll"), .separator] + toolbarPaneIDs.map { NSToolbarItem.Identifier($0) }
    }

    public func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                        willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        let item = NSToolbarItem(itemIdentifier: identifier)
        item.autovalidates = false
        item.target = self
        if identifier.rawValue == "showAll" {
            item.label = "Show All"
            item.image = NSImage(themeIcon: "icon.showAll", size: NSSize(width: 32, height: 32))
            item.action = Selector("showAllPanes:")
        } else if let d = registry.pane(identifier.rawValue) {
            item.label = d.title
            item.image = d.iconName.flatMap { NSImage(themeIcon: $0, size: NSSize(width: 32, height: 32)) }
            item.action = Selector("selectPane:")
        }
        return item
    }
}
