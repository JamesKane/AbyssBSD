// SPDX-License-Identifier: BSD-2-Clause
//
// NSTableView and NSOutlineView (PHASE4 S5.3).

import Testing
@_spi(Otorongo) @testable import AppKit

@MainActor
private class Names: NSTableViewDataSource {
    var rows: [String]
    var asked: Set<Int> = []
    var sorts = 0

    init(_ rows: [String]) { self.rows = rows }
    convenience init(count: Int) { self.init((0..<count).map { "row \($0)" }) }

    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }
    func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        asked.insert(row)
        return rows[row]
    }
    func tableView(_ tableView: NSTableView, sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor]) { sorts += 1 }
}

@MainActor
private class Watcher: NSTableViewDelegate {
    var changes = 0
    var refused: Set<Int> = []
    var frozen = false
    var clicked: [String] = []
    var makesViews = false
    var viewsAsked: [Int] = []
    var viewsMade = 0

    func tableViewSelectionDidChange(_ notification: Notification) { changes += 1 }
    func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool { !refused.contains(row) }
    func selectionShouldChange(in tableView: NSTableView) -> Bool { !frozen }
    func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {
        clicked.append(tableColumn.identifier.rawValue)
    }
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard makesViews, tableColumn?.identifier.rawValue == "name" else { return nil }
        viewsAsked.append(row)
        let id = NSUserInterfaceItemIdentifier("label")
        if let reused = tableView.makeView(withIdentifier: id, owner: self) { return reused }
        viewsMade += 1
        let view = NSTextField(labelWithString: "x")
        view.identifier = id
        return view
    }
}

@Responder
private class ClickTarget: NSObject {
    var log: [String] = []
    @IBAction func single(_ sender: Any?) {
        let t = sender as! NSTableView
        log.append("single \(t.clickedRow) \(t.clickedColumn)")
    }
    @IBAction func double(_ sender: Any?) {
        let t = sender as! NSTableView
        log.append("double \(t.clickedRow) \(t.clickedColumn)")
    }
}

private struct File { var name: String }

@MainActor private func column(_ id: String, _ width: CGFloat, sortBy key: PartialKeyPath<File>? = nil) -> NSTableColumn {
    let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(id))
    c.title = id.capitalized
    c.width = width
    if key != nil { c.sortDescriptorPrototype = NSSortDescriptor(keyPath: \File.name, ascending: true) }
    return c
}

/// What the tests hold: a window never ordered front is freed otherwise.
@MainActor private var held: [AnyObject] = []

/// `table` in a 200 x 117 scroll view (100 below the header) in a window.
@MainActor
@discardableResult
private func scrolled(_ table: NSTableView, horizontal: Bool = false) -> (NSWindow, NSScrollView) {
    _ = freshApp()
    let w = window()
    let scroll = NSScrollView(frame: NSRect(x: 10, y: 10, width: 200, height: 117))
    scroll.hasVerticalScroller = true
    scroll.hasHorizontalScroller = horizontal
    scroll.autohidesScrollers = true
    scroll.documentView = table
    w.contentView?.addSubview(scroll)
    held += [w, table]
    return (w, scroll)
}

/// A table of 100-point columns' worth of names.
@MainActor
private func table(_ source: Names, _ delegate: Watcher? = nil) -> NSTableView {
    let t = NSTableView(frame: .zero)
    t.addTableColumn(column("name", 117))
    t.addTableColumn(column("date", 57))
    t.delegate = delegate
    t.dataSource = source
    held.append(source)
    if let delegate { held.append(delegate) }
    return t
}

/// A click on a point of `view`, with the flags and click count of the press.
@MainActor
private func press(_ view: NSView, _ p: NSPoint, _ flags: NSEvent.ModifierFlags = [], clicks: Int = 1) {
    let w = view.window!, at = view.convert(p, to: nil)
    for type: NSEvent.EventType in [.leftMouseDown, .leftMouseUp] {
        let e = NSEvent.mouseEvent(with: type, location: at, modifierFlags: flags, timestamp: 0,
                                   windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: clicks,
                                   pressure: 1)!
        if type == .leftMouseDown { view.mouseDown(with: e) } else { view.mouseUp(with: e) }
    }
}

/// The middle of `row` (the default pitch is 18).
private func middle(_ row: Int, x: CGFloat = 50) -> NSPoint { NSPoint(x: x, y: CGFloat(row) * 18 + 9) }

@MainActor
private func type(_ view: NSView, _ code: Int, _ flags: NSEvent.ModifierFlags = []) {
    view.keyDown(with: key(String(UnicodeScalar(code)!), flags, in: view.window!))
}

@MainActor @Suite(.serialized) struct TableTests {
    @Test func rowsAndColumnsAreWhereTheirNumbersSay() {
        let source = Names(count: 3)
        let t = table(source)
        #expect(t.numberOfRows == 3 && t.numberOfColumns == 2)
        #expect(t.rect(ofColumn: 1) == NSRect(x: 120, y: 0, width: 60, height: t.bounds.height))
        #expect(t.rect(ofRow: 2).minY == 36 && t.rect(ofRow: 2).height == 18)
        #expect(t.rect(ofRow: 3) == .zero && t.rect(ofRow: -1) == .zero)
        #expect(t.frameOfCell(atColumn: 1, row: 1) == NSRect(x: 121.5, y: 19, width: 57, height: 16))
        #expect(t.row(at: NSPoint(x: 5, y: 17)) == 0 && t.row(at: NSPoint(x: 5, y: 18)) == 1)
        #expect(t.row(at: NSPoint(x: 5, y: 54)) == -1 && t.row(at: NSPoint(x: 5, y: -1)) == -1)
        #expect(t.column(at: NSPoint(x: 119, y: 0)) == 0 && t.column(at: NSPoint(x: 120, y: 0)) == 1)
        #expect(t.column(withIdentifier: NSUserInterfaceItemIdentifier("date")) == 1)
        #expect(t.column(withIdentifier: NSUserInterfaceItemIdentifier("none")) == -1)
        t.tableColumns[0].isHidden = true
        #expect(t.rect(ofColumn: 1).minX == 0 && t.column(at: NSPoint(x: 5, y: 0)) == 1)
        let c = t.tableColumns[1]
        c.minWidth = 40
        c.maxWidth = 90
        c.width = 500
        #expect(c.width == 90)
        c.width = 1
        #expect(c.width == 40)
    }

    @Test func aScrollViewHasTheHeaderAboveAndScrollbarsOnlyForRowsThatDoNotFit() {
        let source = Names(count: 3)
        let t = table(source)
        let (_, scroll) = scrolled(t, horizontal: true)
        // Three rows fit: no scrollers, and the table fills the clip view.
        #expect(scroll.contentView.frame == NSRect(x: 0, y: 17, width: 200, height: 100))
        #expect(t.frame.size == NSSize(width: 200, height: 100))
        #expect(scroll.verticalScroller!.isHidden && scroll.horizontalScroller!.isHidden)
        source.rows = (0..<40).map(String.init)
        t.reloadData()
        #expect(!scroll.verticalScroller!.isHidden && scroll.horizontalScroller!.isHidden)
        #expect(scroll.contentView.frame == NSRect(x: 0, y: 17, width: 185, height: 100))
        #expect(scroll.verticalScroller!.frame == NSRect(x: 185, y: 17, width: 15, height: 100))
        #expect(t.frame.size == NSSize(width: 185, height: 721))
        let header = t.headerView!, strip = header.superview!
        #expect(strip.frame == NSRect(x: 0, y: 0, width: 185, height: 17))
        #expect(t.cornerView?.frame == NSRect(x: 185, y: 0, width: 15, height: 17))
        // With no corner view the header goes on over the scroller.
        t.cornerView = nil
        #expect(strip.frame.width == 200)
        // The header follows the table sideways, not down.
        t.tableColumns[0].width = 300
        #expect(!scroll.horizontalScroller!.isHidden)
        scroll.contentView.scroll(to: NSPoint(x: 50, y: 36))
        #expect(strip.bounds.origin == NSPoint(x: 50, y: 0))
        #expect(header.headerRect(ofColumn: 1) == NSRect(x: 303, y: 0, width: 60, height: 17))
        #expect(header.column(at: NSPoint(x: 310, y: 5)) == 1)
        t.headerView = nil
        #expect(strip.superview == nil && scroll.contentView.frame.minY == 0)
        t.headerView = header
        #expect(scroll.contentView.frame.minY == 17)
        scroll.documentView = NSView(frame: NSRect(x: 0, y: 0, width: 10, height: 10))
        #expect(scroll.contentView.frame.minY == 0)
    }

    @Test func onlyTheRowsThatShowAreAskedForAndHaveViews() {
        let source = Names(count: 10_000)
        let watcher = Watcher()
        watcher.makesViews = true
        let t = table(source, watcher)
        #expect(watcher.viewsAsked.isEmpty, "nowhere yet, so nothing shows")
        let (w, scroll) = scrolled(t)
        #expect(t._realizedRows == Array(0..<6))
        w.orderFront(nil)
        w.display()
        #expect(source.asked == Set(0..<6), "values for the drawn column only")
        #expect(t.subviews.count == 6)
        let first = t.view(atColumn: 0, row: 0, makeIfNecessary: false)!
        #expect(t.row(for: first) == 0 && t.column(for: first) == 0)
        #expect(first.frame == t.frameOfCell(atColumn: 0, row: 0))
        source.asked = []
        watcher.viewsAsked = []
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 1800))
        #expect(t._realizedRows == Array(100..<106))
        #expect(watcher.viewsAsked == Array(100..<106))
        #expect(t.subviews.count == 6 && watcher.viewsMade == 6, "the views that went are given back")
        w.display()
        #expect(source.asked == Set(100..<106))
        watcher.viewsAsked = []
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 1818))
        #expect(watcher.viewsAsked == [106], "a row that stays isn't asked again")
        #expect(t.view(atColumn: 0, row: 5000, makeIfNecessary: false) == nil)
        #expect(t.view(atColumn: 0, row: 5000, makeIfNecessary: true) != nil)
    }

    @Test func aPressInACellViewSelectsItsRow() {
        let source = Names(count: 5)
        let watcher = Watcher()
        watcher.makesViews = true
        let t = table(source, watcher)
        let (w, _) = scrolled(t)
        w.makeKeyAndOrderFront(nil)
        click(t.convert(NSPoint(x: 5, y: 27), to: nil), in: w)
        #expect(t.selectedRow == 1 && w.firstResponder === t)
    }

    /// The press goes to the text in a cell view; what follows it must
    /// reach the table too (Fable's table review, A1).
    @Test func aClickOnTextInACellViewSendsTheActions() {
        let source = Names(count: 5)
        let watcher = Watcher()
        watcher.makesViews = true
        let t = table(source, watcher)
        let (w, _) = scrolled(t)
        w.makeKeyAndOrderFront(nil)
        let target = ClickTarget()
        t.target = target
        t.action = "single:"
        t.doubleAction = "double:"
        let text = t.view(atColumn: 0, row: 1, makeIfNecessary: false)!
        let at = text.convert(NSPoint(x: 3, y: text.bounds.midY), to: nil)
        #expect(w.contentView?.hitTest(at) === text)
        click(at, in: w)
        click(at, in: w, clickCount: 2)
        #expect(target.log == ["single 1 0", "double 1 0"])
        // And a drag from it moves the selection.
        let below = NSPoint(x: at.x, y: at.y - 36)
        NSApp.sendEvent(mouse(.leftMouseDown, at, in: w))
        NSApp.sendEvent(mouse(.leftMouseDragged, below, in: w))
        #expect(t.selectedRow == 3)
        NSApp.sendEvent(mouse(.leftMouseUp, below, in: w))
    }

    @Test func aHiddenColumnTakesItsCellViewsWithIt() {
        let source = Names(count: 3)
        let watcher = Watcher()
        watcher.makesViews = true
        let t = table(source, watcher)
        scrolled(t)
        #expect(t.subviews.count == 3)
        t.tableColumns[0].isHidden = true
        #expect(t.subviews.isEmpty)
        t.tableColumns[0].isHidden = false
        #expect(t.subviews.count == 3)
    }

    @Test func aRowThatHasGoneByTheReleaseIsNotTheClickedOne() {
        let source = Names(count: 5)
        let t = table(source)
        scrolled(t)
        let target = ClickTarget()
        t.target = target
        t.action = "single:"
        let w = t.window!, at = t.convert(middle(4), to: nil)
        func event(_ type: NSEvent.EventType) -> NSEvent {
            NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: 0,
                               windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        }
        t.mouseDown(with: event(.leftMouseDown))
        source.rows = ["one"]
        t.reloadData()
        t.mouseUp(with: event(.leftMouseUp))
        #expect(target.log == ["single -1 0"])
    }

    @Test func pointsAndRectanglesFarOutsideHaveNoRows() {
        let t = table(Names(count: 3))
        scrolled(t)
        #expect(t.rows(in: .infinite) == NSRange(location: 0, length: 3))
        #expect(t.rows(in: .null).length == 0)
        #expect(t.rows(in: NSRect(x: 0, y: 1e300, width: 10, height: 10)).length == 0)
        #expect(t.rows(in: NSRect(x: 0, y: -1e300, width: 10, height: 10)).length == 0)
        #expect(t.row(at: NSPoint(x: 5, y: 1e300)) == -1)
        #expect(t.row(at: NSPoint(x: 5, y: CGFloat.nan)) == -1)
        #expect(t.row(at: NSPoint(x: 5, y: CGFloat.infinity)) == -1)
    }

    @Test func theMouseSelectsAndSendsTheActions() {
        let source = Names(count: 5)
        let watcher = Watcher()
        let t = table(source, watcher)
        scrolled(t)
        let target = ClickTarget()
        t.target = target
        t.action = "single:"
        t.doubleAction = "double:"
        press(t, middle(1))
        #expect(t.selectedRowIndexes == [1] && t.selectedRow == 1 && watcher.changes == 1)
        press(t, middle(1, x: 150), clicks: 2)
        #expect(target.log == ["single 1 0", "double 1 1"] && watcher.changes == 1)
        #expect(t.clickedRow == -1 && t.clickedColumn == -1, "only while the action is sent")
        // One row only: Command changes which, or takes it away.
        press(t, middle(3), .command)
        #expect(t.selectedRowIndexes == [3])
        press(t, middle(3), .command)
        #expect(t.selectedRowIndexes.isEmpty && t.selectedRow == -1)
        // Below the rows.
        press(t, middle(2))
        press(t, NSPoint(x: 50, y: 95))
        #expect(t.selectedRowIndexes.isEmpty && target.log.last == "single -1 0")
        t.allowsEmptySelection = false
        press(t, middle(2))
        press(t, NSPoint(x: 50, y: 95))
        press(t, middle(2), .command)
        #expect(t.selectedRowIndexes == [2])
    }

    @Test func severalRowsAreSelectedWithCommandAndShift() {
        let source = Names(count: 6)
        let t = table(source)
        scrolled(t)
        t.allowsMultipleSelection = true
        press(t, middle(1))
        press(t, middle(3), .shift)
        #expect(t.selectedRowIndexes == [1, 2, 3] && t.selectedRow == 3)
        press(t, middle(0), .shift)
        #expect(t.selectedRowIndexes == [0, 1], "from the same anchor")
        press(t, middle(4), .command)
        #expect(t.selectedRowIndexes == [0, 1, 4])
        press(t, middle(1), .command)
        #expect(t.selectedRowIndexes == [0, 4])
        press(t, middle(2))
        #expect(t.selectedRowIndexes == [2])
        t.selectAll(nil)
        #expect(t.numberOfSelectedRows == 6)
        t.deselectAll(nil)
        #expect(t.numberOfSelectedRows == 0)
    }

    @Test func theDelegateRefusesWhatTheUserAsksButNotWhatTheProgramDoes() {
        let source = Names(count: 4)
        let watcher = Watcher()
        watcher.refused = [1]
        let t = table(source, watcher)
        scrolled(t)
        press(t, middle(0))
        press(t, middle(1))
        #expect(t.selectedRowIndexes == [0])
        type(t, NSDownArrowFunctionKey)
        #expect(t.selectedRow == 2, "the arrows pass over it")
        watcher.frozen = true
        press(t, middle(3))
        #expect(t.selectedRow == 2)
        t.selectRowIndexes([1, 9], byExtendingSelection: false)
        #expect(t.selectedRowIndexes == [1] && t.isRowSelected(1))
        t.selectRowIndexes([3], byExtendingSelection: true)
        #expect(t.selectedRowIndexes == [1, 3])
        t.deselectRow(3)
        #expect(t.selectedRowIndexes == [1] && t.selectedRow == 1)
    }

    @Test func theArrowsMoveTheSelectionAndScrollToIt() {
        let source = Names(count: 40)
        let t = table(source)
        let (_, scroll) = scrolled(t)
        t.allowsMultipleSelection = true
        type(t, NSDownArrowFunctionKey)
        #expect(t.selectedRow == 0)
        type(t, NSUpArrowFunctionKey)
        #expect(t.selectedRow == 0)
        for _ in 0..<9 { type(t, NSDownArrowFunctionKey) }
        #expect(t.selectedRow == 9)
        #expect(scroll.contentView.bounds.minY == 80, "row 9 ends at the bottom")
        type(t, NSDownArrowFunctionKey, .shift)
        type(t, NSDownArrowFunctionKey, .shift)
        #expect(t.selectedRowIndexes == [9, 10, 11])
        type(t, NSUpArrowFunctionKey, .shift)
        #expect(t.selectedRowIndexes == [9, 10])
        t.scrollRowToVisible(0)
        #expect(scroll.contentView.bounds.minY == 0)
    }

    @Test func reloadingKeepsTheSelectedRowsThatAreStillThere() {
        let source = Names(count: 6)
        let watcher = Watcher()
        let t = table(source, watcher)
        scrolled(t)
        t.selectRowIndexes([1, 5], byExtendingSelection: false)
        watcher.changes = 0
        source.rows = ["a", "b", "c"]
        t.reloadData()
        #expect(t.numberOfRows == 3 && t.selectedRowIndexes == [1] && watcher.changes == 1)
        t.reloadData()
        #expect(watcher.changes == 1)
    }

    @Test func aHeaderClickSortsAndASecondReverses() {
        let source = Names(count: 3)
        let watcher = Watcher()
        let t = NSTableView(frame: .zero)
        t.addTableColumn(column("name", 117, sortBy: \File.name))
        t.addTableColumn(column("date", 57))
        t.delegate = watcher
        t.dataSource = source
        scrolled(t)
        held += [source, watcher]
        let header = t.headerView!
        press(header, NSPoint(x: 20, y: 8))
        #expect(t.sortDescriptors.map(\.ascending) == [true] && source.sorts == 1)
        #expect(t._sortedColumn === t.tableColumns[0] && t._sortAscending(t.tableColumns[0]) == true)
        press(header, NSPoint(x: 20, y: 8))
        #expect(t.sortDescriptors.map(\.ascending) == [false] && source.sorts == 2)
        press(header, NSPoint(x: 150, y: 8))
        #expect(source.sorts == 2 && watcher.clicked == ["name", "name", "date"])
        t.highlightedTableColumn = t.tableColumns[1]
        #expect(t._sortedColumn === t.tableColumns[1])
    }

    @Test func aClickThroughTheWindowFindsTheColumnAfterASidewaysScroll() {
        let source = Names(count: 3)
        let watcher = Watcher()
        let t = table(source, watcher)
        t.tableColumns[0].width = 300
        let (w, scroll) = scrolled(t, horizontal: true)
        w.makeKeyAndOrderFront(nil)
        scroll.contentView.scroll(to: NSPoint(x: 170, y: 0))
        // 140 along the scroll view is 310 along the table: the second column.
        click(scroll.convert(NSPoint(x: 140, y: 8), to: nil), in: w)
        #expect(watcher.clicked == ["date"])
        click(scroll.convert(NSPoint(x: 120, y: 8), to: nil), in: w)
        #expect(watcher.clicked == ["date", "name"])
        #expect(t.headerView?.tableView === t && t.tableColumns[0].headerCell.alignment == .center)
    }

    @Test func theRowsAndHeaderDrawJaguarsList() {
        let source = Names(["", "", ""])
        let t = NSTableView(frame: .zero)
        t.addTableColumn(column("name", 117, sortBy: \File.name))
        t.addTableColumn(column("date", 57))
        t.dataSource = source
        let (w, _) = scrolled(t)
        t.selectRowIndexes([1], byExtendingSelection: false)
        t.sortDescriptors = [t.tableColumns[0].sortDescriptorPrototype!]
        func picture() -> (Int, Int) -> Pixel {
            let image = drawn(300, 200) { w.contentView!._draw(in: $0) }
            // From the scroll view's top left: header 0...16, rows below.
            return { image.at(10 + $0, 126 - $1) }
        }
        var at = picture()
        #expect(at(20, 8) == Pixel(r: 0x68, g: 0xa9, b: 0xea, a: 255), "the sorted column's blue")
        #expect(at(124, 8) == Pixel(r: 0xea, g: 0xea, b: 0xea, a: 255))
        #expect(at(179, 8) == Pixel(r: 0xba, g: 0xba, b: 0xba, a: 255), "the divider")
        #expect(at(100, 25) == .white)
        let grey = Pixel(r: 0xd4, g: 0xd4, b: 0xd4, a: 255)
        #expect(at(100, 35) == .white && at(100, 36) == grey && at(100, 53) == grey && at(100, 54) == .white,
                "unfocused, a pixel below the row's rectangle")
        // display-1: the first row's selection is 19 points from the top.
        t.selectRowIndexes([0], byExtendingSelection: false)
        at = picture()
        #expect(at(100, 17) == grey && at(100, 35) == grey && at(100, 36) == .white)
        t.selectRowIndexes([1], byExtendingSelection: false)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(t)
        at = picture()
        #expect(at(100, 40) == Pixel(r: 0x38, g: 0x75, b: 0xd7, a: 255))
    }
}

// MARK: - Outlines

/// A tree of paths: the children of a path, by path.
@MainActor
private class Tree: NSOutlineViewDataSource {
    var tree: [String: [String]]
    var asked: [String] = []

    init(_ tree: [String: [String]]) { self.tree = tree }

    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        asked.append(item as? String ?? "")
        return tree[item as? String ?? ""]?.count ?? 0
    }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        tree[item as? String ?? ""]![index]
    }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        tree[item as! String] != nil
    }
    func outlineView(_ outlineView: NSOutlineView, objectValueFor tableColumn: NSTableColumn?, byItem item: Any?) -> Any? {
        item
    }
}

@MainActor
private class Follower: NSOutlineViewDelegate {
    var log: [String] = []
    var refused: Set<String> = []
    var willExpand: (() -> Void)?
    func outlineViewItemWillExpand(_ notification: Notification) { willExpand?() }
    func outlineView(_ outlineView: NSOutlineView, shouldExpandItem item: Any) -> Bool {
        !refused.contains(item as! String)
    }
    func outlineViewItemDidExpand(_ notification: Notification) {
        log.append("expanded \(notification.userInfo!["NSObject"]!)")
    }
    func outlineViewItemDidCollapse(_ notification: Notification) {
        log.append("collapsed \(notification.userInfo!["NSObject"]!)")
    }
    func outlineViewSelectionDidChange(_ notification: Notification) { log.append("selection") }
    func tableViewSelectionDidChange(_ notification: Notification) { log.append("a table's") }
}

@MainActor
private func files() -> Tree {
    Tree(["": ["a", "dir", "z"], "dir": ["dir/sub", "dir/x"], "dir/sub": ["dir/sub/y"]])
}

@MainActor
private func outline(_ source: any NSOutlineViewDataSource, _ delegate: Follower? = nil) -> NSOutlineView {
    let o = NSOutlineView(frame: .zero)
    o.addTableColumn(column("name", 117))
    o.delegate = delegate
    o.dataSource = source
    held.append(source)
    if let delegate { held.append(delegate) }
    return o
}

@MainActor private func items(_ o: NSOutlineView) -> [String] {
    (0..<o.numberOfRows).map { o.item(atRow: $0) as! String }
}

/// An item that is not `Hashable`: it is itself.
private final class Plain {
    let name: String
    init(_ name: String) { self.name = name }
}

/// An item equal to another of its name.
private final class Same: NSObject {
    let name: String
    init(_ name: String) { self.name = name }
    override func isEqual(_ object: Any?) -> Bool { (object as? Same)?.name == name }
    override var hash: Int { name.hashValue }
}

/// One expandable item with one child, new objects each time asked when
/// `fresh`.
@MainActor
private class Pair: NSOutlineViewDataSource {
    let make: (String) -> Any
    var kept: [String: Any] = [:]
    var fresh = true
    init(_ make: @escaping (String) -> Any) { self.make = make }
    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int { 1 }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        let name = item == nil ? "top" : "under"
        if !fresh, let old = kept[name] { return old }
        let new = make(name)
        kept[name] = new
        return new
    }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        (item as AnyObject) === (kept["top"] as AnyObject)
    }
}

@MainActor @Suite(.serialized) struct OutlineTests {
    @Test func childrenAreAskedForWhenShownAndRowsFollowExpansion() {
        let source = files(), follower = Follower()
        let o = outline(source, follower)
        scrolled(o)
        #expect(items(o) == ["a", "dir", "z"])
        #expect(source.asked == [""], "nothing under a closed item")
        #expect(o.isExpandable("dir") && !o.isExpandable("a") && !o.isItemExpanded("dir"))
        o.expandItem("a")
        #expect(follower.log.isEmpty)
        o.expandItem("dir")
        #expect(items(o) == ["a", "dir", "dir/sub", "dir/x", "z"])
        #expect(follower.log == ["expanded dir"])
        #expect(o.level(forRow: 1) == 0 && o.level(forRow: 2) == 1 && o.level(forItem: "dir/x") == 1)
        #expect(o.row(forItem: "dir/x") == 3 && o.row(forItem: "none") == -1)
        #expect(o.parent(forItem: "dir/x") as? String == "dir" && o.parent(forItem: "dir") == nil)
        #expect(o.childIndex(forItem: "dir/x") == 1 && o.child(2, ofItem: nil) as? String == "z")
        #expect(o.numberOfChildren(ofItem: "dir") == 2)
        o.expandItem("dir/sub")
        o.collapseItem("dir")
        #expect(items(o) == ["a", "dir", "z"] && o.row(forItem: "dir/sub") == -1)
        o.expandItem("dir")
        #expect(items(o) == ["a", "dir", "dir/sub", "dir/sub/y", "dir/x", "z"], "what was open under it still is")
        o.collapseItem("dir", collapseChildren: true)
        o.expandItem("dir")
        #expect(!o.isItemExpanded("dir/sub"))
        o.collapseItem(nil, collapseChildren: true)
        o.expandItem(nil, expandChildren: true)
        #expect(items(o) == ["a", "dir", "dir/sub", "dir/sub/y", "dir/x", "z"])
    }

    @Test func expansionSurvivesAReloadOfEqualItems() {
        let source = files()
        let o = outline(source)
        scrolled(o)
        o.expandItem("dir")
        source.tree["dir"] = ["dir/new", "dir/sub"]
        o.reloadData()
        #expect(items(o) == ["a", "dir", "dir/new", "dir/sub", "z"])
        source.tree["dir"] = ["dir/sub"]
        o.selectRowIndexes([4], byExtendingSelection: false)
        o.reloadItem("dir", reloadChildren: true)
        #expect(items(o) == ["a", "dir", "dir/sub", "z"])
        #expect(o.item(atRow: o.selectedRow) as? String == "z", "the item stays selected")
        // Collapsed, then asked for again.
        o.collapseItem("dir")
        source.tree["dir"] = ["dir/later"]
        o.expandItem("dir")
        #expect(items(o) == ["a", "dir", "dir/later", "z"])
    }

    @Test func hashableObjectsAreTheirEqualsAndOtherObjectsThemselves() {
        let equal = Pair { Same($0) }
        let o = outline(equal)
        scrolled(o)
        o.expandItem(o.item(atRow: 0))
        // A new, equal object is the same item.
        #expect(o.isItemExpanded(Same("top")) && o.row(forItem: Same("under")) == 1)

        let identical = Pair { Plain($0) }
        identical.fresh = false
        let p = outline(identical)
        scrolled(p)
        p.expandItem(p.item(atRow: 0))
        p.reloadData()
        #expect(p.numberOfRows == 2, "the same object stays expanded")
        #expect(p.row(forItem: Plain("top")) == -1, "another of the name is another item")
        identical.kept = [:]
        p.reloadData()
        #expect(p.numberOfRows == 1, "and so is a new one after a reload")
    }

    @Test func collapsingKeepsTheSelectionOnItsItemsAndDropsTheHidden() {
        let source = files(), follower = Follower()
        let o = outline(source, follower)
        scrolled(o)
        o.allowsMultipleSelection = true
        o.expandItem("dir")
        o.selectRowIndexes([3, 4], byExtendingSelection: false)    // dir/x and z
        follower.log = []
        o.collapseItem("dir")
        #expect(o.selectedRowIndexes == [2] && o.item(atRow: 2) as? String == "z")
        #expect(follower.log == ["selection", "collapsed dir"] || follower.log == ["collapsed dir", "selection"])
        follower.log = []
        o.expandItem("dir")
        #expect(o.selectedRowIndexes == [4] && follower.log == ["expanded dir"], "moved, not changed")
    }

    @Test func theTriangleAndTheArrowsExpandAndCollapse() {
        let source = files(), follower = Follower()
        let o = outline(source, follower)
        scrolled(o)
        #expect(o.outlineTableColumn === o.tableColumns[0] && o.indentationPerLevel == 16)
        #expect(o.frameOfOutlineCell(atRow: 0) == .zero)
        let marker = o.frameOfOutlineCell(atRow: 1)
        #expect(marker == NSRect(x: 9, y: 21, width: 11, height: 11))
        #expect(o.frameOfCell(atColumn: 0, row: 1).minX == 32)
        press(o, NSPoint(x: marker.midX, y: marker.midY))
        #expect(o.isItemExpanded("dir") && o.selectedRowIndexes.isEmpty, "the triangle doesn't select")
        #expect(o.frameOfCell(atColumn: 0, row: 2).minX == 48)
        #expect(o.frameOfOutlineCell(atRow: 2).minX == 25)
        press(o, NSPoint(x: marker.midX, y: marker.midY), .option)
        #expect(!o.isItemExpanded("dir"))
        press(o, NSPoint(x: marker.midX, y: marker.midY), .option)
        #expect(o.isItemExpanded("dir/sub"), "Option takes the children along")
        o.collapseItem("dir", collapseChildren: true)
        press(o, middle(1))
        type(o, NSRightArrowFunctionKey)
        #expect(o.isItemExpanded("dir") && !o.isItemExpanded("dir/sub") && o.selectedRow == 1)
        type(o, NSDownArrowFunctionKey)
        #expect(o.selectedRow == 2)
        type(o, NSUpArrowFunctionKey)
        type(o, NSLeftArrowFunctionKey)
        #expect(!o.isItemExpanded("dir"))
        follower.refused = ["dir"]
        type(o, NSRightArrowFunctionKey)
        #expect(!o.isItemExpanded("dir") && !follower.log.contains("a table's"))
    }

    /// A lazy loader may reload when told an item will expand, part of the
    /// way through expanding a tree (Fable's table review, A2).
    @Test func aReloadWhileATreeExpandsLeavesAWholeOutline() {
        let source = files(), follower = Follower()
        let o = outline(source, follower)
        scrolled(o)
        var reloads = 0
        follower.willExpand = { reloads += 1; o.reloadData() }
        o.expandItem(nil, expandChildren: true)
        #expect(reloads > 0)
        for row in 0..<o.numberOfRows {
            let item = o.item(atRow: row)!
            #expect(o.row(forItem: item) == row)
            #expect((o.parent(forItem: item) == nil) == (o.level(forRow: row) == 0))
        }
        follower.willExpand = nil
        let whole = items(o)
        o.reloadData()
        #expect(items(o) == whole, "what was shown is what a fresh look shows")
    }

    @Test func anItemUnderItselfIsNotExpandedForEver() {
        let o = outline(Tree(["": ["loop"], "loop": ["loop"]]))
        scrolled(o)
        o.expandItem(nil, expandChildren: true)
        #expect(o.numberOfRows == 2)
    }

    @Test func theTriangleIsDrawnBesideTheExpandableRows() {
        let o = outline(files())
        let (w, _) = scrolled(o)
        func ink() -> (Pixel, Pixel) {
            let image = drawn(300, 200) { w.contentView!._draw(in: $0) }
            // In row 1 (from y 35 of the scroll view): closed has ink at the
            // box's left, open across its top.
            let box = o.frameOfOutlineCell(atRow: 1)
            func at(_ x: CGFloat, _ y: CGFloat) -> Pixel { image.at(10 + Int(box.minX + x), 126 - Int(17 + box.minY + y)) }
            return (at(2, 9), at(9, 3))
        }
        let grey = Pixel(r: 0x73, g: 0x73, b: 0x73, a: 255)
        var seen = ink()
        #expect(seen.0.isNear(Pixel(r: 0x84, g: 0x84, b: 0x84, a: 255), within: 40) && seen.1 == .white)
        o.expandItem("dir")
        seen = ink()
        #expect(seen.0 == .white && seen.1.isNear(grey, within: 40))
    }
}
