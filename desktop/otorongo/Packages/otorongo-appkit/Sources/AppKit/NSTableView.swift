// SPDX-License-Identifier: BSD-2-Clause
//
// NSTableView (PHASE4 S5.3): rows in columns, all one height, cell-based and
// view-based over one row structure.
//
// **Rows** are numbers; where one is, is arithmetic. Only the rows that show
// have anything made for them: for each such row and column the table asks
// the delegate for a view once (`tableView(_:viewFor:row:)`) and keeps the
// answer while the row shows. A nil answer, which is the default, means the
// cell is drawn: the data cell (`tableView(_:dataCellFor:row:)`, else the
// column's) given the data source's object value. There is no asking a
// delegate which methods it has, so the answer decides, cell by cell.
// Values are asked for only while drawing, for what is drawn. NSOutlineView
// is the same table with items for rows.
//
// **Appearance:** Jaguar's lists have white paper and no stripes (`listview`,
// display-1). The selection is `listview.selection`: grey where the table
// hasn't the keyboard (display-1), else blue with white text, which no
// reference shows (unverified). It lies a pixel below the row's rectangle,
// and the first row's takes the top pixel too: 19 points, as display-1's one
// selected row is. How selected rows below the first, or several, look is
// in no reference (unverified); they join.
//
// From Apple's pages: `rowHeight` 16, which with the intercell spacing's 2
// is the 18-point pitch of tasks-1. **Unverified**, as the pages don't say:
// the spacing (3, 2), that the table is flipped and comes with a header and
// a corner view, which of Command- and Shift-click and the arrows do what,
// what `reloadData()` keeps of the selection (here: the rows still there),
// that a header click sorts before it tells the delegate, and which of the
// action and the double action a second click sends (here: the double
// action alone).
//
// Not here yet: editing, rows of different heights, row views, columns
// resized or moved by dragging, column selection and type select.
//
// **Dragging rows** (S5.6, NSTableDragging.swift).

@_spi(Otorongo) internal import Appearance

/// Where a table gets its rows. Default implementations natively, so a
/// method spelled differently is silently never called.
public protocol NSTableViewDataSource: AnyObject {
    @MainActor func numberOfRows(in tableView: NSTableView) -> Int
    @MainActor func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any?
    @MainActor func tableView(_ tableView: NSTableView, sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor])
    @MainActor func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)?
    /// The older way to start a drag: write the rows to the pasteboard, or
    /// refuse. Apple's page: not called if `pasteboardWriterForRow` is
    /// implemented (here: if it gave a writer, or none for a row it knew).
    @MainActor func tableView(_ tableView: NSTableView, writeRowsWith rowIndexes: IndexSet,
                              to pboard: NSPasteboard) -> Bool
    @MainActor func tableView(_ tableView: NSTableView, draggingSession session: NSDraggingSession,
                              willBeginAt screenPoint: NSPoint, forRowIndexes rowIndexes: IndexSet)
    @MainActor func tableView(_ tableView: NSTableView, draggingSession session: NSDraggingSession,
                              endedAt screenPoint: NSPoint, operation: NSDragOperation)
    @MainActor func tableView(_ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
                              proposedDropOperation dropOperation: NSTableView.DropOperation) -> NSDragOperation
    @MainActor func tableView(_ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int,
                              dropOperation: NSTableView.DropOperation) -> Bool
}

@MainActor extension NSTableViewDataSource {
    public func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
        // Says it was the default that answered: with no method of this name
        // of its own, the data source may have the older one.
        tableView._defaultWriterAsked = true
        return nil
    }
    public func tableView(_ tableView: NSTableView, writeRowsWith rowIndexes: IndexSet,
                          to pboard: NSPasteboard) -> Bool { false }
    public func tableView(_ tableView: NSTableView, draggingSession session: NSDraggingSession,
                          willBeginAt screenPoint: NSPoint, forRowIndexes rowIndexes: IndexSet) {}
    public func tableView(_ tableView: NSTableView, draggingSession session: NSDraggingSession,
                          endedAt screenPoint: NSPoint, operation: NSDragOperation) {}
    public func tableView(_ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
                          proposedDropOperation dropOperation: NSTableView.DropOperation) -> NSDragOperation { [] }
    public func tableView(_ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int,
                          dropOperation: NSTableView.DropOperation) -> Bool { false }
    public func numberOfRows(in tableView: NSTableView) -> Int { 0 }
    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? { nil }
    public func tableView(_ tableView: NSTableView, sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor]) {}
}

public protocol NSTableViewDelegate: NSControlTextEditingDelegate {
    @MainActor func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView?
    @MainActor func tableView(_ tableView: NSTableView, dataCellFor tableColumn: NSTableColumn?, row: Int) -> NSCell?
    @MainActor func tableView(_ tableView: NSTableView, willDisplayCell cell: Any, for tableColumn: NSTableColumn?,
                              row: Int)
    @MainActor func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool
    @MainActor func selectionShouldChange(in tableView: NSTableView) -> Bool
    @MainActor func tableViewSelectionDidChange(_ notification: Notification)
    @MainActor func tableView(_ tableView: NSTableView, mouseDownInHeaderOf tableColumn: NSTableColumn)
    @MainActor func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn)
}

@MainActor extension NSTableViewDelegate {
    public func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? { nil }
    public func tableView(_ tableView: NSTableView, dataCellFor tableColumn: NSTableColumn?, row: Int) -> NSCell? { nil }
    public func tableView(_ tableView: NSTableView, willDisplayCell cell: Any, for tableColumn: NSTableColumn?,
                          row: Int) {}
    public func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool { true }
    public func selectionShouldChange(in tableView: NSTableView) -> Bool { true }
    public func tableViewSelectionDidChange(_ notification: Notification) {}
    public func tableView(_ tableView: NSTableView, mouseDownInHeaderOf tableColumn: NSTableColumn) {}
    public func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {}
}

#if OTO_OBJC
@objc(NSTableView) @objcMembers
#endif
@Responder
@MainActor
open class NSTableView: NSControl, NSDraggingSource {
    // Dragging rows (NSTableDragging.swift).
    var _sourceMaskHere: NSDragOperation = .every
    var _sourceMaskElsewhere: NSDragOperation = []
    /// The rows being dragged from here.
    var _draggedRows = IndexSet()
    /// Where a drop here would go, while one is over the table.
    var _drop: _TableDrop? { didSet { if _drop != oldValue { needsDisplay = true } } }
    /// What the data source said to aim at instead.
    var _retarget: _TableDrop?
    /// Whether the last asking of the data source for a row's pasteboard
    /// writer was answered by the default, which is no implementation.
    var _defaultWriterAsked = false

    /// The most views of one identifier kept for `makeView` to give back.
    private static let reuseLimit = 64

    open class var selectionDidChangeNotification: Notification.Name {
        Notification.Name("NSTableViewSelectionDidChangeNotification")
    }

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        let header = NSTableHeaderView(frame: NSRect(x: 0, y: 0, width: frameRect.width,
                                                     height: NSTableHeaderView.height))
        header.tableView = self
        headerView = header
        cornerView = _NSTableCornerView(frame: NSRect(x: 0, y: 0, width: NSScroller.width,
                                                      height: NSTableHeaderView.height))
    }

    // MARK: Data source and delegate

    /// Setting it reloads the table.
    open weak var dataSource: (any NSTableViewDataSource)? {
        didSet { if dataSource !== oldValue { reloadData() } }
    }

    open weak var delegate: (any NSTableViewDelegate)? {
        didSet {
            guard delegate !== oldValue else { return }
            _dropViews()
            _updateViews()
            needsDisplay = true
        }
    }

    // MARK: Looks

    open var rowHeight: CGFloat = 16 { didSet { if rowHeight != oldValue { _columnsChanged() } } }

    /// The feedback shown when the user drags over the table (Apple's page).
    /// The default is `.regular`. `.none` shows no mark (the drop itself is
    /// as ever); the others draw the one mark this table has. **Not there:**
    /// the page's regular (a solid round-rect on a target row) and source
    /// list (an outline) differing, and `.gap`'s opening of a gap between
    /// rows; and the page's change to `.sourceList` when the selection
    /// highlight style is set to it (this table has no such style).
    open var draggingDestinationFeedbackStyle: NSTableView.DraggingDestinationFeedbackStyle = .regular {
        didSet { if draggingDestinationFeedbackStyle != oldValue { needsDisplay = true } }
    }

    /// How the rows are sized (Apple's page): by `rowHeight` (custom, the
    /// default), or by a size the system chooses, for a source list. The
    /// default asks for the user's preference, taken as medium here. The
    /// heights of small, medium and large are **unverified** (the pages
    /// give none): 20, 25 and 32.
    open var rowSizeStyle: NSTableView.RowSizeStyle = .custom {
        didSet { if rowSizeStyle != oldValue { _columnsChanged() } }
    }

    /// The style in force: `rowSizeStyle`, with the default made medium.
    open var effectiveRowSizeStyle: NSTableView.RowSizeStyle {
        rowSizeStyle == .default ? .medium : rowSizeStyle
    }

    /// The height of a row: `rowHeight` for custom rows, else the style's.
    var _rowHeight: CGFloat {
        switch effectiveRowSizeStyle {
        case .small: 20
        case .medium: 25
        case .large: 32
        default: rowHeight
        }
    }
    /// The room between cells, half of it on each side of one.
    open var intercellSpacing = NSSize(width: 3, height: 2) {
        didSet { if intercellSpacing != oldValue { _columnsChanged() } }
    }
    open var backgroundColor: NSColor = .white { didSet { needsDisplay = true } }
    /// Every other row in the theme's stripe. No Jaguar list has them
    /// (unverified).
    open var usesAlternatingRowBackgroundColors = false { didSet { needsDisplay = true } }

    open var headerView: NSTableHeaderView? {
        didSet {
            guard headerView !== oldValue else { return }
            headerView?.tableView = self
            enclosingScrollView?.tile()
        }
    }

    /// What a scroll view puts above its vertical scroller, beside the
    /// header. With none, the header goes on over the scroller's column, as
    /// the Finder's does (filemanager-3).
    /// Draw the pyramid of lines Process Listing's corner shows, on the
    /// default corner view.
    @_spi(Otorongo) open var showsCornerGlyph = false {
        didSet { (cornerView as? _NSTableCornerView)?.showsGlyph = showsCornerGlyph }
    }
    open var cornerView: NSView? {
        didSet { if cornerView !== oldValue { enclosingScrollView?.tile() } }
    }

    open override var isFlipped: Bool { true }
    open override var acceptsFirstResponder: Bool { isEnabled }

    open override func becomeFirstResponder() -> Bool {
        needsDisplay = true
        return true
    }

    open override func resignFirstResponder() -> Bool {
        needsDisplay = true
        return true
    }

    // MARK: Columns

    open private(set) var tableColumns: [NSTableColumn] = []
    open var numberOfColumns: Int { tableColumns.count }

    open func addTableColumn(_ tableColumn: NSTableColumn) {
        tableColumn.tableView = self
        tableColumns.append(tableColumn)
        _columnsChanged()
    }

    open func removeTableColumn(_ tableColumn: NSTableColumn) {
        guard let i = tableColumns.firstIndex(where: { $0 === tableColumn }) else { return }
        _dropViews()
        tableColumns.remove(at: i)
        tableColumn.tableView = nil
        _columnsChanged()
    }

    open func column(withIdentifier identifier: NSUserInterfaceItemIdentifier) -> Int {
        tableColumns.firstIndex { $0.identifier == identifier } ?? -1
    }

    open func tableColumn(withIdentifier identifier: NSUserInterfaceItemIdentifier) -> NSTableColumn? {
        tableColumns.first { $0.identifier == identifier }
    }

    /// Make the last column end where the clip view does.
    open func sizeLastColumnToFit() {
        guard let i = tableColumns.lastIndex(where: { !$0.isHidden }),
              let clip = superview as? NSClipView else { return }
        tableColumns[i].width = clip.bounds.width - _columnSpan(i).x - intercellSpacing.width
    }

    /// Where column `i` starts and how wide it is, spacing included; a
    /// hidden one has no width.
    func _columnSpan(_ i: Int) -> (x: CGFloat, width: CGFloat) {
        var x: CGFloat = 0
        for (n, column) in tableColumns.enumerated() {
            let w = column.isHidden ? 0 : column.width + intercellSpacing.width
            if n == i { return (x, w) }
            x += w
        }
        return (x, 0)
    }

    private var columnsWidth: CGFloat { _columnSpan(tableColumns.count).x }

    func _column(atX x: CGFloat) -> Int {
        var left: CGFloat = 0
        for (n, column) in tableColumns.enumerated() where !column.isHidden {
            let w = column.width + intercellSpacing.width
            if x >= left, x < left + w { return n }
            left += w
        }
        return -1
    }

    func _columnsChanged() {
        tile()
        _headerChanged()
    }

    func _headerChanged() {
        headerView?.needsDisplay = true
    }

    // MARK: Geometry

    var pitch: CGFloat { _rowHeight + intercellSpacing.height }

    open func rect(ofRow row: Int) -> NSRect {
        guard row >= 0, row < numberOfRows else { return .zero }
        return NSRect(x: 0, y: CGFloat(row) * pitch, width: bounds.width, height: pitch)
    }

    open func rect(ofColumn column: Int) -> NSRect {
        guard column >= 0, column < numberOfColumns else { return .zero }
        let span = _columnSpan(column)
        return NSRect(x: span.x, y: 0, width: span.width, height: bounds.height)
    }

    /// The rows that `rect` touches.
    open func rows(in rect: NSRect) -> NSRange {
        guard !rect.isEmpty, pitch > 0, numberOfRows > 0 else { return NSRange(location: 0, length: 0) }
        let first = max(0, rowNumber((rect.minY / pitch).rounded(.down)))
        let end = min(numberOfRows, rowNumber((rect.maxY / pitch).rounded(.up)))
        guard end > first else { return NSRange(location: 0, length: 0) }
        return NSRange(location: first, length: end - first)
    }

    /// The row at `point`, or -1.
    open func row(at point: NSPoint) -> Int {
        guard pitch > 0, point.y >= 0, point.x >= bounds.minX, point.x < bounds.maxX else { return -1 }
        let row = rowNumber((point.y / pitch).rounded(.down))
        return row >= 0 && row < numberOfRows ? row : -1
    }

    /// A whole number of rows as a row number, kept to what there is: one
    /// before the first, or one past the last, for anything further, and the
    /// former for what isn't a number. (`Int` of such a value traps.)
    private func rowNumber(_ value: CGFloat) -> Int {
        guard value > -1 else { return -1 }
        return value < CGFloat(numberOfRows) + 1 ? Int(value) : numberOfRows + 1
    }

    /// The column at `point`, or -1.
    open func column(at point: NSPoint) -> Int { _column(atX: point.x) }

    /// A cell's rectangle: where its row and column cross, less the
    /// intercell spacing.
    open func frameOfCell(atColumn column: Int, row: Int) -> NSRect {
        let r = rect(ofRow: row), c = rect(ofColumn: column)
        guard !r.isEmpty, c.width > 0 else { return .zero }
        return NSRect(x: c.minX, y: r.minY, width: c.width, height: r.height)
            .insetBy(dx: intercellSpacing.width / 2, dy: intercellSpacing.height / 2)
    }

    // MARK: Layout

    /// The size of the rows and columns; the frame is at least the clip
    /// view's, and a scroll view needs scrollers only for this.
    override var _naturalSize: NSSize {
        // A point more than the rows, for the last one's selection.
        NSSize(width: columnsWidth, height: numberOfRows > 0 ? CGFloat(numberOfRows) * pitch + 1 : 0)
    }

    /// Size the table to its rows and columns, and place the views of those
    /// that show.
    open func tile() {
        var size = _naturalSize
        if let clip = superview as? NSClipView {
            size.width = max(size.width, clip.bounds.width)
            size.height = max(size.height, clip.bounds.height)
        }
        setFrameSize(size)
        // Which scrollers show follows the rows, whatever the frame did.
        if let clip = superview as? NSClipView { clip.superview?.reflectScrolledClipView(clip) }
        _updateViews()
        needsDisplay = true
    }

    override func _enclosingClipResized() { tile() }
    override func _visibleAreaChanged() { _updateViews() }

    open override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        _updateViews()
    }

    // MARK: Rows

    private var _rowCount = 0
    open var numberOfRows: Int { _rowCount }
    func _setRowCount(_ count: Int) { _rowCount = count }

    /// Ask for the rows again and draw what shows. The rows selected stay
    /// selected by number, those still there.
    open func reloadData() {
        _forgetDrop()
        _dropViews()
        _reloadRows()
        _rowCount = _countRows()
        let before = _selection
        _select(_selection.filteredIndexSet { $0 < self._rowCount }, lead: _lead, post: false)
        tile()
        if _selection != before { _postSelectionDidChange() }
    }

    /// The number of rows changed at the end; the rest stand.
    open func noteNumberOfRowsChanged() {
        _forgetDrop()
        _reloadRows()
        _rowCount = _countRows()
        let before = _selection
        _select(_selection.filteredIndexSet { $0 < self._rowCount }, lead: _lead, post: false)
        tile()
        if _selection != before { _postSelectionDidChange() }
    }

    /// Ask again for these cells.
    open func reloadData(forRowIndexes rowIndexes: IndexSet, columnIndexes: IndexSet) {
        for row in rowIndexes {
            guard var made = _realized[row] else { continue }
            for c in columnIndexes where c >= 0 && c < numberOfColumns {
                if let slot = made.removeValue(forKey: ObjectIdentifier(tableColumns[c])) { retire(slot) }
            }
            _realized[row] = made
        }
        _updateViews()
        needsDisplay = true
    }

    // What an outline view does its own way.

    func _reloadRows() {}
    func _countRows() -> Int { max(0, dataSource?.numberOfRows(in: self) ?? 0) }
    func _objectValue(_ column: NSTableColumn, row: Int) -> Any? {
        dataSource?.tableView(self, objectValueFor: column, row: row)
    }
    func _delegateView(_ column: NSTableColumn, row: Int) -> NSView? {
        delegate?.tableView(self, viewFor: column, row: row)
    }
    func _delegateCell(_ column: NSTableColumn, row: Int) -> NSCell? {
        delegate?.tableView(self, dataCellFor: column, row: row)
    }
    func _willDisplay(_ cell: NSCell, _ column: NSTableColumn, row: Int) {
        delegate?.tableView(self, willDisplayCell: cell, for: column, row: row)
    }
    func _pasteboardWriter(row: Int) -> (any NSPasteboardWriting)? {
        dataSource?.tableView(self, pasteboardWriterForRow: row)
    }
    func _dragWillBegin(_ session: NSDraggingSession, at point: NSPoint, rows: IndexSet) {
        dataSource?.tableView(self, draggingSession: session, willBeginAt: point, forRowIndexes: rows)
    }
    func _dragEnded(_ session: NSDraggingSession, at point: NSPoint, operation: NSDragOperation) {
        dataSource?.tableView(self, draggingSession: session, endedAt: point, operation: operation)
    }
    func _validateDrop(_ info: any NSDraggingInfo, _ proposed: _TableDrop) -> NSDragOperation {
        dataSource?.tableView(self, validateDrop: info, proposedRow: proposed.row,
                              proposedDropOperation: proposed.operation) ?? []
    }
    func _acceptDrop(_ info: any NSDraggingInfo, _ drop: _TableDrop) -> Bool {
        dataSource?.tableView(self, acceptDrop: info, row: drop.row, dropOperation: drop.operation) ?? false
    }
    /// What the rows write, the older way; false to refuse the drag.
    func _writeRows(_ rows: IndexSet, to pasteboard: NSPasteboard) -> Bool {
        dataSource?.tableView(self, writeRowsWith: rows, to: pasteboard) ?? false
    }
    func _forgetDropTarget() {}
    func _noteDragged(_ rows: IndexSet) {}
    func _shouldSelect(_ row: Int) -> Bool { delegate?.tableView(self, shouldSelectRow: row) ?? true }
    func _selectionShouldChange() -> Bool { delegate?.selectionShouldChange(in: self) ?? true }
    func _postSelectionDidChange() {
        let n = Notification(name: Self.selectionDidChangeNotification, object: self)
        delegate?.tableViewSelectionDidChange(n)
        NotificationCenter.default.post(n)
    }
    func _sortDescriptorsDidChange(_ old: [NSSortDescriptor]) {
        dataSource?.tableView(self, sortDescriptorsDidChange: old)
    }
    func _headerPressed(_ column: NSTableColumn) {
        delegate?.tableView(self, mouseDownInHeaderOf: column)
    }
    func _delegateDidClick(_ column: NSTableColumn) {
        delegate?.tableView(self, didClick: column)
    }

    // MARK: Dragging rows (see NSTableDragging.swift)

    /// What may be done with rows dragged within the application, and out of
    /// it.
    open func setDraggingSourceOperationMask(_ mask: NSDragOperation, forLocal isLocal: Bool) {
        if isLocal { _sourceMaskHere = mask } else { _sourceMaskElsewhere = mask }
    }

    open func draggingSession(_ session: NSDraggingSession,
                              sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        context == .withinApplication ? _sourceMaskHere : _sourceMaskElsewhere
    }

    open func draggingSession(_ session: NSDraggingSession, willBeginAt screenPoint: NSPoint) {
        _dragWillBegin(session, at: screenPoint, rows: _draggedRows)
    }

    open func draggingSession(_ session: NSDraggingSession, movedTo screenPoint: NSPoint) {}

    open func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint,
                              operation: NSDragOperation) {
        _draggedRows = IndexSet()
        _dragEnded(session, at: screenPoint, operation: operation)
    }

    open func ignoreModifierKeys(for session: NSDraggingSession) -> Bool { false }

    /// Whether the rows may be dragged from where the press was (Apple's
    /// page): consulted before a drag begins; false refuses it. The default
    /// allows it.
    open func canDragRows(with rowIndexes: IndexSet, at mouseDownPoint: NSPoint) -> Bool { true }

    /// The picture of the rows dragged by the older way (`writeRowsWith`):
    /// each row's cell pictures (a cell view's components, or a text cell's
    /// text), stacked as the rows stand, over `tableColumns`. A subclass may
    /// give its own. The offset is left as it came, which centres the
    /// pointer.
    open func dragImageForRows(with dragRows: IndexSet, tableColumns: [NSTableColumn], event dragEvent: NSEvent,
                               offset dragImageOffset: NSPointPointer) -> NSImage {
        _defaultDragImage(rows: dragRows, columns: tableColumns)
    }

    /// Say where the drop proposed should go instead. Apple's page: on a row
    /// is row 0 to the last (-1 with "on" is the whole table), and above a
    /// row is 0 to the number of rows (the last being below the last row).
    /// Anything else is ignored here (unverified: Apple's page says nothing
    /// of it), and so the proposal stands.
    open func setDropRow(_ row: Int, dropOperation: NSTableView.DropOperation) {
        let count = numberOfRows
        if dropOperation == .on {
            guard row >= -1, row < count else { return }
        } else if dropOperation == .above {
            guard row >= 0, row <= count else { return }
        } else {
            return
        }
        _retarget = _TableDrop(row: row, operation: dropOperation)
        _retargetedByRow()
    }

    /// An outline's retargeting by item gives way to one by row.
    func _retargetedByRow() {}

    /// Whether a drop is marked for what the data source answered: only for
    /// an operation the source allows.
    func _marks(_ answer: NSDragOperation, for info: any NSDraggingInfo) -> Bool {
        !answer.intersection(info.draggingSourceOperationMask).isEmpty
    }

    // MARK: Drops

    /// Whatever drop was aimed is aimed no longer.
    func _forgetDrop() {
        _drop = nil
        _forgetDropTarget()
    }

    open override func draggingEnded(_ sender: any NSDraggingInfo) { _forgetDrop() }

    func _dragOver(_ sender: any NSDraggingInfo) -> NSDragOperation {
        _retarget = nil
        let proposed = _proposedDrop(at: convert(sender.draggingLocation, from: nil))
        let operation = _validateDrop(sender, proposed)
        _drop = _marks(operation, for: sender) ? _retarget ?? proposed : nil
        return operation
    }

    open override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation { _dragOver(sender) }
    open override func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation { _dragOver(sender) }

    open override func draggingExited(_ sender: (any NSDraggingInfo)?) {
        _drop = nil
        _forgetDropTarget()
    }

    open override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        guard let drop = _drop else { return false }
        _drop = nil
        defer { _forgetDropTarget() }
        return _acceptDrop(sender, drop)
    }

    // MARK: Cell views

    /// What was answered for one cell of a row that shows: its view, or nil
    /// for a drawn cell.
    private struct CellSlot {
        var view: NSView?
        /// The table gave the view a value, which it takes back, and only
        /// that, when the view is given back for reuse.
        var assigned = false
    }
    private var _realized: [Int: [ObjectIdentifier: CellSlot]] = [:]
    private var reuse: [NSUserInterfaceItemIdentifier: [NSView]] = [:]
    private var updating = false

    /// The rows anything has been made for (for tests).
    var _realizedRows: [Int] { _realized.keys.sorted() }

    private func retire(_ slot: CellSlot) {
        guard let view = slot.view else { return }
        view.removeFromSuperview()
        if let id = view.identifier, (reuse[id]?.count ?? 0) < Self.reuseLimit {
            // Not left holding the last row's value for a row that has none:
            // what the table gave, not what the delegate set itself.
            if slot.assigned { (view as? any NSTableCellValueReceiving)?.objectValue = nil }
            view._receive(backgroundStyle: .normal)
            reuse[id, default: []].append(view)
        }
    }

    private func retire(row: Int) {
        guard let slots = _realized.removeValue(forKey: row) else { return }
        for slot in slots.values { retire(slot) }
    }

    func _dropViews() {
        for row in Array(_realized.keys) { retire(row: row) }
    }

    /// Make what the rows that show need, and let go of the rest.
    func _updateViews() {
        // A table that is nowhere yet shows nothing: it isn't clipped, and
        // would have every row made.
        guard !updating, superview != nil else { return }
        updating = true
        defer { updating = false }
        let shown = rows(in: visibleRect)
        let range = shown.location..<(shown.location + shown.length)
        for row in Array(_realized.keys) where !range.contains(row) { retire(row: row) }
        for column in tableColumns where column.isHidden {
            let key = ObjectIdentifier(column)
            for row in Array(_realized.keys) {
                if let slot = _realized[row]?.removeValue(forKey: key) { retire(slot) }
            }
        }
        for row in range {
            for (c, column) in tableColumns.enumerated() where !column.isHidden {
                realize(row: row, column: c, column)
            }
        }
    }

    private func realize(row: Int, column c: Int, _ column: NSTableColumn) {
        let key = ObjectIdentifier(column)
        let frame = frameOfCell(atColumn: c, row: row)
        if let slot = _realized[row]?[key] {
            slot.view?.frame = frame
            return
        }
        let view = _delegateView(column, row: row)
        _realized[row, default: [:]][key] = CellSlot(view: view)
        if let view {
            view.frame = frame
            (view as? NSTableCellView)?.rowSizeStyle = effectiveRowSizeStyle
            // A view that takes the row's value is given the data source's,
            // if it has one: what the delegate set in `viewFor` stands
            // otherwise (Apple's pages for `objectValue` and `viewFor`).
            if let receiver = view as? any NSTableCellValueReceiving, let value = _objectValue(column, row: row) {
                receiver.objectValue = value
                _realized[row]?[key]?.assigned = true
            }
            addSubview(view)
        }
    }

    /// A view with `identifier` that has gone out of use, for the delegate
    /// to fill again; nil if there is none. (Nibs, which Apple's also makes
    /// views from, aren't read.)
    open func makeView(withIdentifier identifier: NSUserInterfaceItemIdentifier, owner: Any?) -> NSView? {
        reuse[identifier]?.popLast()
    }

    open func view(atColumn column: Int, row: Int, makeIfNecessary: Bool) -> NSView? {
        guard column >= 0, column < numberOfColumns, row >= 0, row < numberOfRows else { return nil }
        let c = tableColumns[column]
        if _realized[row]?[ObjectIdentifier(c)] == nil, makeIfNecessary { realize(row: row, column: column, c) }
        return _realized[row]?[ObjectIdentifier(c)]?.view
    }

    private func place(of view: NSView) -> (row: Int, column: Int)? {
        for (row, slots) in _realized {
            for (key, slot) in slots {
                guard let cell = slot.view, view === cell || view.isDescendant(of: cell) else { continue }
                if let c = tableColumns.firstIndex(where: { ObjectIdentifier($0) == key }) { return (row, c) }
            }
        }
        return nil
    }

    /// The row whose cell view is `view` or holds it, or -1.
    open func row(for view: NSView) -> Int { place(of: view)?.row ?? -1 }
    open func column(for view: NSView) -> Int { place(of: view)?.column ?? -1 }

    // MARK: Selection

    private var _selection = IndexSet()
    /// The row last selected, which the arrows go on from.
    private var _lead = -1
    /// The row a Shift-extended selection is measured from.
    private var _anchor = -1

    open var allowsMultipleSelection = false
    open var allowsEmptySelection = true

    open var selectedRowIndexes: IndexSet { _selection }
    /// The row selected last, or -1.
    open var selectedRow: Int { _lead }
    open var numberOfSelectedRows: Int { _selection.count }
    open func isRowSelected(_ row: Int) -> Bool { _selection.contains(row) }

    /// Set the selection (the delegate is not asked, as it isn't for a
    /// change the program makes).
    func _select(_ rows: IndexSet, lead: Int, anchor: Int? = nil, post: Bool = true) {
        let changed = rows != _selection
        _selection = rows
        _lead = rows.contains(lead) ? lead : (rows.last ?? -1)
        if let anchor { _anchor = anchor }
        if !rows.contains(_anchor) { _anchor = _lead }
        guard changed else { return }
        needsDisplay = true
        if post { _postSelectionDidChange() }
    }

    var _selectionAnchor: Int { _anchor }

    /// Select `indexes`, or add them. Rows that aren't there are left out.
    /// Several rows are selected even where the user may select only one.
    open func selectRowIndexes(_ indexes: IndexSet, byExtendingSelection extend: Bool) {
        let valid = indexes.filteredIndexSet { $0 >= 0 && $0 < self.numberOfRows }
        let wanted = extend ? _selection.union(valid) : valid
        _select(wanted, lead: valid.last ?? _lead, anchor: valid.first)
    }

    open func deselectRow(_ row: Int) {
        guard _selection.contains(row) else { return }
        var rows = _selection
        rows.remove(row)
        _select(rows, lead: _lead)
    }

    @IBAction open func selectAll(_ sender: Any?) {
        guard allowsMultipleSelection, _selectionShouldChange() else { return }
        let rows = IndexSet((0..<numberOfRows).filter { _shouldSelect($0) })
        _select(rows, lead: rows.last ?? -1, anchor: rows.first)
    }

    @IBAction open func deselectAll(_ sender: Any?) {
        guard allowsEmptySelection, _selectionShouldChange() else { return }
        _select(IndexSet(), lead: -1)
    }

    /// A change the user makes: the delegate may refuse it, or rows of it.
    private func userSelect(_ rows: IndexSet, lead: Int, anchor: Int) {
        let added = rows.subtracting(_selection)
        let allowed = rows.subtracting(IndexSet(added.filter { !_shouldSelect($0) }))
        // Nothing of what was asked for may be selected: leave things be.
        if !added.isEmpty, allowed.intersection(added).isEmpty { return }
        if allowed.isEmpty, !allowsEmptySelection { return }
        guard allowed != _selection else {
            if allowed.contains(lead) { _lead = lead }
            return
        }
        guard _selectionShouldChange() else { return }
        _select(allowed, lead: lead, anchor: anchor)
    }

    /// Every row from the anchor to `row`.
    private func extend(to row: Int) {
        let anchor = _anchor >= 0 ? _anchor : row
        userSelect(IndexSet(integersIn: min(anchor, row)...max(anchor, row)), lead: row, anchor: anchor)
    }

    private func click(row: Int, flags: NSEvent.ModifierFlags) {
        if row < 0 {
            if !flags.contains(.command), !flags.contains(.shift), !_selection.isEmpty, allowsEmptySelection {
                userSelect(IndexSet(), lead: -1, anchor: -1)
            }
            return
        }
        if flags.contains(.command) {
            var rows = _selection
            if rows.contains(row) {
                rows.remove(row)
                userSelect(rows, lead: rows.last ?? -1, anchor: rows.last ?? -1)
            } else {
                if !allowsMultipleSelection { rows = IndexSet() }
                rows.insert(row)
                userSelect(rows, lead: row, anchor: row)
            }
        } else if flags.contains(.shift), allowsMultipleSelection {
            extend(to: row)
        } else {
            userSelect(IndexSet(integer: row), lead: row, anchor: row)
        }
    }

    // MARK: Actions

    open var doubleAction: Selector?
    /// The row of the click whose action is being sent, or -1 (outside the
    /// rows, or no click).
    open private(set) var clickedRow = -1
    open private(set) var clickedColumn = -1

    private func send(_ selector: Selector?, row: Int, column: Int) {
        guard let selector else { return }
        (clickedRow, clickedColumn) = (row, column)
        sendAction(selector, to: target)
        (clickedRow, clickedColumn) = (-1, -1)
    }

    // MARK: Scrolling

    open func scrollRowToVisible(_ row: Int) {
        let r = rect(ofRow: row)
        guard !r.isEmpty else { return }
        var shown = visibleRect
        if shown.isEmpty { shown = r }
        // Only down or up.
        scrollToVisible(NSRect(x: shown.minX, y: r.minY, width: shown.width, height: r.height))
    }

    open func scrollColumnToVisible(_ column: Int) {
        let c = rect(ofColumn: column)
        guard !c.isEmpty else { return }
        let shown = visibleRect
        scrollToVisible(NSRect(x: c.minX, y: shown.minY, width: c.width, height: shown.height))
    }

    // MARK: Sorting

    /// The order the table shows as sorted by, first things first. The data
    /// source is told of a change, and sorts and reloads.
    open var sortDescriptors: [NSSortDescriptor] = [] {
        didSet {
            guard sortDescriptors.count != oldValue.count
                    || !zip(sortDescriptors, oldValue).allSatisfy({ $0 === $1 }) else { return }
            _headerChanged()
            _sortDescriptorsDidChange(oldValue)
        }
    }

    /// The column whose header is drawn as sorted; when nil, the one the
    /// first sort descriptor belongs to.
    open weak var highlightedTableColumn: NSTableColumn? { didSet { _headerChanged() } }

    private static func sameKey(_ a: NSSortDescriptor, _ b: NSSortDescriptor) -> Bool {
        if a === b { return true }
        let x: AnyKeyPath? = a.keyPath, y: AnyKeyPath? = b.keyPath
        guard let x, let y else { return false }
        return x == y
    }

    private func primary(of column: NSTableColumn) -> NSSortDescriptor? {
        guard let first = sortDescriptors.first, let prototype = column.sortDescriptorPrototype,
              Self.sameKey(first, prototype) else { return nil }
        return first
    }

    var _sortedColumn: NSTableColumn? { highlightedTableColumn ?? tableColumns.first { primary(of: $0) != nil } }

    /// The way `column` is sorted, if the table is sorted by it first.
    func _sortAscending(_ column: NSTableColumn) -> Bool? { primary(of: column)?.ascending }

    func _headerClicked(_ column: NSTableColumn, clickCount: Int) {
        guard isEnabled, let index = tableColumns.firstIndex(where: { $0 === column }) else { return }
        if clickCount == 2, doubleAction != nil {
            send(doubleAction, row: -1, column: index)
            return
        }
        if let prototype = column.sortDescriptorPrototype {
            if let first = primary(of: column), let reversed = first.reversedSortDescriptor as? NSSortDescriptor {
                sortDescriptors = [reversed] + sortDescriptors.dropFirst()
            } else {
                sortDescriptors = [prototype] + sortDescriptors.filter { !Self.sameKey($0, prototype) }
            }
        }
        _delegateDidClick(column)
    }

    // MARK: Mouse

    /// The press being tracked: where it began, if it may still send an
    /// action.
    private var press: _TablePress?

    /// A press that something else takes (the disclosure triangle); true if
    /// it did.
    func _takesPress(at point: NSPoint, row: Int, event: NSEvent) -> Bool { false }

    open override func mouseDown(with event: NSEvent) {
        press = nil
        guard isEnabled else { return }
        if window?.firstResponder !== self { _ = window?.makeFirstResponder(self) }
        let p = convert(event.locationInWindow, from: nil)
        let r = row(at: p), c = column(at: p)
        if r >= 0, _takesPress(at: p, row: r, event: event) { return }
        let flags = event.modifierFlags
        press = _TablePress(row: r, column: c, clicks: event.clickCount, drags: !flags.contains(.command), at: p)
        // A plain press on one of several selected rows may be the start of
        // dragging them all: the others are let go at the release.
        if r >= 0, !flags.contains(.command), !flags.contains(.shift), _selection.count > 1,
           _selection.contains(r) {
            press?.waits = true
        } else {
            click(row: r, flags: flags)
        }
    }

    open override func mouseDragged(with event: NSEvent) {
        guard let press, press.drags, press.row >= 0 else { return }
        let p = convert(event.locationInWindow, from: nil)
        if !press.isSelecting {
            // Until it has gone a little way it is a click.
            guard abs(p.x - press.at.x) > 3 || abs(p.y - press.at.y) > 3 else { return }
            if _beginDragging(from: press.row, event: event, at: press.at) {
                self.press = nil
                return
            }
            self.press?.isSelecting = true
            // With nothing to drag the press is what it would have been.
            if press.waits {
                self.press?.waits = false
                if press.row < numberOfRows { click(row: press.row, flags: []) }
            }
        }
        _ = autoscroll(with: event)
        guard numberOfRows > 0, pitch > 0 else { return }
        let r = min(max(0, rowNumber((p.y / pitch).rounded(.down))), numberOfRows - 1)
        guard r != _lead else { return }
        if allowsMultipleSelection { extend(to: r) } else { userSelect(IndexSet(integer: r), lead: r, anchor: r) }
    }

    open override func mouseUp(with event: NSEvent) {
        guard let press else { return }
        self.press = nil
        // A reload since the press may have left no such row.
        if press.waits, !press.isSelecting, press.row < numberOfRows { click(row: press.row, flags: []) }
        // A reload since the press may have left no such row or column.
        send(press.clicks == 2 && doubleAction != nil ? doubleAction : action,
             row: press.row < numberOfRows ? press.row : -1,
             column: press.column < numberOfColumns ? press.column : -1)
    }

    // MARK: Keys

    private func arrow(by step: Int, extending: Bool) {
        guard numberOfRows > 0 else { return }
        // From the end the selection is growing at.
        var row = _lead < 0 ? (step > 0 ? -1 : numberOfRows) : _lead
        repeat {
            row += step
            guard row >= 0, row < numberOfRows else { return }
        } while !_shouldSelect(row)
        if extending, allowsMultipleSelection {
            extend(to: row)
        } else {
            userSelect(IndexSet(integer: row), lead: row, anchor: row)
        }
        scrollRowToVisible(row)
    }

    /// The key's character, as Cocoa numbers the arrows.
    func _key(_ event: NSEvent) -> Int {
        Int(event.charactersIgnoringModifiers?.unicodeScalars.first?.value ?? 0)
    }

    open override func keyDown(with event: NSEvent) {
        let extending = event.modifierFlags.contains(.shift)
        switch _key(event) {
        case NSUpArrowFunctionKey: arrow(by: -1, extending: extending)
        case NSDownArrowFunctionKey: arrow(by: 1, extending: extending)
        default: super.keyDown(with: event)
        }
    }

    // MARK: Drawing

    var _selectionIsFocused: Bool { window?.isKeyWindow == true && window?.firstResponder === self }

    /// What is drawn behind a row's cells and over its selection: the
    /// outline's triangle.
    func _drawAdornments(row: Int, in context: CGContext) {}

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(backgroundColor.cgColor)
        c.fill(dirtyRect)
        let range = rows(in: dirtyRect)
        // Nothing tells a table that it, or a view it is in, is no longer
        // hidden: make now what that left unmade.
        if (range.location..<(range.location + range.length)).contains(where: { _realized[$0] == nil }) {
            _updateViews()
        }
        let focused = _selectionIsFocused
        let drawnRows = range.location..<(range.location + range.length)
        // Every row's ground first: a selection reaches into the next row.
        if usesAlternatingRowBackgroundColors {
            for row in drawnRows where row % 2 == 1 {
                drawPart("listview.stripe", in: rect(ofRow: row), flipped: true, context: c)
            }
        }
        // The row above what is drawn may reach into it.
        let above = max(0, drawnRows.lowerBound - 1)
        for row in _selection where row >= above && row < drawnRows.upperBound {
            drawPart("listview.selection", state: PartState(focused ? .focused : []), in: selectionRect(row),
                     flipped: true, context: c)
        }
        for row in drawnRows {
            _drawAdornments(row: row, in: c)
            let emphasized = focused && _selection.contains(row)
            for slot in _realized[row]?.values.map({ $0 }) ?? [] {
                slot.view?._receive(backgroundStyle: emphasized ? .emphasized : .normal)
            }
            drawCells(row: row, emphasized: emphasized, dirtyRect, c)
        }
        _drawDrop(c)
    }

    /// The selection stands on its row's top and stops a pixel short of the
    /// next row's, as Process Listing's does (`tasks-2`: 17 of 18), instead of
    /// lying a pixel below its row as `display-1`'s does.
    @_spi(Otorongo) open var selectionLeavesGapBelow = false { didSet { needsDisplay = true } }

    private func selectionRect(_ row: Int) -> NSRect {
        var r = rect(ofRow: row)
        if selectionLeavesGapBelow { r.size.height -= 1; return r }
        if row == 0 { r.size.height += 1 } else { r.origin.y += 1 }
        return r
    }

    private func drawCells(row: Int, emphasized: Bool, _ dirtyRect: NSRect, _ c: CGContext) {
        for (i, column) in tableColumns.enumerated() where !column.isHidden {
            // A cell with a view draws itself.
            if _realized[row]?[ObjectIdentifier(column)]?.view != nil { continue }
            let frame = frameOfCell(atColumn: i, row: row)
            guard !frame.isEmpty, frame.intersects(dirtyRect) else { continue }
            guard let cell = _delegateCell(column, row: row) ?? (column.dataCell(forRow: row) as? NSCell)
            else { continue }
            cell.objectValue = _objectValue(column, row: row)
            _willDisplay(cell, column, row: row)
            cell.backgroundStyle = emphasized ? .emphasized : .normal
            c.saveGState()
            c.clip(to: frame)
            cell.draw(withFrame: frame, in: self)
            c.restoreGState()
            // A cell is the data cell of a column, or the delegate's, and
            // may be drawn on another row's ground next.
            cell.backgroundStyle = .normal
        }
    }
}
