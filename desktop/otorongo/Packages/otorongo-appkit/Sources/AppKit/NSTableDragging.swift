// SPDX-License-Identifier: BSD-2-Clause
//
// Dragging a table's and an outline's rows, and dropping on them (PHASE4
// S5.6), from Apple's public documentation: the current methods, with a
// pasteboard writer for each row.
//
// A press that moves more than a few points asks for the dragged rows'
// writers: the selected rows where the press was on one, else that row. With
// none, the drag selects, as before. A drop is proposed on a row from its
// middle half and between rows from its quarters.
//
// **Not there:** a drag image of the rows (the first row's cell picture, if
// it has one), scrolling or opening an outline's item while a drag rests,
// animating rows apart, `draggingDestinationFeedbackStyle`, and a drop into
// an outline at a level other than the row's below the pointer.
//
// **Unverified:** the proportions above, how a drop's place is shown (an
// outline round a row, a line between rows: no reference has one), and that
// rows may be dragged only within the application unless
// `setDraggingSourceOperationMask(_:forLocal:)` says otherwise.

@_spi(Otorongo) internal import Appearance

/// Where a drop on a table would go: on row `row` (-1: the whole table), or
/// above it (the count: after the last).
struct _TableDrop: Equatable {
    var row: Int
    var operation: NSTableView.DropOperation
}

/// A press on a table, being followed.
struct _TablePress {
    var row: Int, column: Int, clicks: Int
    var drags: Bool
    var at: NSPoint
    /// It selects, having moved with nothing to drag.
    var isSelecting = false
    /// Its selection is made at the release.
    var waits = false
}

extension NSTableView {
    public func setDraggingSourceOperationMask(_ mask: NSDragOperation, forLocal isLocal: Bool) {
        if isLocal { _sourceMaskHere = mask } else { _sourceMaskElsewhere = mask }
    }

    /// Say where the drop proposed should go instead.
    public func setDropRow(_ row: Int, dropOperation: NSTableView.DropOperation) {
        _retarget = _TableDrop(row: row, operation: dropOperation)
    }

    // MARK: The source

    /// Drag the rows pressed on; false if none of them may be.
    func _beginDragging(from row: Int, event: NSEvent) -> Bool {
        guard row < numberOfRows else { return false }
        let wanted = selectedRowIndexes.contains(row) ? selectedRowIndexes : IndexSet(integer: row)
        var rows = IndexSet()
        var items: [NSDraggingItem] = []
        for r in wanted where r < numberOfRows {
            guard let writer = _pasteboardWriter(row: r) else { continue }
            let item = NSDraggingItem(pasteboardWriter: writer)
            let picture = _dragPicture(row: r)
            item.setDraggingFrame(picture?.frame ?? rect(ofRow: r), contents: picture?.image)
            items.append(item)
            rows.insert(r)
        }
        guard !items.isEmpty else { return false }
        _draggedRows = rows
        beginDraggingSession(with: items, event: event, source: self)
        return true
    }

    private func _dragPicture(row: Int) -> (frame: NSRect, image: NSImage)? {
        for column in 0..<numberOfColumns {
            if let cell = view(atColumn: column, row: row, makeIfNecessary: false) as? NSTableCellView,
               let shown = cell.imageView, let image = shown.image {
                return (convert(shown.bounds, from: shown), image)
            }
        }
        return nil
    }

    public func draggingSession(_ session: NSDraggingSession,
                                sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        context == .withinApplication ? _sourceMaskHere : _sourceMaskElsewhere
    }

    public func draggingSession(_ session: NSDraggingSession, willBeginAt screenPoint: NSPoint) {
        _dragWillBegin(session, at: screenPoint, rows: _draggedRows)
    }

    public func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint,
                                operation: NSDragOperation) {
        _draggedRows = IndexSet()
        _dragEnded(session, at: screenPoint, operation: operation)
    }

    // MARK: The destination

    /// What is proposed for the pointer at `point`, in the table.
    func _proposedDrop(at point: NSPoint) -> _TableDrop {
        let pitch = rowHeight + intercellSpacing.height
        let count = numberOfRows
        guard pitch > 0, point.y.isFinite, point.y >= 0 else { return _TableDrop(row: 0, operation: .above) }
        guard point.y < CGFloat(count) * pitch else { return _TableDrop(row: count, operation: .above) }
        let row = Int(point.y / pitch)
        let within = point.y / pitch - CGFloat(row)
        if within < 0.25 { return _TableDrop(row: row, operation: .above) }
        if within >= 0.75 { return _TableDrop(row: row + 1, operation: .above) }
        return _TableDrop(row: row, operation: .on)
    }

    func _drawDrop(_ c: CGContext) {
        guard let drop = _drop else { return }
        let color = NSColor(calibratedRed: 0.22, green: 0.46, blue: 0.84, alpha: 1).cgColor
        c.saveGState()
        defer { c.restoreGState() }
        c.setStrokeColor(color)
        c.setFillColor(color)
        c.setLineWidth(2)
        switch drop.operation {
        case .above:
            let pitch = rowHeight + intercellSpacing.height
            let y = CGFloat(min(max(0, drop.row), numberOfRows)) * pitch
            c.fill(CGRect(x: 0, y: max(0, y - 1), width: bounds.width, height: 2))
        default:
            let r = drop.row < 0 ? visibleRect : rect(ofRow: drop.row)
            if !r.isEmpty { c.stroke(r.insetBy(dx: 1, dy: 1)) }
        }
    }
}
