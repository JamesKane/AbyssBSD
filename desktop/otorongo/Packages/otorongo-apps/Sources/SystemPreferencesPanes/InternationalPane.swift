// SPDX-License-Identifier: BSD-2-Clause
//
// International (PHASE6 S2), laid out from the references `international-1` to
// `international-5`: the ordered list of languages (and the script's
// behaviours), the date, time and number formats of a region, and the Input
// Menu's keyboard layouts. All of it is the user's, kept in the defaults under
// Jaguar's keys (`AppleLanguages`, `AppleLocale`, `NSDateFormatString`, ...)
// and a few of our own for the parts those keys do not hold.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum InternationalKeys {
    public static let languages = "AppleLanguages"
    public static let locale = "AppleLocale"
    public static let scriptBehavior = "AppleScriptBehavior"
    public static let inputSources = "AppleEnabledInputSources"
    public static let metric = "AppleMetricUnits"
    public static let measurement = "AppleMeasurementUnits"      // Centimeters | Inches
    public static let longDate = "NSDateFormatString"
    public static let shortDate = "NSShortDateFormatString"
    public static let time = "NSTimeFormatString"
    public static let decimal = "NSDecimalSeparator"
    public static let thousands = "NSThousandsSeparator"
    public static let currency = "NSCurrencySymbol"
    public static let ampm = "NSAMPMDesignation"
    // Our own, for the choices a format string alone does not give back.
    static let formats = "OtoInternationalFormats"
}

public struct InternationalModel: Equatable {
    public static let scripts = ["Central European", "Roman", "\u{D55C}\u{AE00}", "\u{65E5}\u{672C}\u{8A9E}",
                                 "\u{7B80}\u{4F53}\u{4E2D}\u{6587}", "\u{7E41}\u{9AD4}\u{4E2D}\u{6587}"]
    public static let behaviors = ["English", "Deutsch", "Fran\u{00E7}ais", "Italiano", "Espa\u{00F1}ol"]

    /// Language codes, the user's first.
    public private(set) var languages: [String]
    public var script = 1
    public var behavior = 0
    public private(set) var region: String
    public var date: DateFormat
    public var time: TimeFormat
    public var numbers: NumberFormat
    public private(set) var enabledInputs: [String]

    public init() {
        languages = Language.all.map(\.code)
        region = "en_US"
        let r = Region.named("en_US")
        date = r.date; time = r.time; numbers = r.numbers
        enabledInputs = ["U.S."]
    }

    public init(_ store: PreferenceStore) {
        self.init()
        let known = Set(Language.all.map(\.code))
        if let l = store.defaults.stringArray(forKey: InternationalKeys.languages) {
            // The user's order first; any language not listed follows, in the default order.
            let mine = l.filter { known.contains($0) }
            languages = mine + Language.all.map(\.code).filter { !mine.contains($0) }
        }
        let loc = store.string(InternationalKeys.locale, default: "en_US")
        region = Region.all.contains { $0.id == loc } ? loc : "en_US"
        let r = Region.named(region)
        date = r.date; time = r.time; numbers = r.numbers
        // The individual choices, over the region's.
        if let d = store.defaults.dictionary(forKey: InternationalKeys.formats) { read(d) }
        script = min(max(store.int(InternationalKeys.scriptBehavior, default: 1), 0), Self.scripts.count - 1)
        if let e = store.defaults.stringArray(forKey: InternationalKeys.inputSources) {
            let names = Set(InputSource.all.map(\.name))
            enabledInputs = e.filter { names.contains($0) }
        }
        if enabledInputs.isEmpty { enabledInputs = ["U.S."] }
    }

    public func write(to store: PreferenceStore) {
        store.defaults.set(languages, forKey: InternationalKeys.languages)
        store.set(region, for: InternationalKeys.locale)
        store.set(script, for: InternationalKeys.scriptBehavior)
        store.defaults.set(enabledInputs, forKey: InternationalKeys.inputSources)
        store.set(numbers.metric, for: InternationalKeys.metric)
        store.set(numbers.metric ? "Centimeters" : "Inches", for: InternationalKeys.measurement)
        store.set(date.longFormatString, for: InternationalKeys.longDate)
        store.set(date.shortFormatString, for: InternationalKeys.shortDate)
        store.set(time.formatString, for: InternationalKeys.time)
        store.set(numbers.decimal, for: InternationalKeys.decimal)
        store.set(numbers.thousands, for: InternationalKeys.thousands)
        store.set(numbers.currency, for: InternationalKeys.currency)
        store.set("\(time.beforeNoon),\(time.afterNoon)", for: InternationalKeys.ampm)
        store.defaults.set(dictionary(), forKey: InternationalKeys.formats)
    }

    // MARK: Language order

    /// Move the language at `from` so that it comes before the one now at `to` (`to` may be the count: last).
    public mutating func moveLanguage(from: Int, to: Int) {
        guard languages.indices.contains(from), to >= 0, to <= languages.count else { return }
        let code = languages.remove(at: from)
        languages.insert(code, at: min(to > from ? to - 1 : to, languages.count))
    }

    public var primaryLanguage: String { languages.first ?? "en" }

    // MARK: Region

    public mutating func setRegion(_ id: String) {
        guard Region.all.contains(where: { $0.id == id }) else { return }
        region = id
        let r = Region.named(id)
        date = r.date; time = r.time; numbers = r.numbers
    }

    // MARK: Input menu

    public func isEnabled(_ source: String) -> Bool { enabledInputs.contains(source) }

    /// Turn a layout on or off. At least one stays on.
    public mutating func setInput(_ source: String, enabled: Bool) {
        guard InputSource.all.contains(where: { $0.name == source }) else { return }
        if enabled { if !enabledInputs.contains(source) { enabledInputs.append(source) } }
        else if enabledInputs.count > 1 { enabledInputs.removeAll { $0 == source } }
    }

    /// The Input Menu is shown when more than one layout is on.
    public var showsInputMenu: Bool { enabledInputs.count > 1 }

    // MARK: The format choices as one property list

    func dictionary() -> [String: Any] {
        [
            "prefix": date.prefix, "elements": date.elements.map(\.rawValue), "separators": date.separators,
            "longZero": date.longLeadingZeroDay, "shortOrder": date.shortOrder.rawValue, "shortSeparator": date.shortSeparator,
            "shortZeroDay": date.shortLeadingZeroDay, "shortZeroMonth": date.shortLeadingZeroMonth, "century": date.shortCentury,
            "hour24": time.hour24, "noon": time.noonAsTwelve, "before": time.beforeNoon, "after": time.afterNoon,
            "timeSeparator": time.separator, "hourZero": time.leadingZeroHour,
            "decimal": numbers.decimal, "thousands": numbers.thousands, "currency": numbers.currency,
            "currencyAfter": numbers.currencyAfter, "metric": numbers.metric,
        ]
    }

    mutating func read(_ d: [String: Any]) {
        func str(_ k: String, _ v: inout String) { if let s = d[k] as? String { v = s } }
        func flag(_ k: String, _ v: inout Bool) { if let b = d[k] as? Bool { v = b } }
        str("prefix", &date.prefix)
        if let e = d["elements"] as? [Int], e.count == 4 { date.elements = e.map { DateElement(rawValue: $0) ?? .none } }
        if let s = d["separators"] as? [String], s.count == 4 { date.separators = s }
        flag("longZero", &date.longLeadingZeroDay)
        if let o = d["shortOrder"] as? Int, let order = ShortDateOrder(rawValue: o) { date.shortOrder = order }
        str("shortSeparator", &date.shortSeparator)
        flag("shortZeroDay", &date.shortLeadingZeroDay); flag("shortZeroMonth", &date.shortLeadingZeroMonth)
        flag("century", &date.shortCentury)
        flag("hour24", &time.hour24); flag("noon", &time.noonAsTwelve)
        str("before", &time.beforeNoon); str("after", &time.afterNoon); str("timeSeparator", &time.separator)
        flag("hourZero", &time.leadingZeroHour)
        str("decimal", &numbers.decimal); str("thousands", &numbers.thousands); str("currency", &numbers.currency)
        flag("currencyAfter", &numbers.currencyAfter); flag("metric", &numbers.metric)
    }
}

/// A light grey box that shows a format as it will be written (the reference's samples).
@MainActor
final class SampleBox: NSView {
    private(set) var lines: [NSTextField] = []
    override var isFlipped: Bool { true }

    init(frame: NSRect, lineCount: Int, centred: Bool = true) {
        super.init(frame: frame)
        for _ in 0..<lineCount { let t = NSTextField(labelWithString: ""); t.alignment = .center; lines.append(t); addSubview(t) }
        needsLayoutLines()
        _ = centred
    }
    required init?(coder: NSCoder) { nil }

    func needsLayoutLines() {
        let pitch: CGFloat = 20
        let top = (bounds.height - pitch * CGFloat(lines.count)) / 2 + 1
        for (i, t) in lines.enumerated() { t.frame = NSRect(x: 0, y: top + CGFloat(i) * pitch, width: bounds.width, height: 17) }
    }

    func set(_ strings: [String]) { for (t, s) in zip(lines, strings) { t.stringValue = s } }

    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedWhite: 0.89, alpha: 1).setFill()
        bounds.fill()
        NSColor(calibratedWhite: 0.79, alpha: 1).setStroke()
        NSBezierPath(rect: bounds.insetBy(dx: 0.5, dy: 0.5)).stroke()
    }
}

@MainActor
@Responder
public final class InternationalPane: NSPreferencePane, PaneTabSelecting, NSTableViewDataSource, NSTableViewDelegate {
    public static let height: CGFloat = 527 - 79
    static let dragType = NSPasteboard.PasteboardType("com.otorongo.international.language")

    public private(set) var model: InternationalModel
    public let store: PreferenceStore
    private(set) var tabs: NSTabView?
    private(set) var languageTable: NSTableView?
    private(set) var scriptTable: NSTableView?
    private(set) var inputTable: NSTableView?
    /// The layouts' indices into `InputSource.all`, in the order shown (those that are on first when sorted so).
    private var inputOrder: [Int] = Array(InputSource.all.indices)
    private(set) var controls: [String: NSControl] = [:]
    private(set) var regionPopUps: [NSPopUpButton] = []
    private var samples: [String: SampleBox] = [:]

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = InternationalModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        let (tv, pages) = makeTabs(on: c, frame: [35, 93, 555, 410], labels: ["Language", "Date", "Time", "Numbers", "Input Menu"])
        tabs = tv
        buildLanguage(pages[0]); buildDate(pages[1]); buildTime(pages[2]); buildNumbers(pages[3]); buildInput(pages[4])
        refresh()
        return c
    }

    // MARK: Building

    private func list(_ p: PaneCanvas, _ r: [CGFloat], rowHeight: CGFloat, header: Bool, columns: [(String, String, CGFloat)],
                      scroller: Bool) -> NSTableView {
        let scroll = NSScrollView(frame: .zero)
        scroll.hasVerticalScroller = scroller
        scroll.borderType = .bezelBorder
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        let t = NSTableView(frame: .zero)
        t.rowHeight = rowHeight
        t.intercellSpacing = NSSize(width: 0, height: 0)
        if !header { t.headerView = nil }
        if let h = t.headerView { h._sortedColumnOverlapsFrame = true }
        t.dataSource = self
        t.delegate = self
        for (id, title, w) in columns {
            let col = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(id))
            col.title = title
            col.width = w
            col.minWidth = 20
            let cell = NSTextFieldCell(textCell: "")
            cell.font = NSFont.systemFont(ofSize: 13)
            col.dataCell = cell
            col.isEditable = false
            t.addTableColumn(col)
        }
        p.place(scroll, r)
        scroll.documentView = t
        return t
    }

    private func bold(_ p: PaneCanvas, _ s: String, _ r: [CGFloat], alignment: NSTextAlignment = .left) {
        p.label(s, r, alignment: alignment).font = NSFont.boldSystemFont(ofSize: 13)
    }

    private func id(_ c: NSControl, _ name: String) { c.identifier = NSUserInterfaceItemIdentifier(name); controls[name] = c }

    private func popUp(_ p: PaneCanvas, _ name: String, _ titles: [String], _ r: [CGFloat]) {
        let pop = p.popUp(titles, selected: 0, r)
        pop.target = self
        pop.action = Selector("choiceChanged:")
        id(pop, name)
    }

    private func check(_ p: PaneCanvas, _ name: String, _ title: String, _ r: [CGFloat]) {
        id(p.checkbox(title, on: false, r, target: self, action: Selector("choiceChanged:")), name)
    }

    private func radio(_ p: PaneCanvas, _ name: String, _ title: String, _ r: [CGFloat]) {
        id(p.radio(title, on: false, r, target: self, action: Selector("choiceChanged:")), name)
    }

    private func field(_ p: PaneCanvas, _ name: String, _ r: [CGFloat]) {
        let f = NSTextField(frame: .zero)
        f.isEditable = true
        f.isBezeled = true
        f.font = NSFont.systemFont(ofSize: 13)
        f.target = self
        f.action = Selector("choiceChanged:")
        id(f, name)
        p.place(f, r)
    }

    private func regionPopUp(_ p: PaneCanvas) {
        p.label("Region:", [150, 142, 92, 16], alignment: .right)
        let pop = p.popUp(Region.all.map(\.name), selected: 0, [250, 139, 181, 22])
        pop.target = self
        pop.action = Selector("regionChanged:")
        regionPopUps.append(pop)
    }

    private func buildLanguage(_ p: PaneCanvas) {
        p.label("Languages:", [109, 136, 100, 16])
        languageTable = list(p, [108, 153, 170, 140], rowHeight: 23, header: false, columns: [("language", "Language", 140)], scroller: true)
        languageTable?.registerForDraggedTypes([Self.dragType])
        p.label("Drag languages into your preferred", [295, 150, 250, 16])
        p.label("order for use in application menus and", [295, 169, 250, 16])
        p.label("dialogs.", [295, 187, 250, 16])
        p.place(NSButton(title: "Edit\u{2026}", target: self, action: Selector("editLanguages:")), [293, 271, 71, 23])
        p.separator([69, 309, 477, 1])
        p.label("Script:", [109, 324, 100, 16])
        scriptTable = list(p, [108, 342, 170, 135], rowHeight: 19, header: false, columns: [("script", "Script", 140)], scroller: true)
        p.label("Select a set of text behaviors for each", [295, 340, 250, 16])
        p.label("script.", [295, 358, 250, 16])
        p.label("Behaviors:", [295, 383, 70, 16], alignment: .right)
        popUp(p, "behavior", InternationalModel.behaviors, [369, 379, 155, 22])
        for (i, s) in ["These affect sort order, case conversion,", "and word definitions for the selected", "script."].enumerated() {
            p.label(s, [295, CGFloat(433 + i * 14), 250, 14], size: 11)
        }
    }

    private func buildDate(_ p: PaneCanvas) {
        regionPopUp(p)
        p.separator([310, 177, 1, 219])
        bold(p, "Long Date", [112, 176, 150, 16])
        bold(p, "Short Date", [340, 176, 150, 16])
        p.label("Prefix:", [150, 207, 82, 16], alignment: .right)
        field(p, "datePrefix", [244, 201, 36, 23])
        for i in 0..<4 {
            let y = CGFloat(231 + i * 33)
            popUp(p, "dateElement\(i)", DateElement.titles, [111, y + 3, 121, 22])
            field(p, "dateSeparator\(i)", [244, y + 1, 36, 23])
        }
        check(p, "longZero", "Leading zero for day", [110, 372, 190, 18])
        popUp(p, "shortOrder", ShortDateOrder.titles, [341, 204, 175, 22])
        p.label("Separator:", [340, 243, 74, 16], alignment: .right)
        field(p, "shortSeparator", [413, 238, 21, 23])
        check(p, "shortZeroDay", "Leading zero for day", [339, 280, 190, 18])
        check(p, "shortZeroMonth", "Leading zero for month", [339, 304, 190, 18])
        check(p, "century", "Show century", [339, 328, 190, 18])
        let box = SampleBox(frame: .zero, lineCount: 3)
        p.place(box, [160, 408, 301, 75])
        samples["date"] = box
    }

    private func buildTime(_ p: PaneCanvas) {
        regionPopUp(p)
        p.separator([310, 177, 1, 136])
        radio(p, "hour24", "24-hour clock", [144, 180, 160, 18])
        radio(p, "hour12", "12-hour clock", [144, 204, 160, 18])
        p.label("Noon & midnight:", [165, 229, 130, 16])
        radio(p, "noon0", "0:00", [200, 250, 100, 18])
        radio(p, "noon12", "12:00", [200, 274, 100, 18])
        p.label("Before Noon:", [320, 182, 102, 16], alignment: .right)
        field(p, "before", [429, 176, 50, 23])
        p.label("After Noon:", [320, 216, 102, 16], alignment: .right)
        field(p, "after", [429, 210, 50, 23])
        p.label("Separator:", [320, 252, 102, 16], alignment: .right)
        field(p, "timeSeparator", [429, 245, 20, 23])
        check(p, "hourZero", "Use leading zero for hour", [339, 287, 220, 18])
        let box = SampleBox(frame: .zero, lineCount: 1)
        p.place(box, [182, 325, 256, 46])
        samples["time"] = box
    }

    private func buildNumbers(_ p: PaneCanvas) {
        regionPopUp(p)
        p.separator([228, 177, 1, 130])
        p.separator([399, 177, 1, 130])
        bold(p, "Separators", [72, 176, 160, 16], alignment: .center)
        bold(p, "Currency", [236, 176, 160, 16], alignment: .center)
        bold(p, "Measurement System", [405, 176, 160, 16], alignment: .center)
        p.label("Decimal:", [72, 209, 74, 16], alignment: .right)
        popUp(p, "decimal", [".", ","], [154, 205, 41, 22])
        p.label("Thousands:", [62, 247, 84, 16], alignment: .right)
        popUp(p, "thousands", [",", ".", " ", "None"], [154, 242, 41, 22])
        p.label("Symbol:", [236, 209, 75, 16], alignment: .right)
        field(p, "currency", [315, 205, 55, 24])
        radio(p, "currencyBefore", "Before number", [256, 244, 150, 18])
        radio(p, "currencyAfter", "After number", [256, 268, 150, 18])
        radio(p, "standard", "Standard", [453, 205, 120, 18])
        radio(p, "metric", "Metric", [453, 229, 120, 18])
        let box = SampleBox(frame: .zero, lineCount: 1)
        p.place(box, [192, 323, 255, 46])
        samples["number"] = box
    }

    private func buildInput(_ p: PaneCanvas) {
        for (i, s) in ["Turn on the keyboard layouts and input methods to appear",
                       "in the Input Menu. The menu appears when more than one",
                       "is enabled."].enumerated() {
            p.label(s, [117, CGFloat(137 + i * 16), 400, 16])
        }
        let t = list(p, [115, 189, 388, 261], rowHeight: 20, header: true,
                     columns: [("on", "On", 33), ("name", "Name", 163), ("type", "Input type", 166)], scroller: true)
        inputTable = t
        t.cornerView = nil   // the header strip goes on over the scroller, as international-5 shows
        // As `international-5`: titles at the left, the list sorted by On (the ones that are on first).
        for col in t.tableColumns { col.headerCell.alignment = .left }
        if let on = t.tableColumns.first {
            let prototype = NSSortDescriptor(keyPath: \InputSortKey.on, ascending: true)
            on.sortDescriptorPrototype = prototype
            t.sortDescriptors = [prototype]
            t.highlightedTableColumn = on
        }
        p.place(NSButton(title: "Options\u{2026}", target: self, action: Selector("inputOptions:")), [414, 461, 89, 23])
    }

    // MARK: Model to views

    func refresh() {
        func pop(_ n: String) -> NSPopUpButton? { controls[n] as? NSPopUpButton }
        func btn(_ n: String) -> NSButton? { controls[n] as? NSButton }
        func fld(_ n: String) -> NSTextField? { controls[n] as? NSTextField }
        let i = Region.all.firstIndex { $0.id == model.region } ?? 0
        for r in regionPopUps { r.selectItem(at: i) }
        pop("behavior")?.selectItem(at: model.behavior)
        fld("datePrefix")?.stringValue = model.date.prefix
        for k in 0..<4 {
            pop("dateElement\(k)")?.selectItem(at: model.date.elements[k].rawValue)
            fld("dateSeparator\(k)")?.stringValue = model.date.separators[k]
        }
        btn("longZero")?.state = model.date.longLeadingZeroDay ? .on : .off
        pop("shortOrder")?.selectItem(at: model.date.shortOrder.rawValue)
        fld("shortSeparator")?.stringValue = model.date.shortSeparator
        btn("shortZeroDay")?.state = model.date.shortLeadingZeroDay ? .on : .off
        btn("shortZeroMonth")?.state = model.date.shortLeadingZeroMonth ? .on : .off
        btn("century")?.state = model.date.shortCentury ? .on : .off
        btn("hour24")?.state = model.time.hour24 ? .on : .off
        btn("hour12")?.state = model.time.hour24 ? .off : .on
        btn("noon0")?.state = model.time.noonAsTwelve ? .off : .on
        btn("noon12")?.state = model.time.noonAsTwelve ? .on : .off
        btn("noon0")?.isEnabled = !model.time.hour24
        btn("noon12")?.isEnabled = !model.time.hour24
        fld("before")?.stringValue = model.time.beforeNoon
        fld("after")?.stringValue = model.time.afterNoon
        fld("timeSeparator")?.stringValue = model.time.separator
        btn("hourZero")?.state = model.time.leadingZeroHour ? .on : .off
        pop("decimal")?.selectItem(at: model.numbers.decimal == "," ? 1 : 0)
        pop("thousands")?.selectItem(at: ["," : 0, "." : 1, " " : 2][model.numbers.thousands] ?? (model.numbers.thousands.isEmpty ? 3 : 2))
        fld("currency")?.stringValue = model.numbers.currency
        btn("currencyBefore")?.state = model.numbers.currencyAfter ? .off : .on
        btn("currencyAfter")?.state = model.numbers.currencyAfter ? .on : .off
        btn("standard")?.state = model.numbers.metric ? .off : .on
        btn("metric")?.state = model.numbers.metric ? .on : .off
        samples["date"]?.set([model.date.long(), model.date.long(abbreviated: true), model.date.short()])
        samples["time"]?.set(["\(model.time.format(hour: 0, minute: 34))        \(model.time.format(hour: 16, minute: 56))"])
        samples["number"]?.set([model.numbers.money(1234.56)])
        languageTable?.reloadData()
        scriptTable?.reloadData()
        reorderInputs()
        inputTable?.reloadData()
        scriptTable?.selectRowIndexes(IndexSet(integer: model.script), byExtendingSelection: false)
    }

    func save() { model.write(to: store) }

    public func selectTab(_ index: Int) { tabs?.selectTabViewItem(at: index) }

    // MARK: Actions

    @IBAction public func regionChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton else { return }
        model.setRegion(Region.all[p.indexOfSelectedItem].id)
        refresh()
        save()
    }

    /// One action for the format controls: each says what it is by its identifier.
    @IBAction public func choiceChanged(_ sender: Any?) {
        guard let c = sender as? NSControl, let name = c.identifier?.rawValue else { return }
        let on = (c as? NSButton)?.state == .on
        let text = (c as? NSTextField)?.stringValue ?? ""
        let index = (c as? NSPopUpButton)?.indexOfSelectedItem ?? 0
        switch name {
        case "behavior": model.behavior = index
        case "datePrefix": model.date.prefix = text
        case "longZero": model.date.longLeadingZeroDay = on
        case "shortOrder": model.date.shortOrder = ShortDateOrder(rawValue: index) ?? .monthDayYear
        case "shortSeparator": model.date.shortSeparator = text
        case "shortZeroDay": model.date.shortLeadingZeroDay = on
        case "shortZeroMonth": model.date.shortLeadingZeroMonth = on
        case "century": model.date.shortCentury = on
        case "hour24": model.time.hour24 = true
        case "hour12": model.time.hour24 = false
        case "noon0": model.time.noonAsTwelve = false
        case "noon12": model.time.noonAsTwelve = true
        case "before": model.time.beforeNoon = text
        case "after": model.time.afterNoon = text
        case "timeSeparator": model.time.separator = text
        case "hourZero": model.time.leadingZeroHour = on
        case "decimal": model.numbers.decimal = index == 1 ? "," : "."
        case "thousands": model.numbers.thousands = [",", ".", " ", ""][index]
        case "currency": model.numbers.currency = text
        case "currencyBefore": model.numbers.currencyAfter = false
        case "currencyAfter": model.numbers.currencyAfter = true
        case "standard": model.numbers.metric = false
        case "metric": model.numbers.metric = true
        default:
            if name.hasPrefix("dateElement"), let k = Int(name.dropFirst("dateElement".count)) {
                model.date.elements[k] = DateElement(rawValue: index) ?? .none
            } else if name.hasPrefix("dateSeparator"), let k = Int(name.dropFirst("dateSeparator".count)) {
                model.date.separators[k] = text
            } else { return }
        }
        refresh()
        save()
    }

    @IBAction public func editLanguages(_ sender: Any?) {}
    @IBAction public func inputOptions(_ sender: Any?) {}

    @IBAction public func inputToggled(_ sender: Any?) {
        guard let b = sender as? NSButton, InputSource.all.indices.contains(b.tag) else { return }
        model.setInput(InputSource.all[b.tag].name, enabled: b.state == .on)
        inputTable?.reloadData()
        save()
    }

    // MARK: Tables

    public func numberOfRows(in tableView: NSTableView) -> Int {
        if tableView === languageTable { return model.languages.count }
        if tableView === scriptTable { return InternationalModel.scripts.count }
        return InputSource.all.count
    }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        if tableView === languageTable { return model.languages.indices.contains(row) ? Language.name(model.languages[row]) : nil }
        if tableView === scriptTable { return InternationalModel.scripts[row] }
        guard inputOrder.indices.contains(row) else { return nil }
        let source = InputSource.all[inputOrder[row]]
        return tableColumn?.identifier.rawValue == "type" ? source.type : source.name
    }

    /// Those that are on first (or last, when the sort is reversed), the rest in their own order.
    func reorderInputs() {
        let ascending = inputTable?.sortDescriptors.first?.ascending ?? true
        let all = Array(InputSource.all.indices)
        let on = all.filter { model.isEnabled(InputSource.all[$0].name) }
        let off = all.filter { !model.isEnabled(InputSource.all[$0].name) }
        inputOrder = ascending ? on + off : off + on
    }

    public func tableView(_ tableView: NSTableView, sortDescriptorsDidChange oldDescriptors: [NSSortDescriptor]) {
        guard tableView === inputTable else { return }
        reorderInputs()
        tableView.reloadData()
    }

    public func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard tableView === inputTable, inputOrder.indices.contains(row) else { return nil }
        let index = inputOrder[row]
        let source = InputSource.all[index]
        switch tableColumn?.identifier.rawValue {
        case "on":
            let b = NSButton(checkboxWithTitle: "", target: self, action: Selector("inputToggled:"))
            b.tag = index
            let on = model.isEnabled(source.name)
            b.state = on ? .on : .off
            // The last one on cannot be turned off, and its box says so (international-5's U.S.).
            b.isEnabled = !(on && model.enabledInputs.count == 1)
            return InputCheckCell(box: b)
        case "name":
            return InputNameCell(source.name)
        default:
            return nil
        }
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        guard let t = notification.object as? NSTableView, t === scriptTable, t.selectedRow >= 0 else { return }
        model.script = t.selectedRow
        save()
    }

    // Dragging a language up or down the list.

    public func tableView(_ tableView: NSTableView, writeRowsWith rowIndexes: IndexSet, to pboard: NSPasteboard) -> Bool {
        guard tableView === languageTable, let row = rowIndexes.first else { return false }
        return pboard.setString(String(row), forType: Self.dragType)
    }

    public func tableView(_ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
                          proposedDropOperation dropOperation: NSTableView.DropOperation) -> NSDragOperation {
        guard tableView === languageTable else { return [] }
        tableView.setDropRow(row, dropOperation: .above)
        return .move
    }

    public func tableView(_ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int,
                          dropOperation: NSTableView.DropOperation) -> Bool {
        guard tableView === languageTable, let s = info.draggingPasteboard.string(forType: Self.dragType), let from = Int(s) else { return false }
        model.moveLanguage(from: from, to: row)
        refresh()
        save()
        return true
    }
}

/// A cell that holds a check box in the middle of its column (`international-5`).
@MainActor
final class InputCheckCell: NSView {
    let box: NSButton

    init(box: NSButton) {
        self.box = box
        super.init(frame: .zero)
        addSubview(box)
    }
    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        box.sizeToFit()
        let s = box.frame.size
        // One pixel right of the middle: the box's left edge is at 125 in international-5.
        box.frame = NSRect(x: ((newSize.width - s.width) / 2).rounded() + 1, y: ((newSize.height - s.height) / 2).rounded(),
                           width: s.width, height: s.height)
    }
}

/// A layout's flag and name: the flag 13 by 11 at the cell's left, the name 18 px in.
@MainActor
final class InputNameCell: NSView {
    private let name: String
    private let label: NSTextField

    init(_ name: String) {
        self.name = name
        label = NSTextField(labelWithString: name)
        super.init(frame: .zero)
        label.font = NSFont.systemFont(ofSize: 13)
        addSubview(label)
    }
    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        label.frame = NSRect(x: 17, y: ((newSize.height - 16) / 2).rounded(), width: max(0, newSize.width - 17), height: 16)
    }

    override func draw(_ dirtyRect: NSRect) {
        InputFlags.draw(name, in: NSRect(x: 0, y: ((bounds.height - 11) / 2).rounded() , width: 13, height: 11))
    }
}

/// What the Input Menu list is sorted by (a key path's root: the list sorts itself, in `reorderInputs`).
final class InputSortKey: NSObject {
    var on = 0
}
