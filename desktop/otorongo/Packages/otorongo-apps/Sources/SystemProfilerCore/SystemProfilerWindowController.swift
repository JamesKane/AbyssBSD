// SPDX-License-Identifier: BSD-2-Clause
//
// System Profiler's window (backlog D42): two tabs, "System Profile" and
// "Devices and Volumes", each an outline of facts with their values beside
// them, as Jaguar's Apple System Profiler shows them. There is no reference
// screenshot of it (refcheck/systemprofiler-composed.md): it is composed from
// the verified tab view and outline. The facts are gathered off the main
// thread; until they come, each tab says so.

@_spi(Otorongo) import AppKit
import Dispatch
import Foundation

/// An outline row: the outline knows its items by identity.
final class FactNode {
    let fact: Fact
    let children: [FactNode]
    init(_ fact: Fact) { self.fact = fact; children = fact.children.map(FactNode.init) }
}

/// One tab's outline and what it shows.
@MainActor
final class FactOutline: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate {
    let outline = NSOutlineView(frame: .zero)
    let scroll = NSScrollView(frame: .zero)
    private(set) var roots: [FactNode] = []

    override init() {
        super.init()
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        scroll.autoresizingMask = [.width, .height]
        outline.rowHeight = 18
        outline.allowsMultipleSelection = true
        for (id, title, width) in [("item", "Item", 190.0), ("value", "Value", 330.0)] {
            let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(id))
            c.title = title
            c.width = CGFloat(width)
            c.minWidth = 60
            c.isEditable = false
            let cell = NSTextFieldCell(textCell: "")
            cell.font = NSFont.systemFont(ofSize: 12)
            c.dataCell = cell
            outline.addTableColumn(c)
        }
        outline.outlineTableColumn = outline.tableColumns.first
        outline.dataSource = self
        outline.delegate = self
        scroll.documentView = outline
    }

    /// Show `facts`, with the top level open (as Jaguar opens its overviews).
    func show(_ facts: [Fact]) {
        roots = facts.map(FactNode.init)
        outline.reloadData()
        for r in roots { outline.expandItem(r) }
    }

    /// The selected rows' facts, each with what is under it.
    var selectedFacts: [Fact] {
        outline.selectedRowIndexes.compactMap { (outline.item(atRow: $0) as? FactNode)?.fact }
    }

    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        (item as? FactNode)?.children.count ?? roots.count
    }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        (item as? FactNode)?.children[index] ?? roots[index]
    }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        (item as? FactNode)?.children.isEmpty == false
    }
    func outlineView(_ outlineView: NSOutlineView, objectValueFor tableColumn: NSTableColumn?, byItem item: Any?) -> Any? {
        guard let node = item as? FactNode else { return nil }
        return tableColumn?.identifier.rawValue == "value" ? node.fact.value : node.fact.title
    }
}

@MainActor
@Responder
public final class SystemProfilerWindowController: NSWindowController {
    public static let width: CGFloat = 560, height: CGFloat = 460

    let tabs = NSTabView(frame: .zero)
    let outlines = [FactOutline(), FactOutline()]
    public private(set) var report: [ProfileTab] = []
    private let source: any FactSource

    /// `inBackground` false gathers at once, on this thread (tests, scenes).
    public init(source: any FactSource = LiveFacts(), inBackground: Bool = true) {
        self.source = source
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: Self.width, height: Self.height),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "System Profiler"
        super.init(window: window)
        build(in: window)
        refresh(inBackground: inBackground)
    }
    public required init?(coder: NSCoder) { fatalError("not coded") }

    private func build(in window: NSWindow) {
        let content = NSView(frame: NSRect(x: 0, y: 0, width: Self.width, height: Self.height))
        content.autoresizingMask = [.width, .height]
        window.contentView = content
        tabs.frame = NSRect(x: 7, y: 10, width: Self.width - 14, height: Self.height - 16)
        tabs.autoresizingMask = [.width, .height]
        for (title, outline) in zip([SystemReport.profileTitle, SystemReport.devicesTitle], outlines) {
            let item = NSTabViewItem(identifier: title)
            item.label = title
            item.view = outline.scroll
            tabs.addTabViewItem(item)
            outline.show([Fact("Gathering information\u{2026}")])
        }
        content.addSubview(tabs)
    }

    /// Gather the facts again and show them.
    public func refresh(inBackground: Bool = true) {
        guard inBackground else { show(SystemReport.make(from: source)); return }
        let source = self.source
        DispatchQueue.global(qos: .userInitiated).async {
            let report = SystemReport.make(from: source)
            DispatchQueue.main.async { MainActor.assumeIsolated { self.show(report) } }
        }
    }

    func show(_ report: [ProfileTab]) {
        self.report = report
        for (tab, outline) in zip(report, outlines) { outline.show(tab.facts) }
        trace(report.map { tab in "shown \(tab.title): \(tab.facts.map(\.title).joined(separator: ", "))" })
    }

    /// For the smoke (tools/smoke/systemprofiler.sh): lines appended to the file OTO_PROFILER_TRACE names.
    private func trace(_ lines: [String]) {
        guard let path = ProcessInfo.processInfo.environment["OTO_PROFILER_TRACE"], !path.isEmpty else { return }
        let text = Data(lines.map { $0 + "\n" }.joined().utf8)
        if let h = FileHandle(forWritingAtPath: path) {
            h.seekToEndOfFile(); h.write(text); h.closeFile()
        } else {
            FileManager.default.createFile(atPath: path, contents: text)
        }
    }

    /// Which tab is in front.
    var currentIndex: Int {
        let i = tabs.selectedTabViewItem.map { tabs.indexOfTabViewItem($0) } ?? 0
        return i >= 0 && i < outlines.count ? i : 0
    }

    public func selectTab(_ index: Int) { tabs.selectTabViewItem(tabs.tabViewItem(at: index)) }

    /// The selected rows as text (each with what is under it); all of the tab when none is selected.
    public var copiedText: String {
        let picked = outlines[currentIndex].selectedFacts
        let all = currentIndex < report.count ? report[currentIndex].facts : []
        return SystemReport.text(of: picked.isEmpty ? all : picked)
    }

    @IBAction public func copy(_ sender: Any?) {
        let text = copiedText
        guard !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        _ = NSPasteboard.general.setString(text, forType: .string)
    }

    @IBAction public func refreshReport(_ sender: Any?) { refresh() }
}
