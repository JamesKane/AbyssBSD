// SPDX-License-Identifier: BSD-2-Clause
//
// NSBrowser (PHASE5 T2): Jaguar's column view. Each column is a list of 18-px
// rows, 190 px wide, with a 15-px scroller channel at its right (`browser.*`
// and `scrolltrack.disabled`, verified: filemanager-5, filemanager-7, openfile).
// A selected row is blue (`#bfd8fa`) in the column that has the keys and grey
// in the columns before it; an item with contents has an arrow at its right.
//
// The data comes from the item-based delegate (10.6's): the children of an
// item, whether one is a leaf, and what to show for it. Not built: the
// matrix-based delegate, multiple selection, column titles, a horizontal
// scroller (the columns scroll as a whole, by whole columns) and drag of
// the column-resize grip (it is drawn, and does nothing).

@_spi(Otorongo) internal import Appearance

public protocol NSBrowserDelegate: AnyObject {
    /// The number of children of `item` (nil: the root).
    @MainActor func browser(_ browser: NSBrowser, numberOfChildrenOfItem item: Any?) -> Int
    @MainActor func browser(_ browser: NSBrowser, child index: Int, ofItem item: Any?) -> Any
    @MainActor func browser(_ browser: NSBrowser, isLeafItem item: Any?) -> Bool
    @MainActor func browser(_ browser: NSBrowser, objectValueForItem item: Any?) -> Any?
    /// A picture to show before the name (an extension; Jaguar's Finder shows icons).
    @MainActor func browser(_ browser: NSBrowser, imageForItem item: Any?) -> NSImage?
    /// What a chosen leaf shows in a column of its own, to the right of the
    /// others (Jaguar's preview: a picture and the file's facts); nil for none.
    @MainActor func browser(_ browser: NSBrowser, previewViewForItem item: Any?) -> NSView?
    /// Whether an item may be chosen: a disabled one is shown grey and can't be (an extension,
    /// for the Open panel's files of other types).
    @MainActor func browser(_ browser: NSBrowser, isEnabledItem item: Any?) -> Bool
}

@MainActor extension NSBrowserDelegate {
    public func browser(_ browser: NSBrowser, imageForItem item: Any?) -> NSImage? { nil }
    public func browser(_ browser: NSBrowser, previewViewForItem item: Any?) -> NSView? { nil }
    public func browser(_ browser: NSBrowser, isEnabledItem item: Any?) -> Bool { true }
}

/// A column's scroll view: its scroller stops 16 px short of the foot, which
/// has Jaguar's column-resize grip (filemanager-7; the grip is drawn, and does
/// nothing).
@MainActor
final class _BrowserColumnScroll: NSScrollView {
    static let foot: CGFloat = 15
    override var isFlipped: Bool { true }

    override func tile() {
        super.tile()
        if let v = verticalScroller { v.frame.size.height = max(0, v.frame.height - Self.foot) }
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        guard (superview as? NSBrowser)?.showsColumnChannels ?? true else { return }
        let channel = NSRect(x: bounds.width - NSBrowser.channel, y: 0, width: NSBrowser.channel, height: bounds.height)
        drawPart("scrolltrack.disabled", state: PartState(.disabled), in: channel, flipped: true, context: c)
        drawPart("browser.grip", in: channel, flipped: true, context: c)
    }
}

/// One column's rows.
@MainActor
final class _BrowserColumnView: NSView {
    unowned let browser: NSBrowser
    let index: Int
    init(browser: NSBrowser, index: Int, frame: NSRect) {
        self.browser = browser; self.index = index
        super.init(frame: frame)
    }
    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(NSColor.white.cgColor)
        c.fill(bounds)
        let col = browser.columns[index]
        let focused = index == browser.selectedColumn && (browser.window?.firstResponder === browser)
        let h = browser.rowHeight
        let first = max(0, Int(dirtyRect.minY / h)), last = min(col.items.count - 1, Int(dirtyRect.maxY / h))
        guard first <= last else { return }
        let font = NSFont.systemFont(ofSize: NSFont.systemFontSize)
        for row in first...last {
            let r = NSRect(x: 0, y: CGFloat(row) * h, width: bounds.width, height: h)
            let item = col.items[row]
            let selected = col.selected == row
            if selected {
                var s: DrawState = []
                if focused || (index == browser.selectedColumn) { s.insert(.focused) }
                drawPart("browser.selection", state: PartState(s), in: r, flipped: true, context: c)
            }
            var x: CGFloat = 5
            if let img = browser.delegate?.browser(browser, imageForItem: item) {
                img.draw(in: NSRect(x: 3, y: r.minY + 1, width: 16, height: 16), from: .zero, operation: .sourceOver, fraction: 1)
                x = 23
            }
            let text = browser.title(of: item)
            let maxW = bounds.width - x - 14
            let shown = Self.fit(text, to: maxW, font: font)
            let enabled = browser.delegate?.browser(browser, isEnabledItem: item) ?? true
            let ink = enabled ? NSColor.black : NSColor.disabledControlTextColor
            TextLine(shown, font: font).draw(at: CGPoint(x: x, y: r.minY + 13), flipped: true, color: ink.cgColor, in: c)
            if !browser.isLeaf(item) {
                var s: DrawState = []
                if selected { s.insert(.selected); if index == browser.selectedColumn { s.insert(.focused) } }
                drawPart("browser.arrow", state: PartState(s), in: NSRect(x: bounds.width - 11, y: r.minY + 6, width: 7, height: 7), flipped: true, context: c)
            }
        }
    }

    /// `text` cut with an ellipsis at the end until it fits.
    static func fit(_ text: String, to width: CGFloat, font: NSFont) -> String {
        if TextLine(text, font: font).width <= width { return text }
        var t = Array(text)
        while !t.isEmpty, TextLine(String(t) + "…", font: font).width > width { t.removeLast() }
        return String(t) + "…"
    }

    override func mouseDown(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        let row = Int(p.y / browser.rowHeight)
        _ = window?.makeFirstResponder(browser)
        guard row >= 0, row < browser.columns[index].items.count else { return }
        guard browser.delegate?.browser(browser, isEnabledItem: browser.columns[index].items[row]) ?? true else { return }
        browser.selectRow(row, inColumn: index)
        browser.sendAction(browser.action, to: browser.target)
        if event.clickCount == 2, let d = browser.doubleAction { browser.sendAction(d, to: browser.target) }
    }
}

#if OTO_OBJC
@objc(NSBrowser) @objcMembers
#endif
@Responder
@MainActor
open class NSBrowser: NSControl {
    /// A row's height: 18 in the Finder's columns (filemanager-7), 19 in the Open panel's (openfile).
    open var rowHeight: CGFloat = 18 { didSet { layoutColumns(); for c in columns { c.list.needsDisplay = true } } }
    /// Whether a list frame (`listview.frame`, 1 px) goes round the columns (the Open panel's).
    open var hasFrame = false { didSet { layoutColumns() } }
    var inset: CGFloat { hasFrame ? 1 : 0 }
    /// The list's width, and the scroller channel at its right.
    open var columnWidth: CGFloat = 190 { didSet { layoutColumns() } }
    static let channel: CGFloat = 15

    struct Column {
        var parent: Any?
        var items: [Any]
        var selected: Int?
        var scroll: _BrowserColumnScroll
        var list: _BrowserColumnView
    }
    var columns: [Column] = []
    open weak var delegate: (any NSBrowserDelegate)?
    open var doubleAction: Selector?
    /// Whether each column has a disabled scroller channel with the resize grip (the Finder's
    /// columns, filemanager-7) or a blank one (the Open panel's, openfile).
    open var showsColumnChannels = true
    open var pathSeparator = "/"
    open private(set) var firstVisibleColumn = 0
    /// The preview of a chosen leaf, in the column after the last.
    private var preview: NSView?

    /// Over the columns' foot: it moves them a column at a time.
    private let hScroller = NSScroller(frame: .zero)
    /// What the columns' lists have of the height: the scroller takes the foot.
    var listHeight: CGFloat { max(0, bounds.height - Self.channel - 2 * inset) }

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        hScroller.target = self
        hScroller.action = Selector("scrollColumns:")
        addSubview(hScroller)
        layoutColumns()
    }

    open override var isFlipped: Bool { true }
    open override var acceptsFirstResponder: Bool { true }

    @IBAction func scrollColumns(_ sender: Any?) {
        let total = columns.count + (preview == nil ? 0 : 1)
        let room = total - numberOfVisibleColumns
        guard room > 0 else { return }
        firstVisibleColumn = Int((hScroller.doubleValue * Double(room)).rounded())
        layoutColumns()
    }

    var pitch: CGFloat { columnWidth + Self.channel }

    // MARK: Items

    func title(of item: Any?) -> String {
        guard let v = delegate?.browser(self, objectValueForItem: item) else { return "" }
        return (v as? String) ?? String(describing: v)
    }

    func isLeaf(_ item: Any?) -> Bool { delegate?.browser(self, isLeafItem: item) ?? true }

    private func children(of item: Any?) -> [Any] {
        guard let d = delegate else { return [] }
        return (0..<d.browser(self, numberOfChildrenOfItem: item)).map { d.browser(self, child: $0, ofItem: item) }
    }

    // MARK: Loading

    /// Discard everything and show the root's children.
    open func loadColumnZero() {
        for c in columns { c.scroll.removeFromSuperview() }
        setPreview(nil)
        columns = []
        firstVisibleColumn = 0
        appendColumn(parent: nil)
        layoutColumns()
        needsDisplay = true
    }

    open func reloadColumn(_ column: Int) {
        guard columns.indices.contains(column) else { return }
        let parent = columns[column].parent
        let kept = columns[column].selected.flatMap { columns[column].items.indices.contains($0) ? columns[column].items[$0] : nil }
        columns[column].items = children(of: parent)
        // Keep the selection on the same item when it is still there.
        if let k = kept, let i = columns[column].items.firstIndex(where: { "\($0)" == "\(k)" }) { columns[column].selected = i }
        else { columns[column].selected = nil; trim(after: column) }
        resize(column)
        columns[column].list.needsDisplay = true
    }

    private func appendColumn(parent: Any?) {
        let i = columns.count
        let items = children(of: parent)
        let scroll = _BrowserColumnScroll(frame: NSRect(x: 0, y: 0, width: pitch, height: listHeight))
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = !showsColumnChannels
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        scroll.verticalLineScroll = rowHeight
        let list = _BrowserColumnView(browser: self, index: i, frame: NSRect(x: 0, y: 0, width: columnWidth, height: max(CGFloat(items.count) * rowHeight, listHeight)))
        scroll.documentView = list
        addSubview(scroll)
        columns.append(Column(parent: parent, items: items, selected: nil, scroll: scroll, list: list))
        resize(i)
    }

    private func resize(_ i: Int) {
        let h = max(CGFloat(columns[i].items.count) * rowHeight, listHeight)
        columns[i].list.setFrameSize(NSSize(width: columnWidth, height: h))
    }

    private func trim(after column: Int) {
        while columns.count > column + 1 { columns.removeLast().scroll.removeFromSuperview() }
    }

    private func setPreview(_ view: NSView?) {
        preview?.removeFromSuperview()
        preview = view
        if let view { addSubview(view) }
    }

    func layoutColumns() {
        if let preview {
            let x = inset + CGFloat(columns.count - firstVisibleColumn) * pitch
            preview.frame = NSRect(x: x, y: inset, width: max(0, bounds.width - inset - x - Self.channel), height: listHeight)
            preview.isHidden = preview.frame.width <= 0
        }
        for (i, c) in columns.enumerated() {
            let x = inset + CGFloat(i - firstVisibleColumn) * pitch
            c.scroll.frame = NSRect(x: x, y: inset, width: pitch, height: listHeight)
            c.scroll.isHidden = x + pitch <= inset || x >= bounds.width - inset
        }
        hScroller.frame = NSRect(x: inset, y: listHeight + inset, width: bounds.width - 2 * inset, height: Self.channel)
        let total = columns.count + (preview == nil ? 0 : 1)
        let visible = numberOfVisibleColumns
        hScroller.knobProportion = total > 0 ? min(1, CGFloat(visible) / CGFloat(total)) : 1
        hScroller.doubleValue = total > visible ? Double(firstVisibleColumn) / Double(total - visible) : 0
        needsDisplay = true
    }

    open override func setFrameSize(_ newSize: NSSize) {
        // The lists keep their place when the browser is resized.
        let kept = columns.indices.map { scrollOffset(ofColumn: $0) }
        super.setFrameSize(newSize)
        for i in columns.indices { resize(i) }
        layoutColumns()
        for (i, y) in kept.enumerated() where y > 0 { scrollColumn(i, toOffset: y) }
        scrollColumnToVisible(lastColumn)
    }

    // MARK: Asking

    open var lastColumn: Int { columns.count - 1 }
    /// Whether a leaf's preview shows after the last column.
    open var hasPreview: Bool { preview != nil }
    /// Columns that fit whole. Where the channels are blank the last column's isn't needed.
    open var numberOfVisibleColumns: Int {
        max(1, Int(((bounds.width - 2 * inset + (showsColumnChannels ? 0 : Self.channel)) / pitch).rounded(.down)))
    }
    open var lastVisibleColumn: Int { min(lastColumn, firstVisibleColumn + numberOfVisibleColumns - 1) }
    /// The last column with a selected row, or -1.
    open var selectedColumn: Int { columns.lastIndex { $0.selected != nil } ?? -1 }

    open func selectedRow(inColumn column: Int) -> Int { columns.indices.contains(column) ? (columns[column].selected ?? -1) : -1 }
    open func numberOfRows(inColumn column: Int) -> Int { columns.indices.contains(column) ? columns[column].items.count : 0 }

    open func item(atRow row: Int, inColumn column: Int) -> Any? {
        guard columns.indices.contains(column), columns[column].items.indices.contains(row) else { return nil }
        return columns[column].items[row]
    }

    /// The item selected in the last column that has one.
    open var selectedItem: Any? {
        let c = selectedColumn
        return c < 0 ? nil : item(atRow: columns[c].selected ?? -1, inColumn: c)
    }

    /// The titles of the selected items along the way, joined by the separator, starting with it.
    open func path() -> String {
        var parts: [String] = []
        for c in columns { if let s = c.selected { parts.append(title(of: c.items[s])) } else { break } }
        return pathSeparator + parts.joined(separator: pathSeparator)
    }

    open func path(toColumn column: Int) -> String {
        var parts: [String] = []
        for c in columns.prefix(max(0, column)) { if let s = c.selected { parts.append(title(of: c.items[s])) } else { break } }
        return pathSeparator + parts.joined(separator: pathSeparator)
    }

    // MARK: Selecting

    /// Select `row`; an item with contents opens the next column, any later columns go.
    open func selectRow(_ row: Int, inColumn column: Int) {
        guard columns.indices.contains(column), row >= 0, columns[column].items.indices.contains(row) else { return }
        trim(after: column)
        setPreview(nil)
        columns[column].selected = row
        let item = columns[column].items[row]
        setPreview(nil)
        if !isLeaf(item) { appendColumn(parent: item) } else { setPreview(delegate?.browser(self, previewViewForItem: item)) }
        layoutColumns()
        scrollColumnToVisible(lastColumn + (preview == nil ? 0 : 1))
        scrollRowToVisible(row, inColumn: column)
        for c in columns { c.list.needsDisplay = true }
        needsDisplay = true
    }

    /// Follow `path` (titles from the root); false, with the part that matched selected, when one is missing.
    @discardableResult
    open func setPath(_ path: String) -> Bool {
        loadColumnZero()
        let parts = path.split(separator: Character(pathSeparator)).map(String.init)
        for (i, name) in parts.enumerated() {
            guard let row = columns[i].items.firstIndex(where: { title(of: $0) == name }) else { return false }
            selectRow(row, inColumn: i)
        }
        return true
    }

    open func scrollColumnToVisible(_ column: Int) {
        guard column >= 0 else { return }
        let n = numberOfVisibleColumns
        if column < firstVisibleColumn { firstVisibleColumn = column }
        else if column > firstVisibleColumn + n - 1 { firstVisibleColumn = column - n + 1 }
        layoutColumns()
    }

    /// Scroll `column`'s list so that `offset` points of it are above the top.
    open func scrollColumn(_ column: Int, toOffset offset: CGFloat) {
        guard columns.indices.contains(column) else { return }
        let scroll = columns[column].scroll
        scroll.contentView.scroll(to: NSPoint(x: 0, y: max(0, offset)))
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    /// How far down each column's list is scrolled, by column.
    open func scrollOffset(ofColumn column: Int) -> CGFloat {
        columns.indices.contains(column) ? columns[column].scroll.contentView.bounds.origin.y : 0
    }

    open func scrollRowToVisible(_ row: Int, inColumn column: Int) {
        guard columns.indices.contains(column) else { return }
        columns[column].list.scrollToVisible(NSRect(x: 0, y: CGFloat(row) * rowHeight, width: columnWidth, height: rowHeight))
    }

    // MARK: Keys

    open override func becomeFirstResponder() -> Bool { for c in columns { c.list.needsDisplay = true }; return true }
    open override func resignFirstResponder() -> Bool { for c in columns { c.list.needsDisplay = true }; return true }

    open override func keyDown(with event: NSEvent) {
        let c = max(0, selectedColumn)
        guard !columns.isEmpty else { super.keyDown(with: event); return }
        switch event.charactersIgnoringModifiers ?? "" {
        case "\u{f700}": step(-1, inColumn: c)
        case "\u{f701}": step(1, inColumn: c)
        case "\u{f703}":
            // Into the next column, at its first row.
            if c + 1 < columns.count, !columns[c + 1].items.isEmpty { selectRow(0, inColumn: c + 1); sendAction(action, to: target) }
        case "\u{f702}":
            if c > 0 { trim(after: c - 1); columns[c - 1].selected.map { selectRow($0, inColumn: c - 1) }; sendAction(action, to: target) }
        case "\r", "\u{3}":
            if let d = doubleAction { sendAction(d, to: target) }
        default: super.keyDown(with: event)
        }
    }

    private func step(_ delta: Int, inColumn c: Int) {
        let n = columns[c].items.count
        guard n > 0 else { return }
        let to = min(max(0, (columns[c].selected ?? (delta > 0 ? -1 : n)) + delta), n - 1)
        selectRow(to, inColumn: c)
        sendAction(action, to: target)
    }

    // MARK: Drawing

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(NSColor.white.cgColor)
        c.fill(bounds)
        // A preview has a channel of its own at its right, with the grip.
        if hasFrame { drawPart("listview.frame", in: bounds, flipped: true, context: c) }
        if showsColumnChannels, let preview, !preview.isHidden {
            let channel = NSRect(x: preview.frame.maxX, y: inset, width: Self.channel, height: listHeight)
            drawPart("scrolltrack.disabled", state: PartState(.disabled), in: channel, flipped: true, context: c)
            drawPart("browser.grip", in: channel, flipped: true, context: c)
        }
    }
}
