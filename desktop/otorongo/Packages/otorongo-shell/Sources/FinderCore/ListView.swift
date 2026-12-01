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
    func listEntries(in item: FileItem) -> [Entry]
    func listOpen(_ entries: [Entry])
    func listSort(_ order: SortOrder)
    /// A folder opened or closed.
    func listRowsChanged()
}

@MainActor
package final class FinderListView: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate {
    package let outline = NSOutlineView(frame: .zero)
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
            if let children = node.children, let item = entry.item, item.kind.isBrowsable {
                node.children = merge(children, owner?.listEntries(in: item) ?? [])
            } else {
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
        let made = node.entry.item.map { owner?.listEntries(in: $0) ?? [] }?.map(ListNode.init) ?? []
        node.children = made
        return made
    }

    package func outlineViewItemDidExpand(_ notification: Notification) { owner?.listRowsChanged() }
    package func outlineViewItemDidCollapse(_ notification: Notification) { owner?.listRowsChanged() }

    /// Open the folder shown under `name` at the top.
    package func expand(named name: String) {
        if let node = roots.first(where: { $0.entry.name == name }) { outline.expandItem(node) }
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
