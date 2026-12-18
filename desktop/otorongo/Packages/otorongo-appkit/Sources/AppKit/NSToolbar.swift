// SPDX-License-Identifier: BSD-2-Clause
//
// NSToolbar and NSToolbarItem (PHASE4 S5.4), in Apple's shape; what is drawn
// is Jaguar's (NSToolbarView.swift). A toolbar asks its delegate for its
// items once it is on a window or its items are read, and not before, so an
// application may give the window its toolbar before or after the delegate.
//
// **Stored and not acted on:** `allowsUserCustomization` and the
// customisation palette, `autosavesConfiguration`, `sizeMode`, the selected
// item's highlight, `toolTip`, `menuFormRepresentation` and
// `visibilityPriority` (items that don't fit aren't shown, from the end; there
// is no overflow menu), `isBordered`, `isNavigational`,
// `showsBaselineSeparator` (Jaguar's line is always drawn). Toolbars with one
// identifier don't share their items. There is no `NSToolbarItemGroup`.
//
// **Unverified:** the enums' values and the standard identifiers' strings
// (from memory); that an item with no action, or whose target doesn't
// respond, is disabled; that default items post the will-add notification.

extension NSToolbar {
    public typealias Identifier = String
    public typealias DisplayMode = NSToolbarDisplayMode
    public typealias SizeMode = NSToolbarSizeMode
}

extension NSToolbarItem {
    public struct Identifier: RawRepresentable, Hashable, Sendable {
        public var rawValue: String
        public init(_ rawValue: String) { self.rawValue = rawValue }
        public init(rawValue: String) { self.rawValue = rawValue }

        public static let space = Identifier("NSToolbarSpaceItem")
        public static let flexibleSpace = Identifier("NSToolbarFlexibleSpaceItem")
        /// The dotted divider.
        public static let separator = Identifier("NSToolbarSeparatorItem")
        // These three send their actions up the responder chain; there is no
        // colour or font panel, and no printing, yet.
        public static let print = Identifier("NSToolbarPrintItem")
        public static let showColors = Identifier("NSToolbarShowColorsItem")
        public static let showFonts = Identifier("NSToolbarShowFontsItem")
        public static let customizeToolbar = Identifier("NSToolbarCustomizeToolbarItem")
    }

    /// Which items stay when there isn't room.
    public struct VisibilityPriority: RawRepresentable, Hashable, Comparable, Sendable {
        public static func < (a: Self, b: Self) -> Bool { a.rawValue < b.rawValue }
        public var rawValue: Int
        public init(_ rawValue: Int) { self.rawValue = rawValue }
        public init(rawValue: Int) { self.rawValue = rawValue }

        public static var standard: VisibilityPriority { VisibilityPriority(0) }
        public static var low: VisibilityPriority { VisibilityPriority(-1000) }
        public static var high: VisibilityPriority { VisibilityPriority(1000) }
        public static var user: VisibilityPriority { VisibilityPriority(2000) }
    }
}

/// The methods Apple's protocol has, all optional there: here each has a
/// default that does nothing.
public protocol NSToolbarDelegate: AnyObject {
    @MainActor func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
                            willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem?
    @MainActor func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier]
    @MainActor func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier]
    @MainActor func toolbarSelectableItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier]
    @MainActor func toolbarImmovableItemIdentifiers(_ toolbar: NSToolbar) -> Set<NSToolbarItem.Identifier>
    @MainActor func toolbar(_ toolbar: NSToolbar, itemIdentifier: NSToolbarItem.Identifier,
                            canBeInsertedAt index: Int) -> Bool
    @MainActor func toolbarWillAddItem(_ notification: Notification)
    @MainActor func toolbarDidRemoveItem(_ notification: Notification)
}

@MainActor extension NSToolbarDelegate {
    public func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
                        willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? { nil }
    public func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [] }
    public func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [] }
    public func toolbarSelectableItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [] }
    public func toolbarImmovableItemIdentifiers(_ toolbar: NSToolbar) -> Set<NSToolbarItem.Identifier> { [] }
    public func toolbar(_ toolbar: NSToolbar, itemIdentifier: NSToolbarItem.Identifier,
                        canBeInsertedAt index: Int) -> Bool { true }
    public func toolbarWillAddItem(_ notification: Notification) {}
    public func toolbarDidRemoveItem(_ notification: Notification) {}
}

/// How a toolbar item's target says whether it can be used.
public protocol NSToolbarItemValidation: AnyObject {
    @MainActor func validateToolbarItem(_ item: NSToolbarItem) -> Bool
}

#if OTO_OBJC
@objc(NSToolbar) @objcMembers
#endif
@MainActor
open class NSToolbar: NSObject {
    public static let willAddItemNotification = Notification.Name("NSToolbarWillAddItemNotification")
    public static let didRemoveItemNotification = Notification.Name("NSToolbarDidRemoveItemNotification")

    public let identifier: Identifier

    public init(identifier: Identifier) {
        self.identifier = identifier
        super.init()
    }

    public convenience override init() { self.init(identifier: "") }

    /// Set after the items were asked for, it is asked for them again.
    open weak var delegate: (any NSToolbarDelegate)? {
        didSet {
            // With none, the items there are stay.
            guard delegate !== oldValue, delegate != nil else { return }
            if loaded {
                for item in _items { item.toolbar = nil }
                _items = []
                loaded = false
            }
            _changed()
        }
    }

    // MARK: Looks and behaviour

    open var isVisible = true {
        didSet { if isVisible != oldValue { window?._toolbarSizeChanged() } }
    }
    /// Where the first item starts, for a toolbar measured to start
    /// elsewhere than `menu-1`'s (the Finder's, filemanager-2).
    @_spi(Otorongo) public var _leadingInset: CGFloat? { didSet { _changed() } }

    open var displayMode: DisplayMode = .default {
        didSet { if displayMode != oldValue { _changed() } }
    }
    open var sizeMode: SizeMode = .default
    open var showsBaselineSeparator = false
    open var allowsUserCustomization = false
    open var allowsExtensionItems = false
    open var autosavesConfiguration = false
    open var selectedItemIdentifier: NSToolbarItem.Identifier?
    open var centeredItemIdentifiers: Set<NSToolbarItem.Identifier> = []
    open var customizationPaletteIsRunning: Bool { false }
    open func runCustomizationPalette(_ sender: Any?) {}

    /// The window it is on.
    weak var window: NSWindow?

    // MARK: Items

    private var _items: [NSToolbarItem] = []
    private var loaded = false
    private var loading = false

    /// Ask for the default items, once.
    func _load() {
        guard !loaded, !loading, let delegate else { return }
        loading = true
        defer { loading = false }
        for identifier in delegate.toolbarDefaultItemIdentifiers(self) {
            insert(identifier, at: _items.count)
        }
        loaded = true
    }

    open var items: [NSToolbarItem] {
        _load()
        return _items
    }

    open var itemIdentifiers: [NSToolbarItem.Identifier] { items.map(\.itemIdentifier) }

    /// Those that fit: nil while the toolbar isn't on a window.
    open var visibleItems: [NSToolbarItem]? {
        guard let window, isVisible else { return nil }
        return window._toolbarView?._visibleItems
    }

    private func make(_ identifier: NSToolbarItem.Identifier) -> NSToolbarItem? {
        if let standard = NSToolbarItem._standard(identifier) { return standard }
        return delegate?.toolbar(self, itemForItemIdentifier: identifier, willBeInsertedIntoToolbar: true)
    }

    private func insert(_ identifier: NSToolbarItem.Identifier, at index: Int) {
        // Apple's delegate is to give a new item each time; one that is here
        // already isn't put in again.
        guard let item = make(identifier), !_items.contains(where: { $0 === item }) else { return }
        post(Self.willAddItemNotification, item) { delegate?.toolbarWillAddItem($0) }
        item.toolbar = self
        _items.insert(item, at: min(max(index, 0), _items.count))
        _changed()
    }

    private func post(_ name: Notification.Name, _ item: NSToolbarItem, to delegate: (Notification) -> Void) {
        let n = Notification(name: name, object: self, userInfo: ["item": item])
        delegate(n)
        NotificationCenter.default.post(n)
    }

    open func insertItem(withItemIdentifier itemIdentifier: NSToolbarItem.Identifier, at index: Int) {
        _load()
        insert(itemIdentifier, at: index)
    }

    open func removeItem(at index: Int) {
        _load()
        guard index >= 0, index < _items.count else { return }
        let item = _items.remove(at: index)
        item.toolbar = nil
        _changed()
        post(Self.didRemoveItemNotification, item) { delegate?.toolbarDidRemoveItem($0) }
    }

    open func removeItem(identifier: NSToolbarItem.Identifier) {
        while let index = items.firstIndex(where: { $0.itemIdentifier == identifier }) { removeItem(at: index) }
    }

    /// An item, or the toolbar's looks, changed.
    func _changed() { window?._toolbarSizeChanged() }

    /// An item changed only what it draws.
    func _itemRedraw() { window?._toolbarView?._refresh() }

    /// While the window validates by itself, as events end.
    var _validatingAutomatically = false

    /// Ask each visible item whether it can be used. The window does this
    /// by itself too, and then leaves alone the items that don't autovalidate.
    open func validateVisibleItems() {
        let automatic = _validatingAutomatically
        for item in visibleItems ?? [] where !automatic || item.autovalidates { item.validate() }
    }

    func _isSelectable(_ identifier: NSToolbarItem.Identifier) -> Bool {
        delegate?.toolbarSelectableItemIdentifiers(self).contains(identifier) ?? false
    }
}

#if OTO_OBJC
@objc(NSToolbarItem) @objcMembers
#endif
@MainActor
open class NSToolbarItem: NSObject {
    public let itemIdentifier: Identifier

    public init(itemIdentifier: Identifier) {
        self.itemIdentifier = itemIdentifier
        super.init()
    }

    open internal(set) weak var toolbar: NSToolbar?

    /// Under the icon.
    open var label = "" { didSet { if label != oldValue { toolbar?._changed() } } }
    open var paletteLabel = ""
    open var title = ""
    open var toolTip: String?
    open var image: NSImage? { didSet { if image !== oldValue { toolbar?._itemRedraw() } } }
    /// A view of the item's own, in place of the image: a search field, say.
    /// A control here is given the item's target, action and enablement as
    /// they are set.
    open var view: NSView? {
        didSet {
            guard view !== oldValue else { return }
            if let control = view as? NSControl {
                if let target { control.target = target }
                if let action { control.action = action }
            }
            sizeView()
            toolbar?._changed()
        }
    }
    open weak var target: AnyObject? { didSet { (view as? NSControl)?.target = target } }
    open var action: Selector? { didSet { (view as? NSControl)?.action = action } }
    open var tag = 0
    open var isEnabled = true {
        didSet {
            (view as? NSControl)?.isEnabled = isEnabled
            if isEnabled != oldValue { toolbar?._itemRedraw() }
        }
    }
    open var autovalidates = true
    open var isBordered = false
    open var isNavigational = false
    open var visibilityPriority = VisibilityPriority.standard
    open var menuFormRepresentation: NSMenuItem?
    /// For a view item: the least and most its view is given.
    /// The item's width in its toolbar, where a reference gives it and the
    /// rule from its label and picture doesn't (refcheck/toolbar-appkit.md).
    @_spi(Otorongo) public var _width: CGFloat?

    open var minSize = NSSize.zero {
        didSet { if minSize != oldValue { sizeView(); toolbar?._changed() } }
    }
    open var maxSize = NSSize.zero {
        didSet { if maxSize != oldValue { sizeView(); toolbar?._changed() } }
    }
    open var allowsDuplicatesInToolbar: Bool { false }

    /// Bring the view within the sizes given; a zero `maxSize` sets no limit.
    private func sizeView() {
        guard let view else { return }
        var size = view.frame.size
        if maxSize.width > 0 { size.width = min(size.width, maxSize.width) }
        if maxSize.height > 0 { size.height = min(size.height, maxSize.height) }
        size.width = max(size.width, minSize.width)
        size.height = max(size.height, minSize.height)
        if size != view.frame.size { view.setFrameSize(size) }
    }

    open var isVisible: Bool { toolbar?.visibleItems?.contains { $0 === self } ?? false }

    /// The divider and the spaces: nothing to press.
    var _isSpacer: Bool {
        itemIdentifier == .space || itemIdentifier == .flexibleSpace || itemIdentifier == .separator
    }

    /// Enable the item if its action has somewhere to go, and the target
    /// doesn't say no. An item with a view is left alone: a subclass
    /// validates it.
    open func validate() {
        guard view == nil, !_isSpacer else { return }
        guard let action else { isEnabled = false; return }
        let app = NSApplication.shared
        guard let found = app.target(forAction: action, to: target, from: self) as AnyObject? else {
            isEnabled = false
            return
        }
        isEnabled = (found as? any NSToolbarItemValidation)?.validateToolbarItem(self) ?? true
    }

    static func _standard(_ identifier: Identifier) -> NSToolbarItem? {
        let item = NSToolbarItem(itemIdentifier: identifier)
        let label: String, action: String
        switch identifier {
        case .space, .flexibleSpace, .separator: return item
        case .print: (label, action) = ("Print", "printDocument:")
        case .showColors: (label, action) = ("Colors", "orderFrontColorPanel:")
        case .showFonts: (label, action) = ("Fonts", "orderFrontFontPanel:")
        case .customizeToolbar: (label, action) = ("Customize", "runToolbarCustomizationPalette:")
        default: return nil
        }
        item.label = label
        item.paletteLabel = label
        item.action = Selector(action)
        return item
    }
}
