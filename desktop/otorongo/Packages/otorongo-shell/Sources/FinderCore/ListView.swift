// SPDX-License-Identifier: BSD-2-Clause
//
// The list view: an outline of a folder, with its columns (filemanager-3 and
// -4): names with small pictures, and folders that open in place.

@_spi(Otorongo) import AppKit

/// One row's thing. The outline keeps these by identity, so a listing read
/// again keeps the node of what is still there, and what was opened stays
/// open.
@MainActor
package final class ListNode {
    package var entry: Entry
    fileprivate var children: [ListNode]?
    package init(_ entry: Entry) { self.entry = entry }
}

@MainActor
package protocol ListViewDelegate: AnyObject {
    /// What a folder holds, in the window's order.
    /// What is in an open folder; nil while that is being read, when
    /// `childrenArrived` tells.
    func listEntries(in item: FileItem) -> [Entry]?
    func listOpen(_ entries: [Entry])
    func listSort(_ order: SortOrder)
    /// A folder opened or closed.
    func listRowsChanged()
    /// A press or a key in the list.
    func listPressed()
    func listRename(_ file: FilePath)
    /// What a drop of `files` would do onto the folder `entry`, or with nil
    /// onto what the list shows.
    func listDrop(_ files: [FilePath], onto entry: Entry?,
        allowing allowed: NSDragOperation) -> DropAction?
    func listAcceptDrop(_ files: [FilePath], onto entry: Entry?,
        allowing allowed: NSDragOperation) -> Bool
}

@MainActor
package final class FinderListView: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate {
    package let outline: NSOutlineView = FinderOutline(frame: .zero)
    private var editor: NameEditor?
    private var shown: [Entry] = []
    package weak var owner: (any ListViewDelegate)?
    package private(set) var roots: [ListNode] = []
    private var now: () -> Date = { Date() }
    private var calendar = Calendar.current

    package static let columns: [(key: SortKey, title: String, width: CGFloat)] =
        [(.name, "Name", 327), (.modified, "Date Modified", 178), (.size, "Size", 77), (.kind, "Kind", 114)]
    private static let textSize: CGFloat = 12

    /// A sort descriptor is made of a key path: these stand for the columns.
    private struct Columns {
        var name = "", modified = "", size = "", kind = ""
    }

    private static func descriptor(_ order: SortOrder) -> NSSortDescriptor {
        let path: KeyPath<Columns, String> = switch order.key {
        case .name: \.name
        case .modified: \.modified
        case .size: \.size
        case .kind: \.kind
        }
        return NSSortDescriptor(keyPath: path, ascending: order.ascending)
    }

    /// The column `descriptor` sorts by.
    private static func key(of descriptor: NSSortDescriptor) -> SortKey? {
        let path: AnyKeyPath? = descriptor.keyPath
        return SortKey.allCases.first { self.descriptor(SortOrder($0)).keyPath == path }
    }

    private lazy var actions = ListActions(self)

    package init(now: @escaping () -> Date, calendar: Calendar) {
        self.now = now
        self.calendar = calendar
        super.init()
        for c in Self.columns {
            let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(c.key.rawValue))
            column.title = c.title
            column.width = c.width
            column.sortDescriptorPrototype = Self.descriptor(SortOrder(c.key))
            // Titles stand where the columns' words do (filemanager-3).
            column.headerCell.alignment = c.key == .size ? .right : .left
            column.headerCell._titleInset = c.key == .name ? 54 : 14
            outline.addTableColumn(column)
        }
        outline.rowHeight = 17
        outline.allowsMultipleSelection = true
        // The header goes on over the scroller's column.
        outline.cornerView = nil
        outline.dataSource = self
        outline.delegate = self
        outline.registerForDraggedTypes([.fileURL])
        outline.setDraggingSourceOperationMask([.copy, .move, .generic], forLocal: true)
        outline.setDraggingSourceOperationMask([.copy, .move, .generic], forLocal: false)
        (outline as? FinderOutline)?.onPress = { [weak self] in self?.owner?.listPressed() }
        (outline as? FinderOutline)?.onReturn = { [weak self] in
            guard let self, self.outline.numberOfSelectedRows == 1,
                  let file = self.selectedEntries.first?.changeable else { return false }
            self.owner?.listRename(file)
            return true
        }
        outline.target = actions
        outline.doubleAction = Selector("opened:")
    }

    /// The header's arrow, for `order`.
    package func mark(_ order: SortOrder) {
        guard let column = outline.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier(order.key.rawValue))
        else { return }
        marking = true
        outline.sortDescriptors = [Self.descriptor(order)]
        outline.highlightedTableColumn = column
        marking = false
    }
    private var marking = false

    /// Show `entries`, keeping nodes, and so what is open and selected.
    package func show(_ entries: [Entry]) {
        // Rows may move: an editor would stand over another's.
        if entries != shown {
            editor?.abandon()
            editor = nil
            shown = entries
        }
        let chosen = selectedEntries
        roots = merge(roots, entries)
        outline.reloadData()
        var rows = IndexSet()
        for row in 0..<outline.numberOfRows {
            if let node = outline.item(atRow: row) as? ListNode, chosen.contains(where: { $0.isSame(as: node.entry) }) {
                rows.insert(row)
            }
        }
        outline.selectRowIndexes(rows, byExtendingSelection: false)
    }

    private func merge(_ old: [ListNode], _ entries: [Entry]) -> [ListNode] {
        entries.map { entry in
            guard let node = old.first(where: { $0.entry.isSame(as: entry) }) else { return ListNode(entry) }
            node.entry = entry
            if let children = node.children, let item = entry.item, item.kind.isBrowsable,
               outline.isItemExpanded(node) {
                // Still being read: what was there stays.
                node.children = owner?.listEntries(in: item).map { merge(children, $0) } ?? children
            } else {
                // A folder shut is read again when it is opened.
                node.children = nil
            }
            return node
        }
    }

    package var selectedEntries: [Entry] {
        outline.selectedRowIndexes.compactMap { (outline.item(atRow: $0) as? ListNode)?.entry }
    }

    private func children(_ node: ListNode) -> [ListNode] {
        if let made = node.children { return made }
        guard let item = node.entry.item, let entries = owner?.listEntries(in: item) else { return [] }
        let made = entries.map(ListNode.init)
        node.children = made
        return made
    }

    /// The folders open in the list, with those open inside them.
    package var expandedPaths: [FilePath] {
        var paths: [FilePath] = []
        func walk(_ nodes: [ListNode]) {
            for node in nodes where outline.isItemExpanded(node) {
                if let path = node.entry.item?.path { paths.append(path) }
                walk(node.children ?? [])
            }
        }
        walk(roots)
        return paths
    }

    /// An open folder's contents were read.
    package func childrenArrived(_ path: FilePath, _ entries: [Entry]) {
        func find(_ nodes: [ListNode]) -> ListNode? {
            for node in nodes {
                if node.entry.item?.path == path { return node }
                if let found = find(node.children ?? []) { return found }
            }
            return nil
        }
        guard let node = find(roots) else { return }
        node.children = merge(node.children ?? [], entries)
        outline.reloadItem(node, reloadChildren: true)
        owner?.listRowsChanged()
    }

    package func outlineViewItemDidExpand(_ notification: Notification) { owner?.listRowsChanged() }
    package func outlineViewItemDidCollapse(_ notification: Notification) { owner?.listRowsChanged() }

    /// Open the folder shown under `name` at the top.
    package func expand(named name: String) {
        if let node = roots.first(where: { $0.entry.name == name }) { outline.expandItem(node) }
    }

    // MARK: Names and drags

    /// Edit the name of `file` over its row; `done` hears the new one.
    package func rename(_ file: FilePath, done: @escaping (FilePath, String) -> Void) {
        for row in 0..<outline.numberOfRows {
            guard let node = outline.item(atRow: row) as? ListNode, node.entry.changeable == file else { continue }
            outline.scrollRowToVisible(row)
            let cell = outline.frameOfCell(atColumn: 0, row: row)
            editor?.abandon()
            editor = NameEditor.begin(node.entry.name,
                                      in: NSRect(x: cell.minX + 18, y: cell.minY - 1,
                                                 width: max(60, cell.width - 22), height: cell.height + 2),
                                      of: outline) { [weak self] name in
                self?.editor = nil
                if let name { done(file, name) }
            }
            return
        }
    }

    package var nameEditor: NameEditor? { editor }

    package func outlineView(_ outlineView: NSOutlineView, pasteboardWriterForItem item: Any)
        -> (any NSPasteboardWriting)? {
        guard let file = (item as? ListNode)?.entry.changeable else { return nil }
        return DraggedFiles.url(of: file) as NSURL?
    }

    /// The folder a drop goes into: the one it is on or among the things of,
    /// else what the list shows.
    private func dropFolder(_ item: Any?) -> ListNode? {
        guard let node = item as? ListNode, node.entry.item?.kind.isBrowsable == true else { return nil }
        return node
    }

    package func outlineView(_ outlineView: NSOutlineView, validateDrop info: any NSDraggingInfo,
                             proposedItem item: Any?, proposedChildIndex index: Int) -> NSDragOperation {
        let folder = dropFolder(item)
        guard let action = owner?.listDrop(DraggedFiles.of(info), onto: folder?.entry,
                                           allowing: info.draggingSourceOperationMask) ?? nil else { return [] }
        // Onto a folder's row, or onto the whole list: never between rows,
        // whose order is the list's.
        outlineView.setDropItem(folder, dropChildIndex: NSOutlineViewDropOnItemIndex)
        return action.operation
    }

    package func outlineView(_ outlineView: NSOutlineView, acceptDrop info: any NSDraggingInfo, item: Any?,
                             childIndex index: Int) -> Bool {
        owner?.listAcceptDrop(DraggedFiles.of(info), onto: dropFolder(item)?.entry,
                              allowing: info.draggingSourceOperationMask) ?? false
    }

    // MARK: Data

    package func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        guard let node = item as? ListNode else { return roots.count }
        return children(node).count
    }

    package func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        guard let node = item as? ListNode else { return roots[index] }
        return children(node)[index]
    }

    package func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        // A folder's alias opens its folder, not in place (filemanager-4).
        guard let file = (item as? ListNode)?.entry.item else { return false }
        return file.kind.isBrowsable && !file.isAlias
    }

    package func outlineView(_ outlineView: NSOutlineView, sortDescriptorsDidChange old: [NSSortDescriptor]) {
        guard !marking, let first = outlineView.sortDescriptors.first, let key = Self.key(of: first)
        else { return }
        owner?.listSort(SortOrder(key, ascending: first.ascending))
    }

    /// The words in `column` for `entry`.
    package func text(_ column: SortKey, _ entry: Entry) -> String {
        switch column {
        case .name: entry.name
        case .modified: entry.item.map { Words.date($0.modified, now: now(), calendar: calendar) } ?? "--"
        case .size: Words.size(entry.item?.size)
        case .kind: entry.item.map(Words.kind) ?? "Volume"
        }
    }

    package func outlineView(_ outlineView: NSOutlineView, viewFor tableColumn: NSTableColumn?,
                             item: Any) -> NSView? {
        guard let node = item as? ListNode,
              let key = tableColumn.flatMap({ SortKey(rawValue: $0.identifier.rawValue) }) else { return nil }
        let id = NSUserInterfaceItemIdentifier(key == .name ? "name" : "text")
        let cell = outlineView.makeView(withIdentifier: id, owner: self) as? ListCell
            ?? ListCell(id, picture: key == .name, size: Self.textSize)
        cell.textField?.stringValue = text(key, node.entry)
        cell.textField?.alignment = key == .size ? .right : .left
        cell.imageView?.image = key == .name
            ? NSImage(themeIcon: node.entry.icon == "icon.document" ? "icon.document.small" : node.entry.icon,
                      size: NSSize(width: 16, height: 16)) : nil
        return cell
    }

    /// A double click.
    func opened() {
        guard outline.clickedRow >= 0 else { return }
        owner?.listOpen(selectedEntries)
    }
}

/// The list's outline: Return renames, as a Mac's does.
@MainActor
final class FinderOutline: NSOutlineView {
    var onReturn: (() -> Bool)?

    var onPress: (() -> Void)?

    override func mouseDown(with event: NSEvent) {
        onPress?()
        super.mouseDown(with: event)
    }

    override func keyDown(with event: NSEvent) {
        onPress?()
        if event.charactersIgnoringModifiers == "\r", onReturn?() == true { return }
        super.keyDown(with: event)
    }
}

/// The outline's target.
@Responder
@MainActor
final class ListActions: NSObject {
    private weak var list: FinderListView?
    init(_ list: FinderListView) { self.list = list }
    @IBAction func opened(_ sender: Any?) { list?.opened() }
}

/// A row's cell: for the names, a picture and the name beside it.
@MainActor
final class ListCell: NSTableCellView {
    private let picture: NSImageView?
    private let words = NSTextField(labelWithString: "")

    init(_ identifier: NSUserInterfaceItemIdentifier, picture shows: Bool, size: CGFloat) {
        picture = shows ? NSImageView(frame: .zero) : nil
        super.init(frame: .zero)
        self.identifier = identifier
        words.font = .systemFont(ofSize: size)
        addSubview(words)
        textField = words
        if let picture {
            picture.imageScaling = .scaleProportionallyUpOrDown
            addSubview(picture)
            imageView = picture
        }
    }

    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        // The name starts 22 points after its picture; the other columns'
        // words stand 14 in from their column's sides (filemanager-3).
        let left: CGFloat = picture == nil ? 10 : 20
        let right: CGFloat = picture == nil ? 10 : 0
        picture?.frame = NSRect(x: 0, y: ((newSize.height - 16) / 2).rounded(.down), width: 16, height: 16)
        words.frame = NSRect(x: left, y: ((newSize.height - 17) / 2).rounded(.down),
                             width: max(0, newSize.width - left - right), height: 17)
    }
}
