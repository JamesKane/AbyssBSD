// SPDX-License-Identifier: BSD-2-Clause
//
// The members of Apple's pages that tables, image views and search fields
// lacked (Fable's review of what the Finder needed of AppKit, row 12): the
// row size style, the older drag methods, `canDragRows`, drag image
// components, `imageAlignment` and the search cell's flags.

import Foundation
import Testing
@_spi(Otorongo) @testable import AppKit

@MainActor private var held: [AnyObject] = []

@MainActor private func turn() {
    for _ in 0..<3 { _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.001)) }
}

// MARK: - A table that is dragged from

/// Only the older method: the rows it is given are written as text.
@MainActor private final class Legacy: NSTableViewDataSource {
    var rows = ["a", "b", "c"]
    var refuses = false
    var written: [IndexSet] = []
    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }
    func tableView(_ tableView: NSTableView, writeRowsWith rowIndexes: IndexSet, to pboard: NSPasteboard) -> Bool {
        written.append(rowIndexes)
        guard !refuses else { return false }
        _ = pboard.declareTypes([.string], owner: nil)
        return pboard.setString(rowIndexes.map { rows[$0] }.joined(separator: "+"), forType: .string)
    }
    func tableView(_ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
                   proposedDropOperation dropOperation: NSTableView.DropOperation) -> NSDragOperation { .copy }
    var accepted: [String] = []
    func tableView(_ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int,
                   dropOperation: NSTableView.DropOperation) -> Bool {
        accepted.append(info.draggingPasteboard.string(forType: .string) ?? "")
        return true
    }
}

/// Both ways: the newer one answers nothing for its rows, and so refuses
/// them; the older must then not be called.
@MainActor private final class Both: NSTableViewDataSource {
    var olderCalls = 0
    func numberOfRows(in tableView: NSTableView) -> Int { 3 }
    func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? { nil }
    func tableView(_ tableView: NSTableView, writeRowsWith rowIndexes: IndexSet, to pboard: NSPasteboard) -> Bool {
        olderCalls += 1
        return true
    }
}

/// An outline with only the older method.
@MainActor private final class OldTree: NSOutlineViewDataSource {
    var written: [[String]] = []
    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int { item == nil ? 3 : 0 }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any { ["x", "y", "z"][index] }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool { false }
    func outlineView(_ outlineView: NSOutlineView, writeItems items: [Any], to pasteboard: NSPasteboard) -> Bool {
        let names = items.compactMap { $0 as? String }
        written.append(names)
        _ = pasteboard.declareTypes([.string], owner: nil)
        return pasteboard.setString(names.joined(separator: "+"), forType: .string)
    }
}

/// A table that is told what is asked of it.
@MainActor private final class Spying: NSTableView {
    var refuse = false
    var asked: [(IndexSet, NSPoint)] = []
    var image: NSImage?
    var imageRows: [IndexSet] = []
    override func canDragRows(with rowIndexes: IndexSet, at mouseDownPoint: NSPoint) -> Bool {
        asked.append((rowIndexes, mouseDownPoint))
        return !refuse
    }
    override func dragImageForRows(with dragRows: IndexSet, tableColumns: [NSTableColumn], event dragEvent: NSEvent,
                                   offset dragImageOffset: NSPointPointer) -> NSImage {
        imageRows.append(dragRows)
        return image ?? super.dragImageForRows(with: dragRows, tableColumns: tableColumns, event: dragEvent,
                                               offset: dragImageOffset)
    }
}

@MainActor private func made(_ table: NSTableView, _ source: any NSTableViewDataSource, in w: NSWindow,
                             x: CGFloat) -> NSTableView {
    let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
    c.width = 97
    table.addTableColumn(c)
    table.headerView = nil
    table.dataSource = source
    table.registerForDraggedTypes([.string])
    let scroll = NSScrollView(frame: NSRect(x: x, y: 0, width: 100, height: 100))
    scroll.documentView = table
    w.contentView!.addSubview(scroll)
    held += [table, source, scroll]
    return table
}

@MainActor private func at(_ table: NSTableView, _ y: CGFloat) -> NSPoint { table.convert(NSPoint(x: 20, y: y), to: nil) }
@MainActor private func send(_ type: NSEvent.EventType, _ p: NSPoint, in w: NSWindow) {
    NSApp.sendEvent(mouse(type, p, in: w))
}

@MainActor @Suite(.serialized) struct TableDragGapTests {
    init() { _Drag.current?.end([]) }

    private func setup(_ from: NSTableView, _ source: any NSTableViewDataSource)
        -> (NSWindow, NSTableView, Legacy) {
        _ = freshApp()
        let w = window(NSSize(width: 300, height: 200))
        w.makeKeyAndOrderFront(nil)
        held.append(w)
        let target = Legacy()
        _ = made(from, source, in: w, x: 0)
        return (w, made(NSTableView(frame: .zero), target, in: w, x: 150), target)
    }

    /// The older method: written to the drag pasteboard before the drag,
    /// which the drop then reads; its image from `dragImageForRows`.
    @Test func theOlderWayWritesTheRowsAndTheTableAsksForTheImage() {
        let source = Legacy()
        let from = Spying(frame: .zero)
        let picture = NSImage(size: NSSize(width: 30, height: 12))
        from.image = picture
        let (w, to, target) = setup(from, source)
        defer { _Drag.current?.end([]) }
        from.selectRowIndexes(IndexSet([0, 2]), byExtendingSelection: false)
        send(.leftMouseDown, at(from, 45), in: w)
        send(.leftMouseDragged, at(from, 60), in: w)
        turn()
        #expect(source.written == [IndexSet([0, 2])] && from.imageRows == [IndexSet([0, 2])])
        #expect(_Drag.current?.draggedImage === picture)
        #expect(NSPasteboard(name: .drag).string(forType: .string) == "a+c", "kept for the drag")
        send(.leftMouseDragged, at(to, 27), in: w)
        send(.leftMouseUp, at(to, 27), in: w)
        #expect(target.accepted == ["a+c"])
    }

    @Test func theOlderWayIsRefusedByItsDataSourceAndBeforeItIsAsked() {
        let source = Legacy()
        source.refuses = true
        let from = Spying(frame: .zero)
        let (w, _, _) = setup(from, source)
        defer { _Drag.current?.end([]) }
        send(.leftMouseDown, at(from, 9), in: w)
        send(.leftMouseDragged, at(from, 40), in: w)
        turn()
        #expect(_Drag.current == nil && source.written == [IndexSet(integer: 0)], "refused: it selects instead")
        #expect(from.selectedRowIndexes.count == 1, "the press goes on as a selecting one")
        send(.leftMouseUp, at(from, 40), in: w)
        // A drag under way: nothing is written to the pasteboard it holds.
        source.refuses = false
        source.written = []
        _ = _Drag.begin(items: [], source: from, at: .zero, from: nil)
        #expect(!from._beginDragging(from: 0, event: mouse(.leftMouseDragged, at(from, 9), in: w), at: .zero))
        #expect(source.written.isEmpty)
    }

    /// Apple's page: with the newer method implemented, the older isn't
    /// called.
    @Test func theOlderWayIsNotCalledWhereTheNewerIsImplemented() {
        let source = Both()
        let from = Spying(frame: .zero)
        let (w, _, _) = setup(from, source)
        defer { _Drag.current?.end([]) }
        send(.leftMouseDown, at(from, 9), in: w)
        send(.leftMouseDragged, at(from, 40), in: w)
        turn()
        #expect(_Drag.current == nil && source.olderCalls == 0)
    }

    /// An outline's older way is by items, which the rows' are.
    @Test func anOutlineHasTheOlderWayToo() {
        let tree = OldTree()
        let outline = NSOutlineView(frame: .zero)
        let (w, _, _) = setup(NSTableView(frame: .zero), Legacy())
        defer { _Drag.current?.end([]) }
        let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        c.width = 97
        outline.addTableColumn(c)
        outline.headerView = nil
        outline.dataSource = tree
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 100, width: 100, height: 100))
        scroll.documentView = outline
        w.contentView!.addSubview(scroll)
        held += [outline, tree, scroll]
        send(.leftMouseDown, outline.convert(NSPoint(x: 20, y: 27), to: nil), in: w)
        send(.leftMouseDragged, outline.convert(NSPoint(x: 20, y: 45), to: nil), in: w)
        turn()
        #expect(tree.written == [["y"]] && _Drag.current != nil)
        #expect(NSPasteboard(name: .drag).string(forType: .string) == "y")
    }

    @Test func canDragRowsMayRefuseADragAndIsToldTheRowsAndThePress() {
        let source = Legacy()
        let from = Spying(frame: .zero)
        let (w, _, _) = setup(from, source)
        defer { _Drag.current?.end([]) }
        from.refuse = true
        send(.leftMouseDown, at(from, 27), in: w)
        send(.leftMouseDragged, at(from, 40), in: w)
        turn()
        #expect(_Drag.current == nil && source.written.isEmpty)
        #expect(from.asked.count == 1 && from.asked[0].0 == IndexSet(integer: 1)
                && from.asked[0].1 == NSPoint(x: 20, y: 27))
        send(.leftMouseUp, at(from, 40), in: w)
        from.refuse = false
        send(.leftMouseDown, at(from, 27), in: w)
        send(.leftMouseDragged, at(from, 45), in: w)
        turn()
        #expect(_Drag.current != nil && source.written == [IndexSet(integer: 1)])
    }

    /// Without a subclass's image, the older way's is made of the cells.
    /// Thousands of rows selected: the image is of what shows, within what an
    /// image can be, and the data source is not asked for the rest.
    @Test func aVeryTallSelectionMakesALimitedImage() {
        let source = Legacy()
        source.rows = (0..<5000).map { "row \($0)" }
        let from = Spying(frame: .zero)
        let (w, _, _) = setup(from, source)
        defer { _Drag.current?.end([]) }
        from.allowsMultipleSelection = true
        from.selectAll(nil)
        var offset = NSPoint.zero
        let all = IndexSet(integersIn: 0..<5000)
        let image = from.dragImageForRows(with: all, tableColumns: from.tableColumns,
                                          event: mouse(.leftMouseDragged, .zero, in: w), offset: &offset)
        #expect(image.size.height <= 4096 && image.size.height >= 18 && image.size.width <= 4096)
        // And a whole drag of it by the older way goes ahead.
        send(.leftMouseDown, at(from, 27), in: w)
        send(.leftMouseDragged, at(from, 45), in: w)
        turn()
        #expect(_Drag.current != nil && source.written.first?.count == 5000)
    }

    @Test func theDefaultImageIsMadeOfTheRowsCells() {
        let source = Legacy()
        let from = Spying(frame: .zero)
        _ = setup(from, source)
        let w = from.window!
        var offset = NSPoint.zero
        let image = from.dragImageForRows(with: IndexSet([0, 1]), tableColumns: from.tableColumns,
                                          event: mouse(.leftMouseDragged, .zero, in: w), offset: &offset)
        // Two rows of 18 (16 and the spacing).
        #expect(image.size.height == 36 && image.size.width >= 90 && offset == .zero)
    }
}

// MARK: - The rest

@MainActor @Suite(.serialized) struct ImageAlignmentAndSizeTests {
    @Test func aPictureGoesWhereItsAlignmentSays() {
        let view = NSImageView(frame: NSRect(x: 0, y: 0, width: 100, height: 40))
        view.image = NSImage(size: NSSize(width: 20, height: 10))
        #expect(view.imageAlignment == .alignCenter)
        let at: [(NSImageAlignment, CGFloat, CGFloat)] = [
            (.alignCenter, 40, 15), (.alignTopLeft, 0, 0), (.alignTop, 40, 0), (.alignTopRight, 80, 0),
            (.alignLeft, 0, 15), (.alignRight, 80, 15), (.alignBottomLeft, 0, 30), (.alignBottom, 40, 30),
            (.alignBottomRight, 80, 30),
        ]
        for (alignment, x, y) in at {
            view.imageAlignment = alignment
            #expect(view._imageRect == NSRect(x: x, y: y, width: 20, height: 10), "\(alignment.rawValue)")
        }
    }

    @Test func theSearchCellHoldsTheTwoFlagsTheFieldCoversFor() {
        let field = NSSearchField(frame: NSRect(x: 0, y: 0, width: 100, height: 20))
        let cell = field.cell as? NSSearchFieldCell
        #expect(cell?.sendsWholeSearchString == false && cell?.sendsSearchStringImmediately == false)
        field.sendsWholeSearchString = true
        field.sendsSearchStringImmediately = true
        #expect(cell?.sendsWholeSearchString == true && cell?.sendsSearchStringImmediately == true)
        cell?.sendsWholeSearchString = false
        #expect(field.sendsWholeSearchString == false && field.sendsSearchStringImmediately == true)
    }

    /// Custom rows are `rowHeight`'s; the others a size of the system's,
    /// whatever `rowHeight` says. The cell views are told.
    @Test func theRowSizeStyleSaysHowTallTheRowsAre() {
        let source = Legacy()
        let table = NSTableView(frame: .zero)
        let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        c.width = 97
        table.addTableColumn(c)
        table.dataSource = source
        held += [table, source]
        #expect(table.rowSizeStyle == .custom && table.effectiveRowSizeStyle == .custom)
        #expect(table.rect(ofRow: 1) == NSRect(x: 0, y: 18, width: table.bounds.width, height: 18))
        table.rowHeight = 20
        #expect(table.rect(ofRow: 1).minY == 22)
        table.rowSizeStyle = .small
        #expect(table.rect(ofRow: 1).minY == 22, "small is 20 here too, by chance")
        table.rowSizeStyle = .large
        #expect(table.rect(ofRow: 1).minY == 34)
        table.rowHeight = 50
        #expect(table.rect(ofRow: 1).minY == 34, "rowHeight is for custom rows")
        table.rowSizeStyle = .default
        #expect(table.effectiveRowSizeStyle == .medium && table.rect(ofRow: 1).minY == 27)
        table.rowSizeStyle = .custom
        #expect(table.rect(ofRow: 1).minY == 52)
    }

    @Test func aCellViewIsToldTheEffectiveRowSizeStyle() {
        final class Delegate: NSTableViewDelegate {
            func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
                NSTableCellView(frame: .zero)
            }
        }
        _ = freshApp()
        let source = Legacy()
        let delegate = Delegate()
        let table = NSTableView(frame: .zero)
        let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        c.width = 97
        table.addTableColumn(c)
        table.delegate = delegate
        table.dataSource = source
        let w = window()
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 100, height: 100))
        scroll.documentView = table
        w.contentView!.addSubview(scroll)
        held += [table, source, delegate, scroll, w]
        table.rowSizeStyle = .default
        table.reloadData()
        #expect((table.view(atColumn: 0, row: 0, makeIfNecessary: false) as? NSTableCellView)?.rowSizeStyle == .medium)
        #expect(NSTableCellView(frame: .zero).rowSizeStyle == .custom)
    }

    /// The pictures come out the right way up, where the alignment puts them
    /// (the cell view is y up, the image view y down), and the label has
    /// ink, upright.
    @Test func theDragImageIsMadeOfPicturesTheRightWayUp() throws {
        let cell = NSTableCellView(frame: NSRect(x: 0, y: 0, width: 24, height: 16))
        let view = NSImageView(frame: NSRect(x: 0, y: 0, width: 8, height: 16))
        view.image = try #require(NSImage(data: quartersPNG()))
        view.imageAlignment = .alignTopLeft
        cell.addSubview(view)
        cell.imageView = view
        let text = NSTextField(labelWithString: "T")
        text.frame = NSRect(x: 8, y: 0, width: 16, height: 16)
        cell.addSubview(text)
        cell.textField = text
        let parts = cell.draggingImageComponents
        #expect(parts[0].frame == NSRect(x: 0, y: 8, width: 8, height: 8), "top left of a tall view, y up")
        let item = NSDraggingItem(pasteboardWriter: "x" as NSString)
        item.setDraggingFrame(cell.bounds, contents: nil)
        item.imageComponentsProvider = { cell.draggingImageComponents }
        let picture = try #require(item._image?.rasterized())
        // The quarters' top left is red and their bottom left blue, and the
        // picture stands in the top half.
        #expect(picture.at(1, 14).isNear(.red) && picture.at(1, 9).isNear(.blue))
        #expect(picture.at(1, 2).a == 0, "nothing in the bottom half there")
        // The "T" has more ink in its top half than in its bottom.
        var top = 0, bottom = 0
        for y in 0..<16 { for x in 8..<24 where picture.at(x, y).a > 0 { if y >= 8 { top += 1 } else { bottom += 1 } } }
        #expect(top > 0 && top > bottom, "top \(top) bottom \(bottom)")
    }

    /// Apple's page: up to two, one for the image view and one for the text
    /// field (unless one is nil), where they stand in the cell view; a
    /// subclass may give its own.
    @Test func aCellViewGivesItsPictureAndItsTextForADrag() {
        let cell = NSTableCellView(frame: NSRect(x: 0, y: 0, width: 100, height: 18))
        #expect(cell.draggingImageComponents.isEmpty)
        let pictureView = NSImageView(frame: NSRect(x: 2, y: 1, width: 16, height: 16))
        pictureView.image = NSImage(size: NSSize(width: 16, height: 16))
        let text = NSTextField(labelWithString: "name")
        text.frame = NSRect(x: 20, y: 1, width: 70, height: 16)
        cell.addSubview(pictureView)
        cell.addSubview(text)
        cell.imageView = pictureView
        #expect(cell.draggingImageComponents.map(\.key) == [.icon], "no text field yet")
        cell.textField = text
        let parts = cell.draggingImageComponents
        #expect(parts.map(\.key) == [.icon, .label])
        #expect(parts[0].frame == NSRect(x: 2, y: 1, width: 16, height: 16) && parts[0].contents is NSImage)
        #expect(parts[1].frame == text.frame && (parts[1].contents as? NSImage)?.size == text.bounds.size)
        text.stringValue = ""
        #expect(cell.draggingImageComponents.map(\.key) == [.icon], "no text, no label")
        // A dragging item's image is made of its components.
        let item = NSDraggingItem(pasteboardWriter: "x" as NSString)
        item.setDraggingFrame(NSRect(x: 0, y: 0, width: 100, height: 18), contents: nil)
        #expect(item.imageComponents == nil && item._image == nil)
        item.imageComponentsProvider = { cell.draggingImageComponents }
        #expect(item.imageComponents?.count == 1 && item._image?.size == NSSize(width: 100, height: 18))
    }
}
