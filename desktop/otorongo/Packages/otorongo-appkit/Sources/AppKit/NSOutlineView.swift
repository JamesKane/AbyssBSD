// SPDX-License-Identifier: BSD-2-Clause
//
// NSOutlineView (PHASE4 S5.3): a table whose rows are the items of a tree,
// those of an expanded item's children under it. The data source is asked
// for children when an item is first shown expanded, and again after it has
// been collapsed or reloaded. **So only an item that has been asked for can
// be expanded:** `expandItem(_:)` does nothing for one under an item never
// expanded, or collapsed since; expand from the top, or all with
// `expandChildren`.
//
// **What an item is** (PHASE4, the Cocoa review's rule): an item that is
// `Hashable` is its hash value's equal, so an equal one given again is the
// same item, and stays expanded (every `NSObject` is, by `isEqual(_:)`, as
// Apple's page asks); any other object is itself, by identity. A value that
// is neither has nothing to be known by, and traps. An item's hash mustn't
// change while the outline holds it, and each item should be in the tree
// once: a second one equal to another shares its expansion, `row(forItem:)`
// finds the first, and an item under itself isn't expanded. Items that have
// been expanded are held for as long as they stay so, whether or not the
// data source still has them.
//
// A reload from inside a question or a notification of the outline's starts
// the tree afresh; what was being made of the old one is dropped.
//
// **Appearance:** the triangle is `outline.disclosure` (filemanager-3 closed,
// filemanager-4 open). Where it is in the column, and where the cell starts
// beside it, are the Finder's there; `indentationPerLevel`'s 16 is
// **unverified** (the Finder's list indents 24). **Unverified** too: that
// the delegate is asked before every expansion and collapse, that Option
// takes the children along on a click and an arrow, that the arrows right
// and left expand and collapse, and what `reloadData()` keeps of the
// selection (the rows' numbers). So are the notifications' name strings,
// and that `isItemExpanded(nil)` and `isExpandable(nil)` are true.

@_spi(Otorongo) internal import Appearance

/// The child index of a drop on an item itself, not between its children.
public let NSOutlineViewDropOnItemIndex = -1

/// Where an outline view gets its tree. Apple's protocol doesn't refine the
/// table's; this one does, since Swift can't give `NSOutlineView.dataSource`
/// a type of its own. So a table's data source can be given to an outline
/// view here, which shows nothing from it.
public protocol NSOutlineViewDataSource: NSTableViewDataSource {
    @MainActor func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int
    @MainActor func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any
    @MainActor func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool
    @MainActor func outlineView(_ outlineView: NSOutlineView, objectValueFor tableColumn: NSTableColumn?,
                                byItem item: Any?) -> Any?
    @MainActor func outlineView(_ outlineView: NSOutlineView, sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor])
    @MainActor func outlineView(_ outlineView: NSOutlineView, pasteboardWriterForItem item: Any)
        -> (any NSPasteboardWriting)?
    /// The older way, as `tableView(_:writeRowsWith:to:)` is the table's.
    @MainActor func outlineView(_ outlineView: NSOutlineView, writeItems items: [Any], to pasteboard: NSPasteboard)
        -> Bool
    @MainActor func outlineView(_ outlineView: NSOutlineView, draggingSession session: NSDraggingSession,
                                willBeginAt screenPoint: NSPoint, forItems draggedItems: [Any])
    @MainActor func outlineView(_ outlineView: NSOutlineView, draggingSession session: NSDraggingSession,
                                endedAt screenPoint: NSPoint, operation: NSDragOperation)
    @MainActor func outlineView(_ outlineView: NSOutlineView, validateDrop info: any NSDraggingInfo,
                                proposedItem item: Any?, proposedChildIndex index: Int) -> NSDragOperation
    @MainActor func outlineView(_ outlineView: NSOutlineView, acceptDrop info: any NSDraggingInfo, item: Any?,
                                childIndex index: Int) -> Bool
}

@MainActor extension NSOutlineViewDataSource {
    public func outlineView(_ outlineView: NSOutlineView, pasteboardWriterForItem item: Any)
        -> (any NSPasteboardWriting)? {
        outlineView._defaultWriterAsked = true
        return nil
    }
    public func outlineView(_ outlineView: NSOutlineView, writeItems items: [Any], to pasteboard: NSPasteboard)
        -> Bool { false }
    public func outlineView(_ outlineView: NSOutlineView, draggingSession session: NSDraggingSession,
                            willBeginAt screenPoint: NSPoint, forItems draggedItems: [Any]) {}
    public func outlineView(_ outlineView: NSOutlineView, draggingSession session: NSDraggingSession,
                            endedAt screenPoint: NSPoint, operation: NSDragOperation) {}
    public func outlineView(_ outlineView: NSOutlineView, validateDrop info: any NSDraggingInfo,
                            proposedItem item: Any?, proposedChildIndex index: Int) -> NSDragOperation { [] }
    public func outlineView(_ outlineView: NSOutlineView, acceptDrop info: any NSDraggingInfo, item: Any?,
                            childIndex index: Int) -> Bool { false }
    public func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int { 0 }
    public func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        preconditionFailure("a data source with children must give them: outlineView(_:child:ofItem:)")
    }
    public func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool { false }
    public func outlineView(_ outlineView: NSOutlineView, objectValueFor tableColumn: NSTableColumn?,
                            byItem item: Any?) -> Any? { nil }
    public func outlineView(_ outlineView: NSOutlineView,
                            sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor]) {}
}

/// Refines `NSTableViewDelegate` here, as the data source does; an outline
/// view calls only the methods declared in this protocol and the text
/// editing ones.
public protocol NSOutlineViewDelegate: NSTableViewDelegate {
    @MainActor func outlineView(_ outlineView: NSOutlineView, viewFor tableColumn: NSTableColumn?, item: Any) -> NSView?
    @MainActor func outlineView(_ outlineView: NSOutlineView, dataCellFor tableColumn: NSTableColumn?,
                                item: Any) -> NSCell?
    @MainActor func outlineView(_ outlineView: NSOutlineView, willDisplayCell cell: Any,
                                for tableColumn: NSTableColumn?, item: Any)
    @MainActor func outlineView(_ outlineView: NSOutlineView, shouldSelectItem item: Any) -> Bool
    @MainActor func outlineView(_ outlineView: NSOutlineView, shouldExpandItem item: Any) -> Bool
    @MainActor func outlineView(_ outlineView: NSOutlineView, shouldCollapseItem item: Any) -> Bool
    @MainActor func selectionShouldChange(in outlineView: NSOutlineView) -> Bool
    @MainActor func outlineViewSelectionDidChange(_ notification: Notification)
    @MainActor func outlineViewItemWillExpand(_ notification: Notification)
    @MainActor func outlineViewItemDidExpand(_ notification: Notification)
    @MainActor func outlineViewItemWillCollapse(_ notification: Notification)
    @MainActor func outlineViewItemDidCollapse(_ notification: Notification)
    @MainActor func outlineView(_ outlineView: NSOutlineView, mouseDownInHeaderOf tableColumn: NSTableColumn)
    @MainActor func outlineView(_ outlineView: NSOutlineView, didClick tableColumn: NSTableColumn)
}

@MainActor extension NSOutlineViewDelegate {
    public func outlineView(_ outlineView: NSOutlineView, viewFor tableColumn: NSTableColumn?,
                            item: Any) -> NSView? { nil }
    public func outlineView(_ outlineView: NSOutlineView, dataCellFor tableColumn: NSTableColumn?,
                            item: Any) -> NSCell? { nil }
    public func outlineView(_ outlineView: NSOutlineView, willDisplayCell cell: Any,
                            for tableColumn: NSTableColumn?, item: Any) {}
    public func outlineView(_ outlineView: NSOutlineView, shouldSelectItem item: Any) -> Bool { true }
    public func outlineView(_ outlineView: NSOutlineView, shouldExpandItem item: Any) -> Bool { true }
    public func outlineView(_ outlineView: NSOutlineView, shouldCollapseItem item: Any) -> Bool { true }
    public func selectionShouldChange(in outlineView: NSOutlineView) -> Bool { true }
    public func outlineViewSelectionDidChange(_ notification: Notification) {}
    public func outlineViewItemWillExpand(_ notification: Notification) {}
    public func outlineViewItemDidExpand(_ notification: Notification) {}
    public func outlineViewItemWillCollapse(_ notification: Notification) {}
    public func outlineViewItemDidCollapse(_ notification: Notification) {}
    public func outlineView(_ outlineView: NSOutlineView, mouseDownInHeaderOf tableColumn: NSTableColumn) {}
    public func outlineView(_ outlineView: NSOutlineView, didClick tableColumn: NSTableColumn) {}
}

/// What an item is known by.
private enum ItemKey: Hashable {
    case value(AnyHashable)
    case object(ObjectIdentifier)

    init(_ item: Any) {
        if let hashable = item as? any Hashable {
            self = .value(AnyHashable(hashable))
        } else {
            precondition(type(of: item) is AnyClass,
                         "an outline view's item must be Hashable or an object, not \(type(of: item))")
            self = .object(ObjectIdentifier(item as AnyObject))
        }
    }
}

/// An item in the tree as far as it has been asked for. The root has none.
private final class Node {
    let item: Any?
    let key: ItemKey?
    /// Weak: a reload may drop the tree while a branch of it is being made.
    weak var parent: Node?
    let level: Int
    var expandable: Bool
    /// Nil until asked for.
    var children: [Node]?

    init(item: Any?, key: ItemKey?, parent: Node?, level: Int, expandable: Bool) {
        self.item = item; self.key = key; self.parent = parent; self.level = level; self.expandable = expandable
    }

    func isUnder(_ key: ItemKey) -> Bool {
        var node: Node? = self
        while let n = node {
            if n.key == key { return true }
            node = n.parent
        }
        return false
    }
}

#if OTO_OBJC
@objc(NSOutlineView) @objcMembers
#endif
@Responder
@MainActor
open class NSOutlineView: NSTableView {
    // The outline view's own notifications, in place of the table's.
    open override class var selectionDidChangeNotification: Notification.Name {
        Notification.Name("NSOutlineViewSelectionDidChangeNotification")
    }
    public static let itemWillExpandNotification = Notification.Name("NSOutlineViewItemWillExpandNotification")
    public static let itemDidExpandNotification = Notification.Name("NSOutlineViewItemDidExpandNotification")
    public static let itemWillCollapseNotification = Notification.Name("NSOutlineViewItemWillCollapseNotification")
    public static let itemDidCollapseNotification = Notification.Name("NSOutlineViewItemDidCollapseNotification")

    /// Where the triangle's box starts in its column, at the outer level, and
    /// where the cell does (filemanager-3).
    private static let markerInset: CGFloat = 9
    private static let markerSize: CGFloat = 11
    private static let cellInset: CGFloat = 32

    /// The item and child index a drop would go to, while one is over the
    /// outline: what the data source is told when it is let go.
    private var proposed: (item: Any?, index: Int)?
    /// What it said to aim at instead.
    private var retargeted: (item: Any?, index: Int)?

    private var root = Node(item: nil, key: nil, parent: nil, level: -1, expandable: true)
    /// How many times the tree has been started afresh.
    private var generation = 0
    /// The nodes that have rows, in order.
    private var shown: [Node] = []
    /// The first row of each item that has one.
    private var rowsByKey: [ItemKey: Int] = [:]
    /// Every node asked for, the first of each item.
    private var nodes: [ItemKey: Node] = [:]
    /// The items that are expanded, held so that an identity isn't reused.
    private var expanded: [ItemKey: Any] = [:]

    private var outlineDataSource: (any NSOutlineViewDataSource)? { dataSource as? any NSOutlineViewDataSource }
    private var outlineDelegate: (any NSOutlineViewDelegate)? { delegate as? any NSOutlineViewDelegate }

    open var indentationPerLevel: CGFloat = 16 {
        didSet { if indentationPerLevel != oldValue { tile() } }
    }

    private weak var _outlineColumn: NSTableColumn?
    /// The column with the triangles: the first, unless another is named.
    open var outlineTableColumn: NSTableColumn? {
        get { _outlineColumn ?? tableColumns.first }
        set {
            _outlineColumn = newValue
            tile()
        }
    }

    // MARK: The tree

    private func children(of node: Node) -> [Node] {
        if let made = node.children { return made }
        let began = generation
        let count = outlineDataSource?.outlineView(self, numberOfChildrenOfItem: node.item) ?? 0
        var made: [Node] = []
        made.reserveCapacity(max(0, count))
        for i in 0..<max(0, count) {
            // Asking may reload: the rest of this branch is nobody's.
            guard generation == began, let source = outlineDataSource else { break }
            let item = source.outlineView(self, child: i, ofItem: node.item)
            guard generation == began else { break }
            let expandable = source.outlineView(self, isItemExpandable: item)
            guard generation == began else { break }
            let child = Node(item: item, key: ItemKey(item), parent: node, level: node.level + 1,
                             expandable: expandable)
            made.append(child)
            if nodes[child.key!] == nil { nodes[child.key!] = child }
        }
        guard generation == began else { return [] }
        node.children = made
        return made
    }

    /// Whether the node shows its children. An item that is under itself
    /// doesn't, or there would be no end.
    private func opens(_ node: Node) -> Bool {
        guard node.expandable, let key = node.key, expanded[key] != nil else { return false }
        return !(node.parent?.isUnder(key) ?? false)
    }

    private func flatten() {
        let began = generation
        shown = []
        rowsByKey = [:]
        func add(_ node: Node) {
            for child in children(of: node) {
                // A reload on the way has made the rows already.
                guard generation == began else { return }
                if rowsByKey[child.key!] == nil { rowsByKey[child.key!] = shown.count }
                shown.append(child)
                if opens(child) { add(child) }
            }
        }
        add(root)
    }

    /// Forget what was asked below `node`.
    private func forgetChildren(of node: Node) {
        guard let made = node.children else { return }
        for child in made {
            forgetChildren(of: child)
            if let key = child.key, nodes[key] === child { nodes[key] = nil }
        }
        node.children = nil
    }

    override func _reloadRows() {
        generation += 1
        root = Node(item: nil, key: nil, parent: nil, level: -1, expandable: true)
        nodes = [:]
        flatten()
    }

    override func _countRows() -> Int { shown.count }

    // MARK: Dragging rows

    override func _pasteboardWriter(row: Int) -> (any NSPasteboardWriting)? {
        item(atRow: row).flatMap { outlineDataSource?.outlineView(self, pasteboardWriterForItem: $0) }
    }

    /// The items being dragged: those of the rows when the drag began,
    /// however the rows have moved by the time it is told.
    private var draggedItems: [Any] = []

    override func _writeRows(_ rows: IndexSet, to pasteboard: NSPasteboard) -> Bool {
        outlineDataSource?.outlineView(self, writeItems: rows.compactMap { item(atRow: $0) }, to: pasteboard) ?? false
    }

    override func _noteDragged(_ rows: IndexSet) {
        draggedItems = rows.compactMap { item(atRow: $0) }
    }

    override func _dragWillBegin(_ session: NSDraggingSession, at point: NSPoint, rows: IndexSet) {
        outlineDataSource?.outlineView(self, draggingSession: session, willBeginAt: point, forItems: draggedItems)
    }

    override func _dragEnded(_ session: NSDraggingSession, at point: NSPoint, operation: NSDragOperation) {
        draggedItems = []
        outlineDataSource?.outlineView(self, draggingSession: session, endedAt: point, operation: operation)
    }

    /// Say which item and child the drop proposed should go to instead.
    /// Apple's page: an item (nil is the outline itself) with its child's
    /// index, or `NSOutlineViewDropOnItemIndex` for a drop on the item. An
    /// item that isn't in the outline, or an index past the item's last
    /// child, is ignored here (unverified: the page says nothing of it), and
    /// the proposal stands.
    open func setDropItem(_ item: Any?, dropChildIndex index: Int) {
        guard index >= NSOutlineViewDropOnItemIndex, node(for: item) != nil,
              index <= numberOfChildren(ofItem: item) else { return }
        retargeted = (item, index)
        _retarget = nil
    }

    override func _retargetedByRow() { retargeted = nil }

    /// A table's place as an item and a child of it: on a row is on its
    /// item; above a row is before it among its siblings.
    private func place(of drop: _TableDrop) -> (item: Any?, index: Int) {
        if drop.operation == .on { return (item(atRow: drop.row), NSOutlineViewDropOnItemIndex) }
        guard let below = item(atRow: drop.row) else { return (nil, numberOfChildren(ofItem: nil)) }
        return (parent(forItem: below), childIndex(forItem: below))
    }

    /// Where `place` shows: nil for a place with no row to show it by.
    private func shownDrop(of place: (item: Any?, index: Int)) -> _TableDrop {
        if place.index == NSOutlineViewDropOnItemIndex {
            return _TableDrop(row: place.item == nil ? -1 : row(forItem: place.item), operation: .on)
        }
        if let child = child(place.index, ofItem: place.item), row(forItem: child) >= 0 {
            return _TableDrop(row: row(forItem: child), operation: .above)
        }
        // After the item's last row.
        guard place.item != nil else { return _TableDrop(row: numberOfRows, operation: .above) }
        var end = row(forItem: place.item)
        guard end >= 0 else { return _TableDrop(row: -1, operation: .on) }
        let level = level(forRow: end)
        repeat { end += 1 } while end < numberOfRows && self.level(forRow: end) > level
        return _TableDrop(row: end, operation: .above)
    }

    override func _dragOver(_ sender: any NSDraggingInfo) -> NSDragOperation {
        retargeted = nil
        _retarget = nil
        let proposal = place(of: _proposedDrop(at: convert(sender.draggingLocation, from: nil)))
        let operation = outlineDataSource?.outlineView(self, validateDrop: sender, proposedItem: proposal.item,
                                                       proposedChildIndex: proposal.index) ?? []
        if !_marks(operation, for: sender) {
            proposed = nil
            _drop = nil
        } else {
            // By item, or by row as a table's `setDropRow` says.
            let target = retargeted ?? _retarget.map { place(of: $0) } ?? proposal
            proposed = target
            _drop = shownDrop(of: target)
        }
        return operation
    }

    override func _acceptDrop(_ info: any NSDraggingInfo, _ drop: _TableDrop) -> Bool {
        guard let proposed else { return false }
        return outlineDataSource?.outlineView(self, acceptDrop: info, item: proposed.item,
                                              childIndex: proposed.index) ?? false
    }

    override func _forgetDropTarget() {
        proposed = nil
        retargeted = nil
    }

    /// Make the rows again after the tree changed, keeping selected the
    /// items that still have rows; `change` changes it.
    private func rearrange(_ change: () -> Void) {
        _forgetDrop()
        func nodeAt(_ row: Int) -> Node? { row >= 0 && row < shown.count ? shown[row] : nil }
        let chosen = selectedRowIndexes.compactMap { nodeAt($0) }
        let lead = nodeAt(selectedRow), anchor = nodeAt(_selectionAnchor)
        change()
        // After the change: what it tells of may have had views made again.
        _dropViews()
        flatten()
        // The same node, or after a reload one for the same item.
        func row(_ node: Node?) -> Int? {
            guard let node, let key = node.key, let first = rowsByKey[key] else { return nil }
            return shown.firstIndex { $0 === node } ?? first
        }
        var rowOf: [ObjectIdentifier: Int] = [:]
        if !chosen.isEmpty {
            for (i, node) in shown.enumerated() { rowOf[ObjectIdentifier(node)] = i }
        }
        var kept = IndexSet()
        for node in chosen {
            if let r = rowOf[ObjectIdentifier(node)] ?? node.key.flatMap({ rowsByKey[$0] }) { kept.insert(r) }
        }
        let lost = kept.count < chosen.count
        _setRowCount(shown.count)
        _select(kept, lead: row(lead) ?? -1, anchor: row(anchor) ?? -1, post: false)
        tile()
        if lost { _postSelectionDidChange() }
    }

    private func node(for item: Any?) -> Node? {
        guard let item else { return root }
        return nodes[ItemKey(item)]
    }

    // MARK: Items and rows

    open func item(atRow row: Int) -> Any? { row >= 0 && row < shown.count ? shown[row].item : nil }

    open func row(forItem item: Any?) -> Int {
        guard let item else { return -1 }
        return rowsByKey[ItemKey(item)] ?? -1
    }

    open func level(forRow row: Int) -> Int { row >= 0 && row < shown.count ? shown[row].level : -1 }

    open func level(forItem item: Any?) -> Int {
        guard let item else { return -1 }
        return nodes[ItemKey(item)]?.level ?? -1
    }

    open func parent(forItem item: Any?) -> Any? {
        guard let item else { return nil }
        return nodes[ItemKey(item)]?.parent?.item
    }

    open func numberOfChildren(ofItem item: Any?) -> Int {
        guard let node = node(for: item), node.expandable else { return 0 }
        return children(of: node).count
    }

    open func child(_ index: Int, ofItem item: Any?) -> Any? {
        guard let node = node(for: item), node.expandable else { return nil }
        let all = children(of: node)
        return index >= 0 && index < all.count ? all[index].item : nil
    }

    open func childIndex(forItem item: Any) -> Int {
        guard let node = nodes[ItemKey(item)] else { return -1 }
        return node.parent?.children?.firstIndex { $0 === node } ?? -1
    }

    open func isExpandable(_ item: Any?) -> Bool { node(for: item)?.expandable ?? false }

    open func isItemExpanded(_ item: Any?) -> Bool {
        guard let item else { return true }
        return expanded[ItemKey(item)] != nil
    }

    // MARK: Expanding and collapsing

    private func post(_ name: Notification.Name, _ item: Any, to delegate: (Notification) -> Void) {
        let n = Notification(name: name, object: self, userInfo: ["NSObject": item])
        delegate(n)
        NotificationCenter.default.post(n)
    }

    open func expandItem(_ item: Any?) { expandItem(item, expandChildren: false) }

    /// Expand `item` (nil: the outline's own, so with `expandChildren` the
    /// whole tree); with `expandChildren`, all that is under it too.
    open func expandItem(_ item: Any?, expandChildren: Bool) {
        guard node(for: item) != nil else { return }
        var opened: [Any] = []
        var began = generation
        func open(_ node: Node) {
            if let item = node.item, let key = node.key {
                guard node.expandable, !(node.parent?.isUnder(key) ?? false) else { return }
                if expanded[key] == nil {
                    guard outlineDelegate?.outlineView(self, shouldExpandItem: item) ?? true else { return }
                    post(Self.itemWillExpandNotification, item) { outlineDelegate?.outlineViewItemWillExpand($0) }
                    expanded[key] = item
                    opened.append(item)
                }
            }
            // After a reload this node is of a tree that has gone.
            guard expandChildren, generation == began else { return }
            for child in children(of: node) {
                guard generation == began else { return }
                open(child)
            }
        }
        rearrange {
            // Again from the fresh tree after a reload, for as long as that
            // gets further: what is expanded already isn't asked about.
            var before: Int
            repeat {
                before = opened.count
                began = generation
                guard let start = node(for: item) else { return }
                open(start)
            } while generation != began && opened.count > before
        }
        for item in opened {
            post(Self.itemDidExpandNotification, item) { outlineDelegate?.outlineViewItemDidExpand($0) }
        }
    }

    open func collapseItem(_ item: Any?) { collapseItem(item, collapseChildren: false) }

    /// Collapse `item`. Rows that go are no longer selected. What was
    /// expanded under it will be again when it is, unless `collapseChildren`.
    open func collapseItem(_ item: Any?, collapseChildren: Bool) {
        guard let start = node(for: item) else { return }
        var closed: [Node] = []
        func close(_ node: Node) {
            if collapseChildren { for child in node.children ?? [] { close(child) } }
            if let item = node.item, let key = node.key, expanded[key] != nil {
                guard outlineDelegate?.outlineView(self, shouldCollapseItem: item) ?? true else { return }
                post(Self.itemWillCollapseNotification, item) { outlineDelegate?.outlineViewItemWillCollapse($0) }
                expanded[key] = nil
                closed.append(node)
            }
        }
        close(start)
        guard !closed.isEmpty else { return }
        rearrange {
            // Asked for again when next expanded.
            for node in closed { forgetChildren(of: node) }
        }
        for node in closed {
            post(Self.itemDidCollapseNotification, node.item!) { outlineDelegate?.outlineViewItemDidCollapse($0) }
        }
    }

    open func reloadItem(_ item: Any?) { reloadItem(item, reloadChildren: false) }

    /// Ask about `item` again (nil: the whole outline), and with
    /// `reloadChildren` for what is under it.
    open func reloadItem(_ item: Any?, reloadChildren: Bool) {
        guard let node = node(for: item) else { return }
        guard node !== root || reloadChildren else {
            reloadData(forRowIndexes: IndexSet(integersIn: 0..<numberOfRows),
                       columnIndexes: IndexSet(integersIn: 0..<numberOfColumns))
            return
        }
        rearrange {
            if let item = node.item {
                node.expandable = outlineDataSource?.outlineView(self, isItemExpandable: item) ?? false
            }
            if reloadChildren || !node.expandable { forgetChildren(of: node) }
        }
    }

    private func toggle(row: Int, children: Bool) {
        guard row >= 0, row < shown.count, shown[row].expandable, let item = shown[row].item else { return }
        if isItemExpanded(item) {
            collapseItem(item, collapseChildren: children)
        } else {
            expandItem(item, expandChildren: children)
        }
    }

    // MARK: The outline column

    private var outlineIndex: Int? {
        guard let column = outlineTableColumn else { return nil }
        return tableColumns.firstIndex { $0 === column }
    }

    /// In the outline column a cell starts after its level's indentation and
    /// the triangle.
    open override func frameOfCell(atColumn column: Int, row: Int) -> NSRect {
        var r = super.frameOfCell(atColumn: column, row: row)
        guard !r.isEmpty, column == outlineIndex, row < shown.count else { return r }
        let end = r.maxX
        r.origin.x = rect(ofColumn: column).minX + Self.cellInset + CGFloat(shown[row].level) * indentationPerLevel
        r.size.width = max(0, end - r.origin.x)
        return r
    }

    /// The triangle's box; empty for a row that can't expand.
    open func frameOfOutlineCell(atRow row: Int) -> NSRect {
        guard row >= 0, row < shown.count, shown[row].expandable, let column = outlineIndex,
              !tableColumns[column].isHidden else { return .zero }
        let r = rect(ofRow: row)
        let x = rect(ofColumn: column).minX + Self.markerInset + CGFloat(shown[row].level) * indentationPerLevel
        // The centre is the row's (filemanager-3: 154...173, box 158...169).
        return NSRect(x: x, y: r.minY + ((r.height - Self.markerSize) / 2).rounded(.down),
                      width: Self.markerSize, height: Self.markerSize)
    }

    override func _drawAdornments(row: Int, in context: CGContext) {
        let r = frameOfOutlineCell(atRow: row)
        guard !r.isEmpty, let item = shown[row].item else { return }
        // Not past the column's end.
        context.saveGState()
        context.clip(to: rect(ofColumn: outlineIndex ?? 0))
        drawPart("outline.disclosure", state: PartState(isItemExpanded(item) ? .on : []), in: r,
                 flipped: true, context: context)
        context.restoreGState()
    }

    // MARK: Events

    override func _takesPress(at point: NSPoint, row: Int, event: NSEvent) -> Bool {
        guard let column = outlineIndex else { return false }
        let marker = frameOfOutlineCell(atRow: row).intersection(rect(ofColumn: column))
        guard marker.contains(point) else { return false }
        toggle(row: row, children: event.modifierFlags.contains(.option))
        return true
    }

    open override func keyDown(with event: NSEvent) {
        let key = _key(event)
        guard key == NSRightArrowFunctionKey || key == NSLeftArrowFunctionKey else {
            super.keyDown(with: event)
            return
        }
        let open = key == NSRightArrowFunctionKey, all = event.modifierFlags.contains(.option)
        // By item: each change moves the rows under it.
        for item in selectedRowIndexes.compactMap({ self.item(atRow: $0) }) {
            if open { expandItem(item, expandChildren: all) } else { collapseItem(item, collapseChildren: all) }
        }
    }

    // MARK: In place of the table's questions

    override func _objectValue(_ column: NSTableColumn, row: Int) -> Any? {
        outlineDataSource?.outlineView(self, objectValueFor: column, byItem: item(atRow: row))
    }

    override func _delegateView(_ column: NSTableColumn, row: Int) -> NSView? {
        guard let item = item(atRow: row) else { return nil }
        return outlineDelegate?.outlineView(self, viewFor: column, item: item)
    }

    override func _delegateCell(_ column: NSTableColumn, row: Int) -> NSCell? {
        guard let item = item(atRow: row) else { return nil }
        return outlineDelegate?.outlineView(self, dataCellFor: column, item: item)
    }

    override func _willDisplay(_ cell: NSCell, _ column: NSTableColumn, row: Int) {
        guard let item = item(atRow: row) else { return }
        outlineDelegate?.outlineView(self, willDisplayCell: cell, for: column, item: item)
    }

    override func _shouldSelect(_ row: Int) -> Bool {
        guard let item = item(atRow: row) else { return true }
        return outlineDelegate?.outlineView(self, shouldSelectItem: item) ?? true
    }

    override func _selectionShouldChange() -> Bool { outlineDelegate?.selectionShouldChange(in: self) ?? true }

    override func _postSelectionDidChange() {
        let n = Notification(name: Self.selectionDidChangeNotification, object: self)
        outlineDelegate?.outlineViewSelectionDidChange(n)
        NotificationCenter.default.post(n)
    }

    override func _sortDescriptorsDidChange(_ old: [NSSortDescriptor]) {
        outlineDataSource?.outlineView(self, sortDescriptorsDidChange: old)
    }

    override func _headerPressed(_ column: NSTableColumn) {
        outlineDelegate?.outlineView(self, mouseDownInHeaderOf: column)
    }

    override func _delegateDidClick(_ column: NSTableColumn) {
        outlineDelegate?.outlineView(self, didClick: column)
    }
}
