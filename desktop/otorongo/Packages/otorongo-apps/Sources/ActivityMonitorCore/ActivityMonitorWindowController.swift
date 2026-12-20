// SPDX-License-Identifier: BSD-2-Clause
//
// The Process Listing window (PHASE5 T7), laid out from the references
// `tasks-1` to `-3`: a Find field and a Show pop-up above a list of processes
// (Name, User, Status, % CPU, % Memory), a count and the sampling interval
// below it, and "More Info" opening two tabs about the selected process. The
// window is 524 wide, 434 high, and 626 with the tabs.

@_spi(Otorongo) import AppKit
import Foundation
@_spi(Otorongo) import OtoPlatform

/// A view whose origin is at the top left, so that the layout below reads as
/// the references' pixels do.
@MainActor final class TopLeftView: NSView {
    override var isFlipped: Bool { true }
}

/// The two short lines between the list and the tabs.
@MainActor final class GripView: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        // Two bars, each two rows: a dark row with darker ends, then a light one
        // with lighter ends (`tasks-2`, x266-284, rows 432-433 and 435-436).
        func level(_ v: CGFloat) { c.setFillColor(NSColor(calibratedWhite: v / 255, alpha: 1).cgColor) }
        for top: CGFloat in [1, 4] {
            level(162); c.fill(NSRect(x: 0, y: top, width: bounds.width, height: 1))
            level(192); c.fill(NSRect(x: 0, y: top + 1, width: bounds.width, height: 1))
            level(146); c.fill(NSRect(x: 0, y: top, width: 1, height: 1)); c.fill(NSRect(x: bounds.width - 1, y: top, width: 1, height: 1))
            level(169); c.fill(NSRect(x: 0, y: top + 1, width: 1, height: 1)); c.fill(NSRect(x: bounds.width - 1, y: top + 1, width: 1, height: 1))
        }
    }
}

/// A sort descriptor is made of a key path: these stand for the columns.
private struct SortColumns { var name = "", user = "", status = "", cpu = "", memory = "" }

private func descriptor(_ id: String, ascending: Bool) -> NSSortDescriptor {
    let path: KeyPath<SortColumns, String> = switch id {
    case "name": \.name
    case "user": \.user
    case "status": \.status
    case "cpu": \.cpu
    default: \.memory
    }
    return NSSortDescriptor(keyPath: path, ascending: ascending)
}

private let sortColumnIDs = ["name", "user", "status", "cpu", "memory"]

private func column(of descriptor: NSSortDescriptor) -> String? {
    let path: AnyKeyPath? = descriptor.keyPath
    return sortColumnIDs.first { sortDescriptor($0).keyPath == path }
}
private func sortDescriptor(_ id: String) -> NSSortDescriptor { descriptor(id, ascending: true) }

@MainActor
@Responder
public final class ActivityMonitorWindowController: NSWindowController, NSTableViewDataSource, NSTableViewDelegate,
                                                   NSTextFieldDelegate {
    public static let lessHeight: CGFloat = 434, moreHeight: CGFloat = 626, width: CGFloat = 524
    public static let defaultInterval = 20

    public private(set) var sampler: ProcessSampler
    /// Every row of the last sample, and those the Find field and the Show
    /// pop-up let through, in the sort order.
    public private(set) var allRows: [ProcessRow] = []
    public private(set) var rows: [ProcessRow] = []
    public var filter: ProcessFilter = .all { didSet { refilter() } }
    public var findText = "" { didSet { refilter() } }
    public private(set) var interval = ActivityMonitorWindowController.defaultInterval
    public private(set) var showsMoreInfo = false
    /// Who am I, for "My Processes".
    public var me: UInt32 = getuid()

    public let table = NSTableView(frame: .zero)
    private let scroll = NSScrollView(frame: .zero)
    public let findField = NSTextField(frame: .zero)
    let showPopUp = NSPopUpButton(frame: .zero)
    let countLabel = NSTextField(labelWithString: "")
    let intervalField = NSTextField(frame: .zero)
    let stepper = NSStepper(frame: .zero)
    let disclosure = NSButton(frame: .zero)
    private let grip = GripView(frame: .zero)
    let tabs = NSTabView(frame: .zero)
    private var infoLabels: [NSTextField] = []
    private var timer: Timer?
    private var sortKey = "pid", sortAscending = true
    /// Whether the list starts in process-number order; a scene that has its own order says no.
    public var ordersByProcessID: Bool { get { sortKey == "pid" } set { sortKey = newValue ? "pid" : ""; refilter() } }
    /// Whether to ask before quitting a process; a test says no.
    @_spi(Otorongo) public var confirm: (String, String) -> Bool = { message, detail in
        let alert = NSAlert()
        alert.messageText = message
        alert.informativeText = detail
        _ = alert.addButton(withTitle: "Quit")
        _ = alert.addButton(withTitle: "Cancel")
        return alert.runModal() == .alertFirstButtonReturn
    }
    /// What is told when a signal could not be sent.
    @_spi(Otorongo) public var report: (String) -> Void = { message in
        let alert = NSAlert()
        alert.messageText = message
        _ = alert.addButton(withTitle: "OK")
        _ = alert.runModal()
    }

    public init(sampler: ProcessSampler = ProcessSampler(), startsTimer: Bool = true) {
        self.sampler = sampler
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: Self.width, height: Self.lessHeight - 23),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Process Listing"
        super.init(window: window)
        window.delegate = self
        build(in: window)
        window.initialFirstResponder = findField
        setMoreInfo(false)
        sampleNow()
        if startsTimer { restartTimer() }
    }
    public required init?(coder: NSCoder) { fatalError("not coded") }

    // MARK: Layout (the references' pixels, minus the window's 14 at the left and 23 of title)

    private func label(_ text: String, x: CGFloat, y: CGFloat, width: CGFloat, alignment: NSTextAlignment = .left,
                       in view: NSView) -> NSTextField {
        let l = NSTextField(labelWithString: text)
        l.font = NSFont.systemFont(ofSize: 13)
        l.alignment = alignment
        l.frame = NSRect(x: x, y: y, width: width, height: 16)
        view.addSubview(l)
        return l
    }

    private func build(in window: NSWindow) {
        let content = TopLeftView(frame: NSRect(x: 0, y: 0, width: Self.width, height: Self.lessHeight - 23))
        content.autoresizingMask = [.width, .height]
        window.contentView = content

        _ = label("Find:", x: 12, y: 16, width: 44, alignment: .right, in: content)
        findField.frame = NSRect(x: 59, y: 12, width: 175, height: 22)
        findField.isEditable = true
        findField.isBezeled = true
        findField.font = NSFont.systemFont(ofSize: 13)
        findField.delegate = self
        content.addSubview(findField)

        _ = label("Show:", x: 272, y: 16, width: 44, alignment: .right, in: content)
        showPopUp.frame = NSRect(x: 324, y: 14, width: 182, height: 22)
        showPopUp.addItems(withTitles: ProcessFilter.allCases.map(\.title))
        showPopUp.target = self
        showPopUp.action = Selector("showChanged:")
        content.addSubview(showPopUp)

        scroll.frame = NSRect(x: 19, y: 47, width: 486, height: 276)
        scroll.hasVerticalScroller = true
        scroll.hasHorizontalScroller = true
        scroll.borderType = .bezelBorder
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        content.addSubview(scroll)
        table.rowHeight = 18
        table.intercellSpacing = NSSize(width: 0, height: 0)
        table.selectionLeavesGapBelow = true
        table.allowsMultipleSelection = false
        table.showsCornerGlyph = true
        table.dataSource = self
        table.delegate = self
        let columns: [(String, String, CGFloat, NSTextAlignment, Bool)] = [
            ("name", "Name", 143, .left, true), ("user", "User", 88, .center, true),
            ("status", "Status", 65, .left, true), ("cpu", "% CPU", 78, .right, false),
            ("memory", "% Memory", 95, .right, false),
        ]
        for (id, title, w, alignment, ascending) in columns {
            let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(id))
            c.title = title
            c.width = w
            c.minWidth = 40
            c.headerCell.alignment = .center
            let cell = NSTextFieldCell(textCell: "")
            cell.alignment = alignment
            cell.font = NSFont.systemFont(ofSize: 13)
            c.dataCell = cell
            c.isEditable = false
            c.sortDescriptorPrototype = descriptor(id, ascending: ascending)
            table.addTableColumn(c)
        }
        scroll.documentView = table

        countLabel.font = NSFont.systemFont(ofSize: 13)
        countLabel.frame = NSRect(x: 20, y: 341, width: 200, height: 16)
        content.addSubview(countLabel)
        _ = label("Sample every", x: 244, y: 341, width: 130, alignment: .right, in: content)
        intervalField.frame = NSRect(x: 381, y: 338, width: 41, height: 22)
        intervalField.isEditable = true
        intervalField.isBezeled = true
        intervalField.alignment = .right
        intervalField.font = NSFont.systemFont(ofSize: 13)
        intervalField.delegate = self
        content.addSubview(intervalField)
        stepper.frame = NSRect(x: 429, y: 338, width: 14, height: 22)
        stepper.minValue = 1
        stepper.maxValue = 3600
        stepper.valueWraps = false
        stepper.doubleValue = Double(interval)
        stepper.target = self
        stepper.action = Selector("stepperChanged:")
        content.addSubview(stepper)
        _ = label("seconds", x: 450, y: 341, width: 60, in: content)

        disclosure.frame = NSRect(x: 20, y: 385, width: 100, height: 18)
        disclosure.title = "More Info"
        disclosure.setButtonType(.pushOnPushOff)
        disclosure.bezelStyle = .disclosure
        disclosure.isBordered = false
        disclosure.target = self
        disclosure.action = Selector("toggleMoreInfo:")
        content.addSubview(disclosure)

        grip.frame = NSRect(x: 252, y: 408, width: 19, height: 7)
        grip.isHidden = true
        content.addSubview(grip)

        tabs.frame = NSRect(x: 5, y: 435, width: 515, height: 156)
        tabs.isHidden = true
        for (title, lines) in [("Process ID", 4), ("Statistics", 3)] {
            let item = NSTabViewItem(identifier: title)
            item.label = title
            let page = TopLeftView(frame: NSRect(x: 0, y: 0, width: 480, height: 110))
            let statistics = title == "Statistics"
            for i in 0..<lines {
                let y = 10 + CGFloat(i) * (statistics ? 22 : 21)
                let key = NSTextField(labelWithString: "")
                key.font = NSFont.systemFont(ofSize: 11)
                key.frame = NSRect(x: 9, y: y, width: 150, height: 14)
                page.addSubview(key)
                let value = NSTextField(labelWithString: "")
                value.font = NSFont.systemFont(ofSize: 11)
                // Statistics' figures end on one edge, and the unit follows it.
                value.frame = statistics ? NSRect(x: 100, y: y, width: 103, height: 14) : NSRect(x: 113, y: y, width: 330, height: 14)
                value.alignment = statistics ? .right : .left
                page.addSubview(value)
                infoLabels += [key, value]
                if statistics && i > 0 {
                    let unit = NSTextField(labelWithString: "kbytes")
                    unit.font = NSFont.systemFont(ofSize: 11)
                    unit.frame = NSRect(x: 209, y: y, width: 60, height: 14)
                    page.addSubview(unit)
                }
            }
            item.view = page
            tabs.addTabViewItem(item)
        }
        content.addSubview(tabs)
    }

    // MARK: Sampling

    /// Read the table now and show it.
    public func sampleNow() {
        guard let fresh = sampler.sample() else { return }
        allRows = fresh
        let kept = selectedProcess?.pid
        refilter()
        if let kept, let i = rows.firstIndex(where: { $0.pid == kept }) {
            table.selectRowIndexes(IndexSet(integer: i), byExtendingSelection: false)
        }
        showInfo()
    }

    private func restartTimer() {
        timer?.invalidate()
        let t = Timer(timeInterval: TimeInterval(interval), repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.sampleNow() }
        }
        RunLoop.current.add(t, forMode: .common)
        timer = t
    }

    /// Sample every `seconds` (1 to 3600) from now on.
    public func setInterval(_ seconds: Int) {
        interval = min(max(seconds, 1), 3600)
        intervalField.stringValue = String(interval)
        stepper.doubleValue = Double(interval)
        restartTimer()
    }

    private func refilter() {
        let needle = findText.lowercased()
        let me = self.me, filter = self.filter
        var out = allRows.filter { row in
            filter.admits(row, me: me) && (needle.isEmpty || row.name.lowercased().contains(needle)
                                           || row.userName.lowercased().contains(needle))
        }
        let ascending = sortAscending
        func ordered<T: Comparable>(_ key: (ProcessRow) -> T) {
            out.sort { ascending ? key($0) < key($1) : key($0) > key($1) }
        }
        switch sortKey {
        case "name": ordered { $0.name.lowercased() }
        case "user": ordered { $0.userName.lowercased() }
        case "status": ordered { $0.status }
        case "cpu": ordered { $0.cpuPercent }
        case "memory": ordered { $0.memoryPercent }
        case "pid": ordered { $0.pid }
        default: break
        }
        rows = out
        let selected = selectedProcess?.pid
        table.reloadData()
        if let selected, let i = rows.firstIndex(where: { $0.pid == selected }) {
            table.selectRowIndexes(IndexSet(integer: i), byExtendingSelection: false)
        }
        countLabel.stringValue = "\(rows.count) \(rows.count == 1 ? "process" : "processes")"
        if intervalField.stringValue.isEmpty { intervalField.stringValue = String(interval) }
    }

    public var selectedProcess: ProcessRow? {
        let i = table.selectedRow
        return rows.indices.contains(i) ? rows[i] : nil
    }

    // MARK: More Info

    public func setMoreInfo(_ on: Bool) {
        showsMoreInfo = on
        disclosure.frame.origin = NSPoint(x: on ? 16 : 20, y: on ? 389 : 385)
        disclosure.title = on ? "Less Info" : "More Info"
        disclosure.state = on ? .on : .off
        disclosure.needsDisplay = true
        grip.isHidden = !on
        tabs.isHidden = !on
        guard let window else { return }
        var frame = window.frame
        let height = on ? Self.moreHeight : Self.lessHeight
        frame.origin.y += frame.height - height
        frame.size.height = height
        window.setFrame(frame, display: true)
        showInfo()
    }

    @IBAction func toggleMoreInfo(_ sender: Any?) { setMoreInfo(!showsMoreInfo) }

    /// The two tabs' lines for the selected process.
    func showInfo() {
        let p = selectedProcess
        let who = { (uid: UInt32, name: String) in name.isEmpty ? "\(uid)" : "\(uid) (\(name))" }
        let lines: [(String, String)] = [
            ("Process ID:", p.map { "\($0.pid)" } ?? ""),
            ("Parent Process ID:", p.map { $0.parentName.isEmpty ? "\($0.parent)" : "\($0.parent) (\($0.parentName))" } ?? ""),
            ("Process Group ID:", p.map { "\($0.group)" } ?? ""),
            ("Saved User ID:", p.map { who($0.savedUser, $0.savedUserName) } ?? ""),
            ("Total CPU Time:", p.map { formatCPUTime(milliseconds: $0.cpuMilliseconds) } ?? ""),
            ("Virtual Memory Size:", p.map { grouped($0.virtualKilobytes) } ?? ""),
            ("Resident Memory Size:", p.map { grouped($0.residentKilobytes) } ?? ""),
        ]
        // The first four lines are the first tab's; the rest, the second's.
        var labels = infoLabels[...]
        for (key, value) in lines {
            guard let k = labels.popFirst(), let v = labels.popFirst() else { break }
            k.stringValue = p == nil ? "" : key
            v.stringValue = value
        }
    }

    /// Select the row at `index` and show the statistics tab (for a scene).
    public func selectProcess(at index: Int) {
        table.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
        showInfo()
    }
    public func showStatisticsTab() { tabs.selectTabViewItem(at: 1) }

    // MARK: Quitting a process

    /// Ask the selected process to quit (or end it, when forced), after
    /// asking the person. The failure, if any, is told.
    public func quitSelected(force: Bool) {
        guard let p = selectedProcess else { return }
        let verb = force ? "force quit" : "quit"
        guard confirm("Are you sure you want to \(verb) \u{201C}\(p.name)\u{201D}?",
                      force ? "Unsaved changes will be lost." : "The process will be asked to quit.") else { return }
        if let why = (force ? ProcessSignal.forceQuit : ProcessSignal.quit).send(to: p.pid) { report(why) }
        else { sampleNow() }
    }

    @IBAction func quitProcess(_ sender: Any?) { quitSelected(force: false) }
    @IBAction func forceQuitProcess(_ sender: Any?) { quitSelected(force: true) }

    // MARK: Controls

    @IBAction func showChanged(_ sender: Any?) {
        filter = ProcessFilter(rawValue: showPopUp.indexOfSelectedItem) ?? .all
    }

    @IBAction func stepperChanged(_ sender: Any?) { setInterval(stepper.integerValue) }

    public func controlTextDidChange(_ obj: Notification) {
        guard let field = obj.object as? NSTextField else { return }
        if field === findField { findText = field.stringValue }
    }

    public func controlTextDidEndEditing(_ obj: Notification) {
        guard let field = obj.object as? NSTextField, field === intervalField else { return }
        setInterval(Int(field.stringValue.trimmingCharacters(in: .whitespaces)) ?? interval)
    }

    // MARK: Table

    public func numberOfRows(in tableView: NSTableView) -> Int { rows.count }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        guard rows.indices.contains(row), let id = tableColumn?.identifier.rawValue else { return nil }
        let r = rows[row]
        switch id {
        case "name": return r.name
        case "user": return r.userName
        case "status": return r.status
        case "cpu": return formatPercent(r.cpuPercent)
        case "memory": return formatPercent(r.memoryPercent)
        default: return nil
        }
    }

    public func tableView(_ tableView: NSTableView, sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor]) {
        guard let first = tableView.sortDescriptors.first, let key = column(of: first) else { return }
        sortKey = key
        sortAscending = first.ascending
        refilter()
    }

    public func tableViewSelectionDidChange(_ notification: Notification) { showInfo() }

    public override func windowWillClose(_ notification: Notification) {
        timer?.invalidate()
        timer = nil
    }
}

