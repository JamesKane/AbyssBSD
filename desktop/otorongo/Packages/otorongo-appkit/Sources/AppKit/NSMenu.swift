// SPDX-License-Identifier: BSD-2-Clause
//
// NSMenu and NSMenuItem (PHASE3 P3.6): the menu tree, its validation through
// the responder chain, and key equivalents. Jaguar's classes in the modern
// SDK's spellings, from Apple's public documentation; later additions are
// marked with the macOS version that brought them.
//
// Nothing here draws a menu bar: that is SystemUIServer's (Phase 4). The
// main menu is published over MenuWire (MenuExport.swift), and pop-up and
// context menus are tracked by MenuTracking.swift.

// MARK: - Function keys

/// The characters a function key types (Cocoa's `NSEvent` function-key
/// constants), so key equivalents and menu tracking can name them.
public let NSUpArrowFunctionKey = 0xF700
public let NSDownArrowFunctionKey = 0xF701
public let NSLeftArrowFunctionKey = 0xF702
public let NSRightArrowFunctionKey = 0xF703
public let NSDeleteFunctionKey = 0xF728
/// Return, Enter, Backspace (Mac "delete"), Tab, Escape and Space as
/// characters.
public let NSCarriageReturnCharacter = 0x000D
public let NSEnterCharacter = 0x0003
public let NSBackspaceCharacter = 0x0008
public let NSDeleteCharacter = 0x007F
public let NSTabCharacter = 0x0009

// MARK: - Validation

/// Asked by a menu, before it is shown or a key equivalent is tried, whether
/// an item can be chosen now. Jaguar's informal protocol; a formal protocol
/// since 10.14, and natively one must conform to it, as there is no runtime
/// to ask whether an object implements the method.
public protocol NSMenuItemValidation: AnyObject {
    @MainActor func validateMenuItem(_ menuItem: NSMenuItem) -> Bool
}

// MARK: - NSMenuItem

/// A menu's delegate: each method is optional, as Apple's pages have them.
public protocol NSMenuDelegate: AnyObject {
    @MainActor func menuNeedsUpdate(_ menu: NSMenu)
    @MainActor func menuWillOpen(_ menu: NSMenu)
    @MainActor func menuDidClose(_ menu: NSMenu)
}

extension NSMenuDelegate {
    public func menuNeedsUpdate(_ menu: NSMenu) {}
    public func menuWillOpen(_ menu: NSMenu) {}
    public func menuDidClose(_ menu: NSMenu) {}
}

#if OTO_OBJC
@objc(NSMenuItem) @objcMembers
#endif
@MainActor
open class NSMenuItem: NSObject {
    /// A separator line (12 px of plain paper in Jaguar).
    open class func separator() -> NSMenuItem {    // 10.0 `separatorItem`
        let i = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        i._isSeparator = true
        i.isEnabled = false
        return i
    }

    // A validator may set the title or the mark each time it is asked: only
    // a new value is a change, or the menu bar would hear of one every time.
    open var title: String { didSet { if title != oldValue { changed() } } }
    open var action: Selector? { didSet { changed() } }
    open weak var target: AnyObject?
    /// A picture before the title.
    open var image: NSImage? { didSet { if image !== oldValue { menu?._itemChanged() } } }
    /// The key: a character, uppercase meaning Shift as Cocoa reads it.
    open var keyEquivalent: String { didSet { changed() } }
    /// The modifiers besides the key; ⌘ by default.
    open var keyEquivalentModifierMask: NSEvent.ModifierFlags = .command { didSet { changed() } }
    open var state: NSControlStateValue = .off { didSet { if state != oldValue { changed() } } }
    open var isEnabled = true { didSet { if isEnabled != oldValue { changed() } } }
    open var tag = 0
    open var representedObject: Any?
    open var isHidden = false { didSet { changed() } }  // 10.5
    open var submenu: NSMenu? {
        didSet {
            oldValue?.supermenu = nil
            submenu?.supermenu = menu
            changed()
        }
    }
    /// The menu the item is in. `NSMenu` keeps it; setting it here changes
    /// only the link (a submenu's `supermenu` follows), not any menu's items.
    open weak var menu: NSMenu? { didSet { submenu?.supermenu = menu } }

    fileprivate var _isSeparator = false
    open var isSeparatorItem: Bool { _isSeparator }
    open var hasSubmenu: Bool { submenu != nil }

    public init(title string: String, action selector: Selector?, keyEquivalent charCode: String) {
        title = string
        action = selector
        keyEquivalent = charCode
        super.init()
    }

    private func changed() { menu?._itemChanged() }

    // MARK: Key equivalents

    /// Whether `event` presses this item's key equivalent. As Jaguar
    /// matched: Caps Lock is ignored; an uppercase key equivalent means
    /// Shift, as does Shift held with a letter; the modifiers must be exactly
    /// the item's (⌘, ⇧, ⌥, ⌃).
    func _matches(_ event: NSEvent) -> Bool {
        guard event.type == .keyDown, !keyEquivalent.isEmpty else { return false }
        guard let pressed = KeyPress(event: event), let mine = KeyPress(item: self) else { return false }
        return pressed == mine
    }

    /// The key and modifiers of a press or of an item's equivalent, in one
    /// form: the character lowercased, Shift a modifier.
    struct KeyPress: Equatable {
        var key: String
        var modifiers: NSEvent.ModifierFlags

        static let relevant: NSEvent.ModifierFlags = [.command, .shift, .option, .control]

        init?(event: NSEvent) {
            guard let raw = event.charactersIgnoringModifiers, !raw.isEmpty else { return nil }
            var mods = event.modifierFlags.intersection(Self.relevant)
            if Self.isUppercaseLetter(raw) { mods.insert(.shift) }
            key = raw.lowercased()
            modifiers = mods
        }

        @MainActor init?(item: NSMenuItem) {
            let raw = item.keyEquivalent
            guard !raw.isEmpty else { return nil }
            var mods = item.keyEquivalentModifierMask.intersection(Self.relevant)
            if Self.isUppercaseLetter(raw) { mods.insert(.shift) }
            key = raw.lowercased()
            modifiers = mods
        }

        static func isUppercaseLetter(_ s: String) -> Bool {
            s.unicodeScalars.count == 1 && s.lowercased() != s && s.uppercased() == s
        }
    }

    // MARK: Validation

    /// Whether the item can be chosen now, as an auto-enabling menu asks:
    /// an item with no action is disabled (unless it opens a submenu); one
    /// whose target (explicit, or found along the responder chain) lacks the
    /// action is disabled; otherwise the target's `validateMenuItem(_:)`
    /// decides, if it has one.
    func _validated() -> Bool {
        if hasSubmenu { return true }
        guard let action else { return menu?._itemsWithoutActionAreEnabled ?? false }
        let app = NSApplication.shared
        guard let t = app.target(forAction: action, to: target, from: self) as AnyObject? else { return false }
        if let v = t as? NSMenuItemValidation { return v.validateMenuItem(self) }
        return true
    }
}

// MARK: - NSMenu

#if OTO_OBJC
@objc(NSMenu) @objcMembers
#endif
@MainActor
open class NSMenu: NSObject {
    /// Told before the menu shows, and after.
    open weak var delegate: (any NSMenuDelegate)?

    /// The menu is about to be shown: the delegate fills it, it is
    /// validated, and the delegate hears that it opens.
    func _willShow() {
        delegate?.menuNeedsUpdate(self)
        update()
        delegate?.menuWillOpen(self)
    }

    func _didClose() { delegate?.menuDidClose(self) }

    /// The menu bar is about to show this menu: as `_willShow`, with its
    /// submenus filled too, which the bar shows with no further word.
    func _willShowInBar() {
        func fill(_ menu: NSMenu, depth: Int) {
            menu.delegate?.menuNeedsUpdate(menu)
            guard depth < 4 else { return }
            for i in menu.items { if let sub = i.submenu { fill(sub, depth: depth + 1) } }
        }
        fill(self, depth: 0)
        delegate?.menuWillOpen(self)
    }

    open var title: String { didSet { _itemChanged() } }
    /// The items, in order. Setting it removes and adds items as the methods
    /// below do, as one change; as with `insertItem`, an item can't come from
    /// another menu, or appear twice.
    open var items: [NSMenuItem] {
        get { _items }
        set {
            var staying: Set<ObjectIdentifier> = []
            for i in newValue {
                precondition(i.menu == nil || i.menu === self, "the item is already in a menu")
                precondition(staying.insert(ObjectIdentifier(i)).inserted, "the item is in the new items twice")
            }
            let old = _items
            _items = newValue
            for i in old where !staying.contains(ObjectIdentifier(i)) { i.menu = nil }
            for i in newValue where i.menu !== self { i.menu = self }
            _itemChanged()
        }
    }
    private var _items: [NSMenuItem] = []
    /// The menu this one is a submenu of.
    open internal(set) weak var supermenu: NSMenu?
    /// Whether validation sets each item's `isEnabled` before the menu is
    /// shown or a key equivalent is tried (true by default, as in Cocoa).
    open var autoenablesItems = true
    /// A pop-up button's menu: its items have no action of their own (the
    /// button sends its action), so validation leaves them enabled.
    var _itemsWithoutActionAreEnabled = false

    public init(title: String) {
        self.title = title
        super.init()
    }

    public convenience override init() { self.init(title: "") }

    open var numberOfItems: Int { items.count }

    // MARK: Items

    open func addItem(_ newItem: NSMenuItem) { insertItem(newItem, at: items.count) }

    @discardableResult
    open func addItem(withTitle string: String, action selector: Selector?, keyEquivalent charCode: String) -> NSMenuItem {
        let i = NSMenuItem(title: string, action: selector, keyEquivalent: charCode)
        addItem(i)
        return i
    }

    open func insertItem(_ newItem: NSMenuItem, at index: Int) {
        precondition(newItem.menu == nil, "the item is already in a menu")
        _items.insert(newItem, at: index)
        newItem.menu = self
        _itemChanged()
    }

    @discardableResult
    open func insertItem(withTitle string: String, action selector: Selector?, keyEquivalent charCode: String,
                         at index: Int) -> NSMenuItem {
        let i = NSMenuItem(title: string, action: selector, keyEquivalent: charCode)
        insertItem(i, at: index)
        return i
    }

    open func removeItem(_ item: NSMenuItem) {
        let i = index(of: item)
        guard i >= 0 else { return }
        removeItem(at: i)
    }

    open func removeItem(at index: Int) {
        let item = _items.remove(at: index)
        item.menu = nil
        _itemChanged()
    }

    open func removeAllItems() {   // 10.6
        for i in items { i.menu = nil }
        _items = []
        _itemChanged()
    }

    open func item(at index: Int) -> NSMenuItem? { items.indices.contains(index) ? items[index] : nil }
    open func item(withTitle title: String) -> NSMenuItem? { items.first { $0.title == title } }
    open func item(withTag tag: Int) -> NSMenuItem? { items.first { $0.tag == tag } }
    open func index(of item: NSMenuItem) -> Int { items.firstIndex { $0 === item } ?? -1 }
    open func indexOfItem(withTitle title: String) -> Int { items.firstIndex { $0.title == title } ?? -1 }
    open func indexOfItem(withTag tag: Int) -> Int { items.firstIndex { $0.tag == tag } ?? -1 }

    open func setSubmenu(_ menu: NSMenu?, for item: NSMenuItem) { item.submenu = menu }

    // MARK: Validation

    /// Validate every item now (Cocoa does this before showing a menu and
    /// before trying its key equivalents), submenus included.
    open func update() {
        guard autoenablesItems else { return }
        for i in items where !i.isSeparatorItem {
            i.isEnabled = i._validated()
            i.submenu?.update()
        }
    }

    // MARK: Key equivalents

    /// Perform the action of the first enabled item, here or in a submenu,
    /// whose key equivalent `event` presses. False when none matches.
    open func performKeyEquivalent(with event: NSEvent) -> Bool {
        // A menu filled as it opens must be filled for its keys too.
        delegate?.menuNeedsUpdate(self)
        for i in items where !i.isSeparatorItem && !i.isHidden {
            if let sub = i.submenu {
                if sub.performKeyEquivalent(with: event) { return true }
                continue
            }
            guard i._matches(event) else { continue }
            // Only the item the key presses is validated (Apple's page for
            // `menuNeedsUpdate(_:)`).
            if autoenablesItems { i.isEnabled = i._validated() }
            guard i.isEnabled, let action = i.action else { return false }
            return NSApplication.shared.sendAction(action, to: i.target, from: i)
        }
        return false
    }

    // MARK: Changes

    /// Something visible in this menu or below it changed: whoever shows it
    /// (the MenuWire export) hears once per turn of the run loop.
    func _itemChanged() {
        var root: NSMenu = self
        while let s = root.supermenu { root = s }
        NSApplication.shared._menuChanged(root)
    }

    // MARK: Context menus

    /// Show `menu` at `event`'s location in `view`'s window and track it
    /// until an item is chosen or it is dismissed; the chosen item's action
    /// is sent before this returns.
    open class func popUpContextMenu(_ menu: NSMenu, with event: NSEvent, for view: NSView) {
        guard let window = view.window else { return }
        let at = NSRect(origin: event.locationInWindow, size: .zero)
        _ = MenuTracking.run(menu, in: window, anchor: at, checked: nil)
    }
}
