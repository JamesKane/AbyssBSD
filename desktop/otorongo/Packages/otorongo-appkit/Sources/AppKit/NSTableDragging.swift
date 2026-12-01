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
// The image of a dragged row is its cell view's `draggingImageComponents`
// (a picture and the text, as Apple's page says), of the first column that
// has any. A data source with no `pasteboardWriterForRow` of its own may have
// the older `writeRowsWith`, called with the drag pasteboard before the drag
// begins, and the table then asks `dragImageForRows` for the image (its
// offset isn't used). `canDragRows(with:at:)` may refuse a drag.
//
// **Not there:** scrolling or opening an outline's item while a drag rests,
// animating rows apart, and a drop into
// an outline at a level other than the row's below the pointer.
//
// `draggingDestinationFeedbackStyle` is kept, and `.none` hides the mark;
// regular, source list and gap look alike (see the property).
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
    // MARK: The source

    /// Drag the rows pressed on, the press having been at `mouseDown`; false
    /// if none of them may be.
    func _beginDragging(from row: Int, event: NSEvent, at mouseDown: NSPoint) -> Bool {
        guard row < numberOfRows else { return false }
        let wanted = selectedRowIndexes.contains(row) ? selectedRowIndexes : IndexSet(integer: row)
        guard canDragRows(with: wanted.filteredIndexSet { $0 < numberOfRows }, at: mouseDown) else { return false }
        var rows = IndexSet()
        var items: [NSDraggingItem] = []
        _defaultWriterAsked = false
        for r in wanted where r < numberOfRows {
            guard let writer = _pasteboardWriter(row: r) else { continue }
            let item = NSDraggingItem(pasteboardWriter: writer)
            if let picture = _dragPicture(row: r) {
                item.imageComponentsProvider = picture.components
                item.setDraggingFrame(picture.frame, contents: nil)
            } else {
                item.setDraggingFrame(rect(ofRow: r), contents: nil)
            }
            items.append(item)
            rows.insert(r)
        }
        if items.isEmpty {
            // Nothing from the way that gives writers. Only a data source
            // that has none of its own (the default answered) may have the
            // older way; one that implements it and gave none for these
            // rows has refused them.
            guard _defaultWriterAsked else { return false }
            return _beginLegacyDragging(wanted.filteredIndexSet { $0 < numberOfRows }, event: event)
        }
        _draggedRows = rows
        _noteDragged(rows)
        beginDraggingSession(with: items, event: event, source: self)
        return true
    }

    /// The older way: the data source writes the rows to the drag
    /// pasteboard, which nothing else may touch, so with a drag under way
    /// nothing is asked.
    private func _beginLegacyDragging(_ rows: IndexSet, event: NSEvent) -> Bool {
        guard !rows.isEmpty, _Drag.current == nil else { return false }
        let board = _Drag.emptiedPasteboard()
        guard _writeRows(rows, to: board) else { return false }
        var offset = NSPoint.zero
        let columns = tableColumns
        let image = unsafe withUnsafeMutablePointer(to: &offset) {
            unsafe dragImageForRows(with: rows, tableColumns: columns, event: event, offset: $0)
        }
        // Where the image is: from the first row, as big as it came.
        // From the row the image starts at, which is the first on show.
        let first = _imagedRows(of: rows).first.map { rect(ofRow: $0) } ?? .zero
        let frame = NSRect(origin: first.origin, size: image.size)
        let item = NSDraggingItem(pasteboardWriter: _AlreadyWritten())
        item.setDraggingFrame(frame, contents: image)
        _draggedRows = rows
        _noteDragged(rows)
        _ = _beginDraggingSession(with: [item], event: event, source: self, keepingPasteboard: true)
        return true
    }

    /// The default `dragImageForRows`: each row's cell pictures (a cell
    /// view's components, or a text cell's text), stacked as the rows stand,
    /// over `columns`.
    func _defaultDragImage(rows dragRows: IndexSet, columns: [NSTableColumn]) -> NSImage {
        let shown = _imagedRows(of: dragRows)
        let frame = shown.map { rect(ofRow: $0) }.reduce(NSRect.null) { $0.union($1) }
        guard !frame.isNull, frame.width >= 1, frame.height >= 1 else { return NSImage(size: NSSize(width: 1, height: 1)) }
        let image = NSImage(size: NSSize(width: min(frame.width, Self._dragImageLimit), height: frame.height))
        image.lockFocus()
        for row in shown {
            for column in columns {
                // The columns asked for that this table has and shows.
                guard let c = tableColumns.firstIndex(where: { $0 === column }), !column.isHidden else { continue }
                let place = frameOfCell(atColumn: c, row: row)
                // The image is y up; the table is y down.
                let origin = NSPoint(x: place.minX - frame.minX, y: frame.maxY - place.maxY)
                _drawDragged(row: row, column: column, index: c, at: origin, size: place.size)
            }
        }
        image.unlockFocus()
        return image
    }

    /// The most an image of dragged rows takes either way, well inside what
    /// an image can be drawn into.
    static let _dragImageLimit: CGFloat = 4096

    /// The dragged rows that are drawn into the image: those on show, from
    /// the first, and no more than fit the limit; a selection of thousands is
    /// not asked of the data source for its picture. With none on show, the
    /// first.
    func _imagedRows(of rows: IndexSet) -> [Int] {
        let visible = self.rows(in: visibleRect)
        let range = visible.location..<(visible.location + visible.length)
        var chosen = rows.filter { range.contains($0) }
        if chosen.isEmpty, let first = rows.first { chosen = [first] }
        var kept: [Int] = []
        var top: CGFloat?
        for row in chosen {
            let r = rect(ofRow: row)
            top = top ?? r.minY
            if r.maxY - (top ?? 0) > Self._dragImageLimit, !kept.isEmpty { break }
            kept.append(row)
        }
        return kept
    }

    /// One cell's picture, upright in an image's unflipped drawing.
    private func _drawDragged(row: Int, column: NSTableColumn, index: Int, at origin: NSPoint, size: NSSize) {
        if let cell = view(atColumn: index, row: row, makeIfNecessary: false) as? NSTableCellView {
            for part in cell.draggingImageComponents {
                (part.contents as? NSImage)?._draw(
                    upright: part.frame.offsetBy(dx: origin.x, dy: origin.y), flipped: false)
            }
        } else if let data = column.dataCell(forRow: row) as? NSTextFieldCell {
            data.objectValue = _objectValue(column, row: row)
            data._labelImage(size: size)?._draw(upright: NSRect(origin: origin, size: size), flipped: false)
        }
    }

    /// The picture of a row: where it is and how it is made, from the first
    /// column whose cell view has components.
    private func _dragPicture(row: Int)
        -> (frame: NSRect, components: () -> [NSDraggingImageComponent])? {
        for column in 0..<numberOfColumns {
            if let cell = view(atColumn: column, row: row, makeIfNecessary: false) as? NSTableCellView,
               !cell.draggingImageComponents.isEmpty {
                return (convert(cell.bounds, from: cell), { [weak cell] in cell?.draggingImageComponents ?? [] })
            }
        }
        return nil
    }

    // MARK: The destination

    /// What is proposed for the pointer at `point`, in the table.
    func _proposedDrop(at point: NSPoint) -> _TableDrop {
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
        guard let drop = _drop, draggingDestinationFeedbackStyle != .none else { return }
        let color = NSColor(calibratedRed: 0.22, green: 0.46, blue: 0.84, alpha: 1).cgColor
        c.saveGState()
        defer { c.restoreGState() }
        c.setStrokeColor(color)
        c.setFillColor(color)
        c.setLineWidth(2)
        switch drop.operation {
        case .above:
            let y = CGFloat(min(max(0, drop.row), numberOfRows)) * pitch
            c.fill(CGRect(x: 0, y: max(0, y - 1), width: bounds.width, height: 2))
        default:
            let r = drop.row < 0 ? visibleRect : rect(ofRow: drop.row)
            if !r.isEmpty { c.stroke(r.insetBy(dx: 1, dy: 1)) }
        }
    }
}

/// What stands for the writer of an item whose pasteboard the data source
/// has already filled.
final class _AlreadyWritten: NSObject, NSPasteboardWriting {
    func writableTypes(for pasteboard: NSPasteboard) -> [NSPasteboard.PasteboardType] { [] }
    func pasteboardPropertyList(forType type: NSPasteboard.PasteboardType) -> Any? { nil }
}

public typealias NSPointPointer = UnsafeMutablePointer<NSPoint>
