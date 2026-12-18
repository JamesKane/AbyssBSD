// SPDX-License-Identifier: BSD-2-Clause
//
// NSTabView and NSTabViewItem (PHASE5 T2), drawn with Appearance's `tabpane`
// and `tab` (verified: power-1, display-1, timedate-1). Tabs sit centred
// above the pane, 23 px tall, side by side; the selected one opens into the
// pane's band (`tab.merge`). A tab is its label's width and 12 px each side
// (**unverified**: the references show one set of labels). Only the top-tab
// types are drawn; the others (bottom, left, right) take the top's form.
// Keyboard selection of tabs is not built.

@_spi(Otorongo) internal import Appearance

public enum NSTabViewType: Int, Sendable {
    case topTabsBezelBorder = 0, leftTabsBezelBorder, bottomTabsBezelBorder, rightTabsBezelBorder, noTabsBezelBorder, noTabsLineBorder, noTabsNoBorder
}

public enum NSTabState: Int, Sendable { case selectedTab = 0, backgroundTab, pressedTab }

public protocol NSTabViewDelegate: AnyObject {
    @MainActor func tabView(_ tabView: NSTabView, shouldSelect tabViewItem: NSTabViewItem?) -> Bool
    @MainActor func tabView(_ tabView: NSTabView, willSelect tabViewItem: NSTabViewItem?)
    @MainActor func tabView(_ tabView: NSTabView, didSelect tabViewItem: NSTabViewItem?)
    @MainActor func tabViewDidChangeNumberOfTabViewItems(_ tabView: NSTabView)
}

@MainActor extension NSTabViewDelegate {
    public func tabView(_ tabView: NSTabView, shouldSelect tabViewItem: NSTabViewItem?) -> Bool { true }
    public func tabView(_ tabView: NSTabView, willSelect tabViewItem: NSTabViewItem?) {}
    public func tabView(_ tabView: NSTabView, didSelect tabViewItem: NSTabViewItem?) {}
    public func tabViewDidChangeNumberOfTabViewItems(_ tabView: NSTabView) {}
}

#if OTO_OBJC
@objc(NSTabViewItem) @objcMembers
#endif
@MainActor
open class NSTabViewItem: NSObject {
    open var identifier: Any?
    open var label: String { didSet { tabView?.needsDisplay = true } }
    open var view: NSView?
    open var initialFirstResponder: NSView?
    open internal(set) weak var tabView: NSTabView?
    open var tabState: NSTabState { tabView?.selectedTabViewItem === self ? .selectedTab : .backgroundTab }

    public init(identifier: Any? = nil) {
        self.identifier = identifier
        label = ""
        super.init()
    }
}

#if OTO_OBJC
@objc(NSTabView) @objcMembers
#endif
@MainActor
open class NSTabView: NSView {
    public static let tabHeight: CGFloat = 23
    private static let tabPadding: CGFloat = 12
    private static let band: CGFloat = 8

    open weak var delegate: (any NSTabViewDelegate)?
    open var tabViewType = NSTabViewType.topTabsBezelBorder { didSet { layoutContent(); needsDisplay = true } }
    open var font = NSFont.systemFont(ofSize: NSFont.systemFontSize) { didSet { needsDisplay = true } }
    open var drawsBackground = true
    open private(set) var tabViewItems: [NSTabViewItem] = []
    open private(set) var selectedTabViewItem: NSTabViewItem?

    public override init(frame frameRect: NSRect) { super.init(frame: frameRect) }

    open override var isFlipped: Bool { true }

    private var hasTabs: Bool {
        switch tabViewType { case .noTabsBezelBorder, .noTabsLineBorder, .noTabsNoBorder: false; default: true }
    }
    private var hasBorder: Bool { tabViewType != .noTabsNoBorder }

    // MARK: Items

    open var numberOfTabViewItems: Int { tabViewItems.count }
    open func tabViewItem(at index: Int) -> NSTabViewItem { tabViewItems[index] }
    open func indexOfTabViewItem(_ item: NSTabViewItem) -> Int { tabViewItems.firstIndex(of: item) ?? NSNotFound }
    open func indexOfTabViewItem(withIdentifier id: Any) -> Int {
        tabViewItems.firstIndex { String(describing: $0.identifier as Any) == String(describing: id) } ?? NSNotFound
    }

    open func addTabViewItem(_ item: NSTabViewItem) { insertTabViewItem(item, at: tabViewItems.count) }

    open func insertTabViewItem(_ item: NSTabViewItem, at index: Int) {
        item.tabView = self
        tabViewItems.insert(item, at: min(max(0, index), tabViewItems.count))
        delegate?.tabViewDidChangeNumberOfTabViewItems(self)
        if selectedTabViewItem == nil { selectTabViewItem(item) } else { needsDisplay = true }
    }

    open func removeTabViewItem(_ item: NSTabViewItem) {
        guard let i = tabViewItems.firstIndex(of: item) else { return }
        tabViewItems.remove(at: i)
        item.tabView = nil
        item.view?.removeFromSuperview()
        if selectedTabViewItem === item {
            selectedTabViewItem = nil
            if !tabViewItems.isEmpty { selectTabViewItem(tabViewItems[min(i, tabViewItems.count - 1)]) }
        }
        delegate?.tabViewDidChangeNumberOfTabViewItems(self)
        needsDisplay = true
    }

    // MARK: Selecting

    open func selectTabViewItem(_ item: NSTabViewItem?) {
        guard item !== selectedTabViewItem else { return }
        if let d = delegate, !d.tabView(self, shouldSelect: item) { return }
        delegate?.tabView(self, willSelect: item)
        selectedTabViewItem?.view?.removeFromSuperview()
        selectedTabViewItem = item
        if let v = item?.view {
            addSubview(v)
            v.frame = contentRect
            if let r = item?.initialFirstResponder { _ = window?.makeFirstResponder(r) }
        }
        needsDisplay = true
        delegate?.tabView(self, didSelect: item)
    }

    open func selectTabViewItem(at index: Int) { if tabViewItems.indices.contains(index) { selectTabViewItem(tabViewItems[index]) } }
    open func selectTabViewItem(withIdentifier id: Any) {
        let i = indexOfTabViewItem(withIdentifier: id)
        if i != NSNotFound { selectTabViewItem(at: i) }
    }
    open func selectFirstTabViewItem(_ sender: Any?) { selectTabViewItem(at: 0) }
    open func selectLastTabViewItem(_ sender: Any?) { selectTabViewItem(at: tabViewItems.count - 1) }
    open func selectNextTabViewItem(_ sender: Any?) {
        guard let s = selectedTabViewItem, let i = tabViewItems.firstIndex(of: s) else { return }
        selectTabViewItem(at: (i + 1) % tabViewItems.count)
    }
    open func selectPreviousTabViewItem(_ sender: Any?) {
        guard let s = selectedTabViewItem, let i = tabViewItems.firstIndex(of: s) else { return }
        selectTabViewItem(at: (i + tabViewItems.count - 1) % tabViewItems.count)
    }

    // MARK: Geometry

    /// Where the selected item's view goes: inside the pane's rims and below its band.
    open var contentRect: NSRect {
        guard hasBorder else { return hasTabs ? NSRect(x: 0, y: Self.tabHeight, width: bounds.width, height: max(0, bounds.height - Self.tabHeight)) : bounds }
        let top = (hasTabs ? Self.tabHeight : 0) + Self.band
        return NSRect(x: 5, y: top, width: max(0, bounds.width - 11), height: max(0, bounds.height - top - 5))
    }

    open var minimumSize: NSSize {
        let tabs = tabsWidth
        return NSSize(width: max(tabs + 22, 40), height: Self.tabHeight + Self.band + 10)
    }

    private func tabWidth(_ item: NSTabViewItem) -> CGFloat {
        TextLine(item.label, font: font).width.rounded(.up) + 2 * Self.tabPadding
    }
    private var tabsWidth: CGFloat { tabViewItems.reduce(0) { $0 + tabWidth($1) } }

    /// The tabs' rectangles, centred above the pane.
    func tabRects() -> [(NSTabViewItem, NSRect)] {
        guard hasTabs else { return [] }
        var x = ((bounds.width - tabsWidth) / 2).rounded()
        return tabViewItems.map { item in
            let w = tabWidth(item)
            defer { x += w }
            return (item, NSRect(x: x, y: 0, width: w, height: Self.tabHeight))
        }
    }

    open func tabViewItem(at point: NSPoint) -> NSTabViewItem? {
        tabRects().first { $0.1.contains(point) }?.0
    }

    func layoutContent() { selectedTabViewItem?.view?.frame = contentRect }

    open override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        layoutContent()
    }

    // MARK: Drawing and mouse

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        if hasBorder {
            let top = hasTabs ? Self.tabHeight : 0
            drawPart("tabpane", in: NSRect(x: 0, y: top, width: bounds.width, height: bounds.height - top), flipped: true, context: c)
        }
        let key = window?.isKeyWindow ?? true
        for (item, r) in tabRects() where item !== selectedTabViewItem {
            drawPart("tab", state: PartState(key ? [] : [.inactive], label: item.label), in: r, flipped: true, context: c)
        }
        if let s = selectedTabViewItem, let r = tabRects().first(where: { $0.0 === s })?.1 {
            drawPart("tab", state: PartState(key ? .selected : [.selected, .inactive], label: s.label), in: r, flipped: true, context: c)
            drawPart("tab.merge", state: PartState(parameters: ["pane": Double(Self.tabHeight)]),
                     in: NSRect(x: r.minX, y: r.minY, width: r.width, height: Self.tabHeight + 2), flipped: true, context: c)
        }
    }

    open override func mouseDown(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        if let item = tabViewItem(at: p) { selectTabViewItem(item) } else { super.mouseDown(with: event) }
    }
}
