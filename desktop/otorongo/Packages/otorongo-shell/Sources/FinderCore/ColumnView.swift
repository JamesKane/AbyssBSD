// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder's column view (PHASE5 T2, D13): an NSBrowser whose columns are
// folders. The first column is what the window shows at its place; each
// folder chosen opens the next. References: filemanager-5 to -7.
//
// A folder's children are read when its column opens, on the main thread
// (`Content.of` reads the directory and nothing else); the window's own
// loads stay asynchronous. **Not built:** a preview column for a file, the
// column widths being the person's, and keeping the open path when the
// window reloads (it starts again from the first column).

@_spi(Otorongo) import AppKit

/// One row of a column: its entry, and what it holds once asked.
@MainActor
final class ColumnNode {
    let entry: Entry
    private var loaded: [ColumnNode]?
    init(_ entry: Entry) { self.entry = entry }

    /// Something to open into.
    var isFolder: Bool {
        switch entry.target {
        case .volume(let v): v.path != nil
        case .file(let item): item.kind.isBrowsable && !item.isBroken
        }
    }

    var path: FilePath? {
        switch entry.target {
        case .volume(let v): v.path
        case .file(let item): item.path
        }
    }

    func children(_ read: (FilePath) -> [Entry]) -> [ColumnNode] {
        if let loaded { return loaded }
        let nodes = path.map(read)?.map(ColumnNode.init) ?? []
        loaded = nodes
        return nodes
    }
}

@MainActor
package final class FinderColumns: NSObject, NSBrowserDelegate {
    package let browser: NSBrowser
    private var roots: [ColumnNode] = []
    private let read: (FilePath) -> [Entry]
    /// Something was chosen, or opened with a double click.
    package var onOpen: ((Entry) -> Void)?
    package var onSelect: (() -> Void)?

    /// `read` lists a folder's entries, in the window's order.
    package init(frame: NSRect, read: @escaping (FilePath) -> [Entry]) {
        browser = NSBrowser(frame: frame)
        self.read = read
        super.init()
        browser.delegate = self
        browser.autoresizingMask = [.width, .height]
        let target = ColumnTarget(self)
        browser.target = target
        browser.action = Selector("columnSelected:")
        browser.doubleAction = Selector("columnOpened:")
        self.target = target
    }
    private var target: ColumnTarget?

    /// What `place`'s window shows, as the last column of its path from the
    /// disk's root: Jaguar's columns start at the top and open down to it.
    /// How far down to scroll columns, by column, the next time they exist: a
    /// scroll asked for before the folder was read.
    package var startOffsets: [Int: CGFloat] = [:]

    package func show(_ entries: [Entry], at place: Place) {
        // A reload keeps the lists where the person had scrolled them.
        let kept = browser.lastColumn >= 0 ? (0...browser.lastColumn).map { browser.scrollOffset(ofColumn: $0) } : []
        defer {
            if let r = reveal, case .folder(let path) = place, r.parent == path { select(files: [r]) }
            for (i, y) in kept.enumerated() where i <= browser.lastColumn && y > 0 { browser.scrollColumn(i, toOffset: y) }
            for (i, y) in startOffsets where i <= browser.lastColumn { browser.scrollColumn(i, toOffset: y); startOffsets[i] = nil }
        }
        guard case .folder(let path) = place, path != .root else {
            roots = entries.map(ColumnNode.init)
            shownColumn = 0
            browser.loadColumnZero()
            return
        }
        var chain: [FilePath] = []
        var p: FilePath? = path
        while let q = p, q != .root { chain.insert(q, at: 0); p = q.parent }
        roots = read(.root).map(ColumnNode.init)
        shownColumn = chain.count
        browser.loadColumnZero()
        for (i, q) in chain.enumerated() {
            guard let row = (0..<browser.numberOfRows(inColumn: i)).first(where: {
                (browser.item(atRow: $0, inColumn: i) as? ColumnNode)?.path == q
            }) else { return }
            browser.selectRow(row, inColumn: i)
        }
        // The window's own entries were read already, so the last column shows them.
        _ = entries
    }

    /// What the last column with a choice has chosen.
    package var selectedEntries: [Entry] {
        (browser.selectedItem as? ColumnNode).map { [$0.entry] } ?? []
    }

    /// A file to have chosen in the window's folder whenever that is shown (a
    /// choice the window was asked to make before its folder was read).
    package var reveal: FilePath?

    package func select(files: [FilePath]) {
        let column = shownColumn
        guard let want = files.first else { return }
        let b = browser
        guard column <= b.lastColumn,
              let row = (0..<b.numberOfRows(inColumn: column)).first(where: {
                  (b.item(atRow: $0, inColumn: column) as? ColumnNode)?.path == want
              }) else { return }
        b.selectRow(row, inColumn: column)
        selected()
    }

    /// The column that lists the window's own folder.
    private var shownColumn = 0

    /// 1 when a row of the window's own folder is chosen, else 0.
    package var chosenInShownFolder: Int { browser.selectedRow(inColumn: shownColumn) >= 0 ? 1 : 0 }

    /// Choose the row called `name` in `column`.
    package func select(named name: String, inColumn column: Int) {
        let b = browser
        if let row = (0..<b.numberOfRows(inColumn: column)).first(where: {
            (b.item(atRow: $0, inColumn: column) as? ColumnNode)?.entry.name == name
        }) { b.selectRow(row, inColumn: column); selected() }
    }

    fileprivate func selected() { onSelect?() }
    fileprivate func opened() { if let n = browser.selectedItem as? ColumnNode { onOpen?(n.entry) } }

    // MARK: NSBrowserDelegate

    private func nodes(of item: Any?) -> [ColumnNode] {
        guard let node = item as? ColumnNode else { return roots }
        return node.children(read)
    }

    package func browser(_ browser: NSBrowser, numberOfChildrenOfItem item: Any?) -> Int { nodes(of: item).count }
    package func browser(_ browser: NSBrowser, child index: Int, ofItem item: Any?) -> Any { nodes(of: item)[index] }
    package func browser(_ browser: NSBrowser, isLeafItem item: Any?) -> Bool { !((item as? ColumnNode)?.isFolder ?? false) }
    package func browser(_ browser: NSBrowser, objectValueForItem item: Any?) -> Any? { (item as? ColumnNode)?.entry.name }
    package var system: (any FinderSystem)?

    package func browser(_ browser: NSBrowser, previewViewForItem item: Any?) -> NSView? {
        guard let node = item as? ColumnNode, let system else { return nil }
        return ColumnPreview(entry: node.entry, now: system.now, calendar: system.calendar)
    }

    package func browser(_ browser: NSBrowser, imageForItem item: Any?) -> NSImage? {
        guard let e = (item as? ColumnNode)?.entry else { return nil }
        return NSImage(themeIcon: e.icon == "icon.document" ? "icon.document.small" : e.icon, size: NSSize(width: 16, height: 16))
    }
}

@Responder
@MainActor
final class ColumnTarget: NSObject {
    unowned let columns: FinderColumns
    init(_ c: FinderColumns) { columns = c }
    @IBAction func columnSelected(_ sender: Any?) { columns.selected() }
    @IBAction func columnOpened(_ sender: Any?) { columns.opened() }
}

/// A chosen file's picture and facts, in the column after the last (filemanager-7).
@MainActor
final class ColumnPreview: NSView {
    let entry: Entry
    let lines: [String]
    init(entry: Entry, now: Date, calendar: Calendar) {
        self.entry = entry
        var l = ["Name:  \(entry.name)"]
        if let item = entry.item {
            l.append("Kind:  \(Words.kind(item))")
            if let size = item.size { l.append("Size:  \(Words.size(size))") }
            l.append("Modified:  \(Words.date(item.modified, now: now, calendar: calendar))")
        }
        lines = l
        super.init(frame: .zero)
        for (i, line) in l.enumerated() {
            let label = NSTextField(labelWithString: line)
            label.frame = NSRect(x: 9, y: 151 + CGFloat(i) * 16, width: 200, height: 16)
            addSubview(label)
        }
    }
    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(NSColor.white.cgColor)
        c.fill(bounds)
        let side = min(128, bounds.width - 20)
        if side > 0, let image = NSImage(themeIcon: entry.icon, size: NSSize(width: side, height: side)) {
            image.draw(in: NSRect(x: 16, y: 8, width: side, height: side), from: .zero, operation: .sourceOver, fraction: 1)
        }
    }
}
