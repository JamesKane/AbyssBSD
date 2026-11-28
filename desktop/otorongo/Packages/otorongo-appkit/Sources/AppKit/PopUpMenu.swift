// SPDX-License-Identifier: BSD-2-Clause
//
// What a pop-up button does with its menu (PHASE3 P3.6): the items, which
// one is selected, the pull-down variant, and tracking the menu when the
// button is pressed. `NSPopUpButton` and `NSPopUpButtonCell` (Jaguar:
// NSButton and NSButtonCell subclasses, P3.5) keep one of these and forward
// their menu methods to it, so the cell classes stay thin and this part is
// tested without them.
//
// Jaguar's rules, from Apple's documentation: a pop-up list shows the
// selected item's title and opens with that item over the button, checked;
// a pull-down list always shows its first item as its title, never selects
// it, and opens below the button with the first item hidden.

@_spi(Otorongo)
@MainActor
public final class PopUpMenuModel {
    public let menu: NSMenu
    public var pullsDown: Bool
    public private(set) var indexOfSelectedItem = -1

    public init(pullsDown: Bool = false) {
        menu = NSMenu(title: "")
        menu._itemsWithoutActionAreEnabled = true
        self.pullsDown = pullsDown
    }

    // MARK: Items

    public var numberOfItems: Int { menu.numberOfItems }
    public var itemArray: [NSMenuItem] { menu.items }
    public var itemTitles: [String] { menu.items.map(\.title) }

    public func addItem(withTitle title: String) {
        menu.addItem(withTitle: title, action: nil, keyEquivalent: "")
        if indexOfSelectedItem < 0, !pullsDown { indexOfSelectedItem = 0 }
    }

    public func addItems(withTitles titles: [String]) { for t in titles { addItem(withTitle: t) } }

    public func insertItem(withTitle title: String, at index: Int) {
        menu.insertItem(withTitle: title, action: nil, keyEquivalent: "", at: index)
        if indexOfSelectedItem >= index { indexOfSelectedItem += 1 }
        if indexOfSelectedItem < 0, !pullsDown { indexOfSelectedItem = 0 }
    }

    public func removeItem(at index: Int) {
        menu.removeItem(at: index)
        if indexOfSelectedItem == index { indexOfSelectedItem = menu.numberOfItems > 0 && !pullsDown ? 0 : -1 }
        else if indexOfSelectedItem > index { indexOfSelectedItem -= 1 }
    }

    public func removeAllItems() {
        menu.removeAllItems()
        indexOfSelectedItem = -1
    }

    public func item(at index: Int) -> NSMenuItem? { menu.item(at: index) }
    public func item(withTitle title: String) -> NSMenuItem? { menu.item(withTitle: title) }
    public func indexOfItem(withTitle title: String) -> Int { menu.indexOfItem(withTitle: title) }
    public func indexOfItem(withTag tag: Int) -> Int { menu.indexOfItem(withTag: tag) }

    // MARK: Selection

    public var selectedItem: NSMenuItem? { menu.item(at: indexOfSelectedItem) }
    public var titleOfSelectedItem: String? { selectedItem?.title }

    public func selectItem(at index: Int) {
        indexOfSelectedItem = menu.items.indices.contains(index) ? index : -1
    }

    public func selectItem(_ item: NSMenuItem?) {
        indexOfSelectedItem = item.flatMap { menu.index(of: $0) } ?? -1
    }

    @discardableResult
    public func selectItem(withTitle title: String) -> Bool {
        let i = menu.indexOfItem(withTitle: title)
        guard i >= 0 else { return false }
        indexOfSelectedItem = i
        return true
    }

    /// What the button shows: the selected item's title, or for a pull-down
    /// the first item's.
    public var displayedTitle: String {
        if pullsDown { return menu.item(at: 0)?.title ?? "" }
        return titleOfSelectedItem ?? ""
    }

    // MARK: Tracking

    /// The menu as it opens: a pull-down hides its first item (the title).
    func menuToShow() -> NSMenu {
        guard pullsDown, menu.numberOfItems > 0 else { return menu }
        let shown = NSMenu(title: menu.title)
        shown.autoenablesItems = menu.autoenablesItems
        shown._itemsWithoutActionAreEnabled = true
        for (i, item) in menu.items.enumerated() where i > 0 {
            let copy = NSMenuItem(title: item.title, action: item.action, keyEquivalent: item.keyEquivalent)
            copy.target = item.target
            copy.tag = item.tag
            copy.representedObject = item.representedObject
            copy.isEnabled = item.isEnabled
            copy.state = item.state
            shown.addItem(copy)
        }
        return shown
    }

    /// Open the menu over the button (`frame`, window base coordinates)
    /// without waiting; a choice selects the item (a pop-up list) and sends
    /// its action, then `done` is told.
    @discardableResult
    public func beginTracking(in window: NSWindow, buttonFrame frame: NSRect,
                              done: @escaping (NSMenuItem?) -> Void = { _ in }) -> MenuTracker? {
        let shown = menuToShow()
        let checked = pullsDown ? nil : selectedItem
        return MenuTracking.begin(shown, in: window, anchor: frame, checked: checked) { [weak self] item in
            guard let self, let item else { done(nil); return }
            if !self.pullsDown { self.selectItem(item) }
            done(self.pullsDown ? self.menu.item(withTitle: item.title) : item)
        }
    }
}
