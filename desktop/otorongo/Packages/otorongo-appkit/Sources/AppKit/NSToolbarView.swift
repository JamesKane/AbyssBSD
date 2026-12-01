// SPDX-License-Identifier: BSD-2-Clause
//
// How a window draws its toolbar (PHASE4 S5.4): Jaguar's, measured from
// `menu-1` (System Preferences) and `mail-1` (Mail), which agree on the band
// and its rows.
//
// - 56 points under the title bar: the band pinstripe and its foot line
//   (`prefs.toolbar`).
// - Icons are 32 points, from the 7th row; labels 11 points, on one
//   baseline, 50 rows down. A disabled item has a faded icon and a grey
//   label (`mail-1`). A view stands where an icon would, centred on it.
// - The first item is 6 points in. An item is its label's or its icon's
//   width, whichever is more, and 12; items touch. The divider's is 16, its
//   dots (`prefs.toolbar.divider`) in the middle. This puts `menu-1`'s items
//   where they are, to a point or so. It is fitted to `menu-1` alone: Mail's
//   items stand 8 to 20 points right of where it puts them
//   (refcheck/toolbar-appkit.md).
//
// **Unverified:** the space item's width (an empty item's), the heights with
// icons or labels alone, the faded icon's opacity (half), how a pressed item
// looks (darkened), and everything about a toolbar too narrow for its items.
// **Not drawn:** a selected item's highlight.

@_spi(Otorongo) internal import Appearance
@_spi(Otorongo) internal import OtoText

enum ToolbarMetrics {
    static let inset: CGFloat = 6
    static let padding: CGFloat = 12
    static let separatorWidth: CGFloat = 16
    static let icon: CGFloat = 32
    /// Above the icons.
    static let top: CGFloat = 6
    static let labelSize: CGFloat = 11
    /// With icons and labels: rows below the icons to the labels' baseline,
    /// and below the baseline.
    static let baselineAfterIcons: CGFloat = 12
    static let belowBaseline: CGFloat = 6
}

/// The band under the title bar, and its items.
@MainActor
final class _ToolbarView: NSView {
    let toolbar: NSToolbar
    private var itemViews: [_ToolbarItemView] = []
    private(set) var _visibleItems: [NSToolbarItem] = []

    init(_ toolbar: NSToolbar, width: CGFloat) {
        self.toolbar = toolbar
        super.init(frame: NSRect(x: 0, y: 0, width: width, height: 0))
    }

    required init?(coder: NSCoder) { nil }

    private var showsIcons: Bool { toolbar.displayMode != .labelOnly }
    private var showsLabels: Bool { toolbar.displayMode != .iconOnly }

    /// The icons' row grows for a taller view.
    private var iconRow: CGFloat {
        max(ToolbarMetrics.icon, toolbar.items.compactMap { $0.view?.frame.height }.max() ?? 0)
    }

    var _height: CGFloat {
        if !showsIcons { return 25 }
        let icons = ToolbarMetrics.top + iconRow
        return showsLabels ? icons + ToolbarMetrics.baselineAfterIcons + ToolbarMetrics.belowBaseline
            : icons + ToolbarMetrics.top
    }

    static func labelWidth(_ label: String) -> CGFloat {
        label.isEmpty ? 0 : TextLine(label, font: NSFont.systemFont(ofSize: ToolbarMetrics.labelSize)).width.rounded(.up)
    }

    private func width(of item: NSToolbarItem) -> CGFloat {
        if let given = item._width { return given }
        switch item.itemIdentifier {
        case .separator: return ToolbarMetrics.separatorWidth
        case .flexibleSpace: return 0
        default:
            let label = showsLabels ? Self.labelWidth(item.label) : 0
            var content = showsIcons ? ToolbarMetrics.icon : 0
            if showsIcons, let view = item.view { content = max(view.frame.width, item.minSize.width) }
            return max(label, content) + ToolbarMetrics.padding
        }
    }

    /// Place the items from the left; flexible spaces share what is over.
    /// What doesn't fit is left out, with all after it.
    func _layout() {
        // A view taken out may resign, and what validates then may change an
        // item: lay out again after, not within.
        guard !laying else { layAgain = true; return }
        laying = true
        var passes = 0
        repeat {
            layAgain = false
            lay()
            passes += 1
        } while layAgain && passes < 4
        laying = false
    }

    private var laying = false, layAgain = false

    private func lay() {
        let items = toolbar.items
        let inset = toolbar._leadingInset ?? ToolbarMetrics.inset
        let room = bounds.width - inset - ToolbarMetrics.inset
        var widths: [CGFloat] = []
        var used: CGFloat = 0
        for item in items {
            let w = width(of: item)
            if used + w > room { break }
            widths.append(w)
            used += w
        }
        _visibleItems = Array(items.prefix(widths.count))
        let flexible = _visibleItems.filter { $0.itemIdentifier == .flexibleSpace }.count
        let share = flexible > 0 && widths.count == items.count ? max(0, room - used) / CGFloat(flexible) : 0

        // A view stays where it is while its item's does: moving it out and
        // in would take the keyboard from it.
        let old = itemViews
        itemViews = []
        var x = inset
        for (item, w) in zip(_visibleItems, widths) {
            let width = item.itemIdentifier == .flexibleSpace ? share.rounded(.down) : w
            let view = old.first { $0.item === item } ?? _ToolbarItemView(item)
            view.frame = NSRect(x: x, y: 0, width: width, height: bounds.height)
            if view.superview !== self { addSubview(view) }
            view._place(icons: showsIcons, labels: showsLabels, iconRow: iconRow)
            itemViews.append(view)
            x += width
        }
        for view in old where !itemViews.contains(where: { $0 === view }) {
            view._release()
            view.removeFromSuperview()
        }
        needsDisplay = true
    }

    override func setFrameSize(_ newSize: NSSize) {
        let changed = newSize != frame.size
        super.setFrameSize(newSize)
        if changed { _layout() }
    }

    func _refresh() {
        needsDisplay = true
        for view in itemViews { view.needsDisplay = true }
    }

    /// The toolbar is leaving its window: the items' views go back.
    func _clear() {
        for view in itemViews {
            view._release()
            view.removeFromSuperview()
        }
        itemViews = []
        _visibleItems = []
    }

    /// The view of `item`, if it is visible.
    func _view(for item: NSToolbarItem) -> _ToolbarItemView? { itemViews.first { $0.item === item } }

    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        drawPart("prefs.toolbar", in: bounds, flipped: false, context: c)
    }
}

/// One item: its icon or view, and its label.
@MainActor
final class _ToolbarItemView: NSView {
    let item: NSToolbarItem
    private var showsIcons = true, showsLabels = true
    private var iconRow = ToolbarMetrics.icon
    /// The item's view, while it is in here.
    private weak var held: NSView?
    private var pressed = false { didSet { if pressed != oldValue { needsDisplay = true } } }

    init(_ item: NSToolbarItem) {
        self.item = item
        super.init(frame: .zero)
    }

    required init?(coder: NSCoder) { nil }

    func _place(icons: Bool, labels: Bool, iconRow: CGFloat) {
        showsIcons = icons
        showsLabels = labels
        self.iconRow = iconRow
        let wanted = icons ? item.view : nil
        if held !== wanted { _release() }
        if let view = wanted {
            let size = view.frame.size
            // Centred where an icon is.
            view.setFrameOrigin(NSPoint(x: ((bounds.width - size.width) / 2).rounded(),
                                        y: (bounds.height - ToolbarMetrics.top - iconRow / 2 - size.height / 2)
                                            .rounded()))
            if view.superview !== self { addSubview(view) }
            held = view
        }
        needsDisplay = true
    }

    /// Give the item's view back, unless something else has it now.
    func _release() {
        if let view = held, view.superview === self { view.removeFromSuperview() }
        held = nil
    }

    private var isPressable: Bool { !item._isSpacer && item.view == nil && item.isEnabled }

    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        if item.itemIdentifier == .separator {
            // The part's dots run from 3 to 52 rows down a 55-row band.
            drawPart("prefs.toolbar.divider",
                     state: PartState(label: "", parameters: ["x": Double((bounds.width / 2).rounded(.down))]),
                     in: bounds, flipped: false, context: c)
            return
        }
        guard !item._isSpacer else { return }
        // A view item's label greys only where the app says so itself:
        // validation may find no target for what its view does.
        let enabled = (item.view != nil && item.autovalidates) || item.isEnabled
        if showsIcons, item.view == nil, let image = item.image {
            let side = ToolbarMetrics.icon
            image.draw(in: NSRect(x: ((bounds.width - side) / 2).rounded(.down),
                                  y: bounds.height - ToolbarMetrics.top - side, width: side, height: side),
                       from: .zero, operation: .sourceOver, fraction: !enabled ? 0.5 : pressed ? 0.6 : 1)
        }
        guard showsLabels, !item.label.isEmpty else { return }
        let line = TextLine(item.label, font: NSFont.systemFont(ofSize: ToolbarMetrics.labelSize))
        let color = !enabled ? NSColor.disabledControlTextColor
            : pressed ? NSColor(calibratedWhite: 0.35, alpha: 1) : NSColor.controlTextColor
        line.draw(at: CGPoint(x: ((bounds.width - line.width) / 2).rounded(), y: ToolbarMetrics.belowBaseline),
                  flipped: false, color: color.cgColor, in: c)
    }

    // MARK: Pressing

    private func inside(_ event: NSEvent) -> Bool {
        isMousePoint(convert(event.locationInWindow, from: nil), in: bounds)
    }

    override func mouseDown(with event: NSEvent) {
        // What changed with no event may have the item wrong either way.
        item.toolbar?.window?.update()
        pressed = isPressable
    }

    override func mouseDragged(with event: NSEvent) { pressed = isPressable && inside(event) }

    override func mouseUp(with event: NSEvent) {
        // Validated again since the press began: it may be refused now.
        let sends = pressed && isPressable && inside(event)
        pressed = false
        guard sends, let toolbar = item.toolbar else { return }
        if toolbar._isSelectable(item.itemIdentifier) { toolbar.selectedItemIdentifier = item.itemIdentifier }
        if let action = item.action { _ = NSApplication.shared.sendAction(action, to: item.target, from: item) }
    }
}
