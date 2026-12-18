// SPDX-License-Identifier: BSD-2-Clause
//
// NSTableHeaderView (PHASE4 S5.3): the row of column titles over a table. In
// a scroll view it stands above the clip view and follows it sideways
// (NSScrollView). It draws `listheader` for each column, its divider, and
// in the sorted column the sort triangle (filemanager-3). A press shows
// nothing (no reference shows one), and columns can't be resized or moved by
// dragging yet.

@_spi(Otorongo) internal import Appearance

#if OTO_OBJC
@objc(NSTableHeaderView) @objcMembers
#endif
@Responder
@MainActor
open class NSTableHeaderView: NSView {
    /// Jaguar's header, its borders included (tasks-1).
    static let height: CGFloat = 17

    open weak var tableView: NSTableView?

    /// A sorted first column flush against the list's frame is drawn one pixel further left, its side column
    /// clipped, as Jaguar's International pane does (international-5, x116). Off for every other table.
    @_spi(Otorongo) public var _sortedColumnOverlapsFrame = false

    open override var isFlipped: Bool { true }

    /// The column at `point` (the header's coordinates), or -1.
    open func column(at point: NSPoint) -> Int {
        guard point.y >= bounds.minY, point.y < bounds.maxY else { return -1 }
        return tableView?._column(atX: point.x) ?? -1
    }

    open func headerRect(ofColumn column: Int) -> NSRect {
        guard let t = tableView, column >= 0, column < t.numberOfColumns else { return .zero }
        let r = t._columnSpan(column)
        guard r.width > 0 else { return .zero }
        return NSRect(x: r.x, y: bounds.minY, width: r.width, height: bounds.height)
    }

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        // The whole strip first: it goes on past the last column.
        drawPart("listheader", in: bounds, flipped: true, context: c)
        guard let t = tableView else { return }
        let sorted = t._sortedColumn
        for (i, column) in t.tableColumns.enumerated() {
            let r = headerRect(ofColumn: i)
            guard !r.isEmpty, needsToDraw(r) else { continue }
            let isSorted = column === sorted
            let cell = column.headerCell
            cell._isSorted = isSorted
            var textRect = r
            let ascending = isSorted ? t._sortAscending(column) : nil
            if ascending != nil { textRect.size.width = max(0, r.width - 13) }
            c.saveGState()
            c.clip(to: r)
            if textRect == r {
                cell.draw(withFrame: r, in: self)
            } else {
                // The triangle takes the right end from the title. A sorted first column sits flush
                // against the list's frame, which stands for its left side (international-5, x116):
                // the part is drawn one pixel further left, its side column clipped away.
                let flush = _sortedColumnOverlapsFrame && r.minX <= 0
                drawPart("listheader", state: PartState(.selected),
                         in: flush ? NSRect(x: r.minX - 1, y: r.minY, width: r.width + 1, height: r.height) : r,
                         flipped: true, context: c)
                cell.drawInterior(withFrame: textRect, in: self)
            }
            cell._isSorted = false
            if let ascending {
                drawPart("listheader.sortindicator", state: PartState(ascending ? [] : .on),
                         in: NSRect(x: r.maxX - 13, y: r.minY + 3, width: 9, height: 7), flipped: true, context: c)
            } else if !isSorted {
                // The sorted cell has sides of its own.
                drawPart("listheader.divider", in: NSRect(x: r.maxX - 1, y: r.minY + 1, width: 1, height: r.height - 2),
                         flipped: true, context: c)
            }
            c.restoreGState()
        }
    }

    // MARK: Events

    private var pressed: NSTableColumn?

    private func column(under event: NSEvent) -> NSTableColumn? {
        let i = column(at: convert(event.locationInWindow, from: nil))
        return i >= 0 ? tableView?.tableColumns[i] : nil
    }

    open override func mouseDown(with event: NSEvent) {
        pressed = column(under: event)
        if let pressed { tableView?._headerPressed(pressed) }
    }

    open override func mouseUp(with event: NSEvent) {
        defer { pressed = nil }
        guard let pressed, column(under: event) === pressed else { return }
        tableView?._headerClicked(pressed, clickCount: event.clickCount)
    }
}

/// The box above the vertical scroller, beside the header (tasks-1).
final class _NSTableCornerView: NSView {
    override var isFlipped: Bool { true }
    /// The stacked-lines pyramid of Process Listing's corner (`tasks-1`): a
    /// column chooser's button in the reference, here only drawn.
    var showsGlyph = false { didSet { needsDisplay = true } }

    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        drawPart("listheader.corner", in: bounds, flipped: true, context: c)
        guard showsGlyph else { return }
        c.setFillColor(NSColor.black.cgColor)
        // Rows 3, 5, 7, 9 and 11 of the header, 1, 3, 5, 7 and 9 wide, about the middle.
        let mid = ((bounds.width - 1) / 2).rounded(.down)
        for i in 0..<5 {
            let w = CGFloat(2 * i + 1)
            c.fill(CGRect(x: mid - CGFloat(i), y: 3 + CGFloat(2 * i), width: w, height: 1))
        }
    }
}

/// Where a scroll view keeps its table's header: it moves its bounds sideways
/// as the clip view does.
final class _NSTableHeaderStrip: NSView {
    override var isFlipped: Bool { true }

    /// A header that goes on over the scroller's column (a table with no
    /// corner view) is drawn there too.
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        drawPart("listheader", in: bounds, flipped: true, context: c)
    }
}
