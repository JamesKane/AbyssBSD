// SPDX-License-Identifier: BSD-2-Clause
//
// Date & Time (PHASE6 S2), laid out from the references `timedate-1` to
// `timedate-4`: the date and the time with an analogue clock, the time zone by
// a pop-up of cities over a map, the network time server, and the menu bar
// clock.
//
// The clock and the zone are the system's, so they go to `settings-helper` as
// typed plans (`setTime`, `setTimeZone`) and only while the padlock is open
// (`isUnlocked`); the model decides what to send and a closure sends it, so a
// test never opens a socket. The menu bar clock's choices and the network
// time settings are the user's and are kept in the defaults. Network time has
// no plan yet: its checkbox and server are kept, and Set Time Now says so.

@_spi(Otorongo) import AppKit
import Foundation
import OtoIPC
import PrefPaneKit

public enum DateTimeKeys {
    public static let showClock = "MenuBarClockShow"
    public static let analog = "MenuBarClockIsAnalog"
    public static let seconds = "MenuBarClockSeconds"
    public static let ampm = "MenuBarClockAMPM"
    public static let weekday = "MenuBarClockWeekday"
    public static let flash = "MenuBarClockFlashSeparators"
    public static let hour24 = "MenuBarClock24Hour"
    public static let useNetworkTime = "NetworkTimeEnabled"
    public static let networkServer = "NetworkTimeServer"      // index into `DateTimeModel.servers`
}

/// How a pane sends a plan to the helper: the real one is `SettingsClient`; a test passes its own.
public typealias PlanSender = (SettingsPlan) throws -> (HelperStatus, String)

public struct DateTimeModel {
    public static let servers = ["Apple Americas/U.S. (time.apple.com)", "Apple Asia (time.asia.apple.com)",
                                 "Apple Europe (time.euro.apple.com)"]
    /// The pop-up of cities: its words and the zone each is in.
    public static let cities: [(name: String, zone: String)] = [
        ("Cupertino \u{2013} U.S.", "America/Los_Angeles"), ("Los Angeles \u{2013} U.S.", "America/Los_Angeles"),
        ("Denver \u{2013} U.S.", "America/Denver"), ("Chicago \u{2013} U.S.", "America/Chicago"),
        ("New York \u{2013} U.S.", "America/New_York"), ("Anchorage \u{2013} U.S.", "America/Anchorage"),
        ("Honolulu \u{2013} U.S.", "Pacific/Honolulu"), ("Vancouver \u{2013} Canada", "America/Vancouver"),
        ("Toronto \u{2013} Canada", "America/Toronto"), ("Mexico City \u{2013} Mexico", "America/Mexico_City"),
        ("S\u{00E3}o Paulo \u{2013} Brazil", "America/Sao_Paulo"), ("Buenos Aires \u{2013} Argentina", "America/Argentina/Buenos_Aires"),
        ("Reykjavik \u{2013} Iceland", "Atlantic/Reykjavik"), ("London \u{2013} U.K.", "Europe/London"),
        ("Dublin \u{2013} Ireland", "Europe/Dublin"), ("Paris \u{2013} France", "Europe/Paris"),
        ("Berlin \u{2013} Germany", "Europe/Berlin"), ("Madrid \u{2013} Spain", "Europe/Madrid"),
        ("Rome \u{2013} Italy", "Europe/Rome"), ("Amsterdam \u{2013} Netherlands", "Europe/Amsterdam"),
        ("Stockholm \u{2013} Sweden", "Europe/Stockholm"), ("Athens \u{2013} Greece", "Europe/Athens"),
        ("Moscow \u{2013} Russia", "Europe/Moscow"), ("Cairo \u{2013} Egypt", "Africa/Cairo"),
        ("Nairobi \u{2013} Kenya", "Africa/Nairobi"), ("Johannesburg \u{2013} South Africa", "Africa/Johannesburg"),
        ("Tehran \u{2013} Iran", "Asia/Tehran"), ("Dubai \u{2013} U.A.E.", "Asia/Dubai"),
        ("Karachi \u{2013} Pakistan", "Asia/Karachi"), ("Delhi \u{2013} India", "Asia/Kolkata"),
        ("Bangkok \u{2013} Thailand", "Asia/Bangkok"), ("Singapore \u{2013} Singapore", "Asia/Singapore"),
        ("Hong Kong \u{2013} China", "Asia/Hong_Kong"), ("Shanghai \u{2013} China", "Asia/Shanghai"),
        ("Seoul \u{2013} South Korea", "Asia/Seoul"), ("Tokyo \u{2013} Japan", "Asia/Tokyo"),
        ("Sydney \u{2013} Australia", "Australia/Sydney"), ("Melbourne \u{2013} Australia", "Australia/Melbourne"),
        ("Auckland \u{2013} New Zealand", "Pacific/Auckland"),
    ]
    public static let monthNames = ["January", "February", "March", "April", "May", "June", "July", "August",
                                    "September", "October", "November", "December"]

    // The clock the user is setting.
    public private(set) var year = 2004, month = 1, day = 1
    public private(set) var hour = 0, minute = 0, second = 0
    public private(set) var zone: String
    /// What the system's zone was when the pane was made, to tell whether the zone was changed.
    public private(set) var originalZone: String
    /// The date or the time was edited since it was read or saved.
    public private(set) var clockEdited = false

    // The user's own.
    public var useNetworkTime = false
    public var server = 0
    public var showClock = true
    public var analog = false
    public var showSeconds = false
    public var showAMPM = true
    public var showWeekday = true
    public var flashSeparators = false
    public var hour24 = false

    public init(_ store: PreferenceStore, now: Date, zone: String) {
        self.zone = zone
        originalZone = zone
        useNetworkTime = store.bool(DateTimeKeys.useNetworkTime, default: false)
        server = min(max(store.int(DateTimeKeys.networkServer, default: 0), 0), Self.servers.count - 1)
        showClock = store.bool(DateTimeKeys.showClock, default: true)
        analog = store.bool(DateTimeKeys.analog, default: false)
        showSeconds = store.bool(DateTimeKeys.seconds, default: false)
        showAMPM = store.bool(DateTimeKeys.ampm, default: true)
        showWeekday = store.bool(DateTimeKeys.weekday, default: true)
        flashSeparators = store.bool(DateTimeKeys.flash, default: false)
        hour24 = store.bool(DateTimeKeys.hour24, default: false)
        read(now)
    }

    public func write(to store: PreferenceStore) {
        store.set(useNetworkTime, for: DateTimeKeys.useNetworkTime)
        store.set(server, for: DateTimeKeys.networkServer)
        store.set(showClock, for: DateTimeKeys.showClock)
        store.set(analog, for: DateTimeKeys.analog)
        store.set(showSeconds, for: DateTimeKeys.seconds)
        store.set(showAMPM, for: DateTimeKeys.ampm)
        store.set(showWeekday, for: DateTimeKeys.weekday)
        store.set(flashSeparators, for: DateTimeKeys.flash)
        store.set(hour24, for: DateTimeKeys.hour24)
    }

    var calendar: Calendar {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(identifier: zone) ?? TimeZone(secondsFromGMT: 0)!
        return c
    }

    /// Read the date and the time off `date`, in the chosen zone (Revert).
    public mutating func read(_ date: Date) {
        let c = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
        year = c.year ?? 2004; month = c.month ?? 1; day = c.day ?? 1
        hour = c.hour ?? 0; minute = c.minute ?? 0; second = c.second ?? 0
        clockEdited = false
    }

    // MARK: Editing

    public static func daysIn(month: Int, year: Int) -> Int {
        switch month {
        case 2: return (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 ? 29 : 28
        case 4, 6, 9, 11: return 30
        default: return 31
        }
    }

    /// 0 is Sunday.
    public static func weekday(year: Int, month: Int, day: Int) -> Int {
        let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4]
        let y = month < 3 ? year - 1 : year
        return (y + y / 4 - y / 100 + y / 400 + t[month - 1] + day) % 7
    }

    public mutating func setDate(year y: Int, month m: Int, day d: Int) {
        year = min(max(y, 1970), 2037)
        month = min(max(m, 1), 12)
        day = min(max(d, 1), Self.daysIn(month: month, year: year))
        clockEdited = true
    }

    public mutating func stepMonth(_ by: Int) {
        let n = (year * 12 + month - 1) + by
        setDate(year: n / 12, month: n % 12 + 1, day: day)
    }

    public mutating func stepYear(_ by: Int) { setDate(year: year + by, month: month, day: day) }

    public mutating func setTime(hour h: Int, minute m: Int, second s: Int) {
        hour = min(max(h, 0), 23); minute = min(max(m, 0), 59); second = min(max(s, 0), 59)
        clockEdited = true
    }

    /// One minute up or down, the hour untouched (the stepper).
    public mutating func stepMinute(_ by: Int) {
        setTime(hour: hour, minute: ((minute + by) % 60 + 60) % 60, second: second)
    }

    /// `16 : 21 : 00`, or `16:21`, as the time field takes it: nil if it is not a time.
    public static func parseTime(_ s: String) -> (Int, Int, Int)? {
        let parts = s.split(whereSeparator: { !$0.isNumber }).compactMap { Int($0) }
        guard parts.count >= 2, parts.count <= 3, parts[0] < 24, parts[1] < 60 else { return nil }
        let sec = parts.count == 3 ? parts[2] : 0
        return sec < 60 ? (parts[0], parts[1], sec) : nil
    }

    public var timeText: String { String(format: "%02d : %02d : %02d", hour, minute, second) }
    public var isPM: Bool { hour >= 12 }

    public mutating func setZone(_ id: String) { zone = id }

    public var zoneChanged: Bool { zone != originalZone }

    public static func cityIndex(zone: String) -> Int { cities.firstIndex { $0.zone == zone } ?? 0 }

    /// The zone's short name now (`PDT`).
    public func zoneAbbreviation(at date: Date) -> String {
        TimeZone(identifier: zone)?.abbreviation(for: date) ?? zone
    }

    /// The date and time as an instant in the chosen zone.
    public var instant: Date? {
        calendar.date(from: DateComponents(year: year, month: month, day: day, hour: hour, minute: minute, second: second))
    }

    /// What Save sends: the zone if it changed, then the clock if it was edited (in the new zone).
    public func plans() -> [SettingsPlan] {
        var out: [SettingsPlan] = []
        if zoneChanged, PlanWire.isValidTimeZone(zone) { out.append(.setTimeZone(zone)) }
        if clockEdited, let t = instant { out.append(.setTime(epochSeconds: Int64(t.timeIntervalSince1970.rounded()))) }
        return out
    }

    /// The zone was applied by the helper: it is the system's now.
    public mutating func zoneApplied() { originalZone = zone }
    public mutating func clockApplied() { clockEdited = false }
}

@MainActor
@Responder
public final class DateTimePane: NSPreferencePane, PaneTabSelecting {
    public static let height: CGFloat = 507 - 79
    public private(set) var model: DateTimeModel
    public let store: PreferenceStore
    /// The last thing the helper said, or the pane's own refusal.
    public private(set) var status = ""
    private let sender: PlanSender
    private let now: () -> Date
    private(set) var tabs: NSTabView?
    private(set) var calendarView: CalendarView?
    private(set) var clockView: ClockView?
    private(set) var timeField: NSTextField?
    private(set) var stepper: NSStepper?
    private(set) var cityPopUp: NSPopUpButton?
    private(set) var zoneLabel: NSTextField?
    private(set) var monthLabel: NSTextField?
    private(set) var yearLabel: NSTextField?
    private(set) var pmLabel: NSTextField?
    private(set) var networkBox: NSButton?
    private(set) var serverPopUp: NSPopUpButton?
    private(set) var clockControls: [String: NSControl] = [:]
    private(set) var lockedControls: [NSControl] = []
    private(set) var strip: PaneLockStrip?
    private(set) lazy var padlock = PanePadlock(pane: self, service: padlockService, key: key)
    private let padlockService: any PadlockService
    private let key: SettingsKey
    private var arrows: [ArrowButton] = []

    /// Without a `sender` the changes go to the helper, with the padlock's key.
    public init(store: PreferenceStore = PreferenceStore(), sender: PlanSender? = nil, padlock service: any PadlockService = HelperPadlock(),
                now: @escaping () -> Date = Date.init, timeZone: String = TimeZone.current.identifier,
                startsUnlocked: Bool = false) {
        self.store = store
        let key = SettingsKey()
        self.key = key
        padlockService = service
        self.sender = sender ?? { try SettingsClient.request($0, key: key.bytes) }
        self.now = now
        model = DateTimeModel(store, now: now(), zone: timeZone)
        super.init()
        isUnlocked = startsUnlocked
    }

    public override var needsPadlock: Bool { true }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        let (tv, pages) = makeTabs(on: c, frame: [34, 86, 553, 365], labels: ["Date & Time", "Time Zone", "Network Time", "Menu Bar Clock"])
        tabs = tv
        buildDatePage(pages[0])
        buildZonePage(pages[1])
        buildNetworkPage(pages[2])
        buildClockPage(pages[3])
        let s = PaneLockStrip(frame: .zero)
        s.onToggle = { [weak self, weak s] in if let s { self?.padlock.clicked(in: s) } }
        c.place(s, [39, 469, 420, 24])
        strip = s
        refresh()
        unlockedDidChange()
        return c
    }

    private func bold(_ page: PaneCanvas, _ text: String, _ r: [CGFloat]) {
        let t = page.label(text, r, alignment: .center)
        t.font = NSFont.boldSystemFont(ofSize: 13)
    }

    private func buildDatePage(_ p: PaneCanvas) {
        bold(p, "Today\u{2019}s Date", [122, 129, 160, 16])
        bold(p, "Current Time", [341, 129, 160, 16])
        monthLabel = p.label("", [160, 153, 78, 14], alignment: .center)
        yearLabel = p.label("", [160, 173, 78, 14], alignment: .center)
        for (i, y) in [152, 152, 173, 173].enumerated() {
            let a = ArrowButton(frame: .zero)
            a.pointsRight = i % 2 == 1
            let id = ["monthBack", "monthForward", "yearBack", "yearForward"][i]
            a.onPress = { [weak self] in self?.arrowPressed(id) }
            p.place(a, [i % 2 == 0 ? 139 : 247, CGFloat(y), 15, 15])
            arrows.append(a)
        }
        let cal = CalendarView(frame: .zero)
        cal.onPick = { [weak self] d in self?.dayPicked(d) }
        p.place(cal, [139, 208, 121, 104])
        calendarView = cal
        let f = NSTextField(frame: .zero)
        f.isEditable = true
        f.isBezeled = true
        f.alignment = .center
        f.usesSquareBezel = true
        f.font = NSFont.systemFont(ofSize: 13)
        f.target = self
        f.action = Selector("timeTyped:")
        p.place(f, [382, 155, 80, 22])
        timeField = f
        let st = NSStepper(frame: .zero)
        st.minValue = -1000; st.maxValue = 1000; st.valueWraps = false; st.autorepeat = false
        st.target = self
        st.action = Selector("timeStepped:")
        p.place(st, [464, 154, 15, 24])
        stepper = st
        let clock = ClockView(frame: .zero)
        p.place(clock, [361, 203, 120, 120])
        clockView = clock
        pmLabel = p.label("PM", [455, 309, 30, 14], size: 11)
        let revert = NSButton(title: "Revert", target: self, action: Selector("revert:"))
        p.place(revert, [230, 343, 72, 23])
        let save = NSButton(title: "Save", target: self, action: Selector("save:"))
        p.place(save, [314, 343, 72, 23])
        p.label("To set date and time formats, use International preferences.", [112, 377, 400, 14], size: 11, alignment: .center)
        let intl = NSButton(title: "Open International", target: self, action: Selector("openInternational:"))
        p.place(intl, [234, 412, 146, 23])
        lockedControls += [f, st, revert, save]
    }

    private func buildZonePage(_ p: PaneCanvas) {
        p.label("Click your part of the world, then choose a city from the pop-up menu.", [100, 125, 420, 14], size: 11, alignment: .center)
        p.place(WorldMapView(frame: .zero), [139, 162, 352, 191])
        p.label("Time Zone:", [131, 363, 90, 16], alignment: .right)
        zoneLabel = p.label("", [233, 363, 80, 16])
        p.label("Closest City:", [131, 391, 90, 16], alignment: .right)
        let pop = p.popUp(DateTimeModel.cities.map(\.name), selected: DateTimeModel.cityIndex(zone: model.zone), [235, 387, 260, 22])
        pop.target = self
        pop.action = Selector("cityChosen:")
        cityPopUp = pop
        lockedControls.append(pop)
    }

    private func buildNetworkPage(_ p: PaneCanvas) {
        networkBox = p.checkbox("Use a network time server", on: model.useNetworkTime, [63, 136, 300, 18],
                                target: self, action: Selector("networkChanged:"))
        p.label("NTP Server:", [131, 198, 77, 16], alignment: .right)
        let pop = p.popUp(DateTimeModel.servers, selected: model.server, [214, 196, 275, 22])
        pop.target = self
        pop.action = Selector("serverChosen:")
        serverPopUp = pop
        p.place(NSButton(title: "Set Time Now", target: self, action: Selector("setTimeNow:")), [440, 358, 114, 23])
    }

    private func buildClockPage(_ p: PaneCanvas) {
        clockControls["showClock"] = p.checkbox("Show the date and time in the menu bar", on: model.showClock, [154, 150, 330, 18],
                                                target: self, action: Selector("clockOptionChanged:"))
        p.label("View as:", [150, 175, 105, 16], alignment: .right)
        let pop = p.popUp(["Text", "Icon"], selected: model.analog ? 1 : 0, [264, 174, 92, 22])
        pop.target = self
        pop.action = Selector("clockOptionChanged:")
        clockControls["viewAs"] = pop
        let rows: [(String, String, Bool, CGFloat)] = [
            ("seconds", "Display the time with seconds", model.showSeconds, 201),
            ("ampm", "Show AM/PM", model.showAMPM, 223),
            ("weekday", "Show the day of the week", model.showWeekday, 245),
            ("flash", "Flash the time separators", model.flashSeparators, 267),
            ("hour24", "Use a 24-hour clock", model.hour24, 289),
        ]
        for (id, title, on, y) in rows {
            clockControls[id] = p.checkbox(title, on: on, [262, y - 1, 260, 18], target: self, action: Selector("clockOptionChanged:"))
        }
        for (id, c) in clockControls { c.identifier = NSUserInterfaceItemIdentifier(id) }
    }

    // MARK: State to views

    func refresh() {
        monthLabel?.stringValue = DateTimeModel.monthNames[model.month - 1]
        yearLabel?.stringValue = String(model.year)
        calendarView?.show(year: model.year, month: model.month, day: model.day)
        clockView?.set(hour: model.hour, minute: model.minute, second: model.second)
        timeField?.stringValue = model.timeText
        pmLabel?.stringValue = model.isPM ? "PM" : "AM"
        zoneLabel?.stringValue = model.zoneAbbreviation(at: model.instant ?? now())
        if let pop = cityPopUp {
            let i = DateTimeModel.cityIndex(zone: model.zone)
            // Keep the city the user chose when its zone is the same as another's.
            if DateTimeModel.cities[pop.indexOfSelectedItem].zone != model.zone { pop.selectItem(at: i) }
        }
        networkBox?.state = model.useNetworkTime ? .on : .off
        serverPopUp?.selectItem(at: model.server)
        (clockControls["showClock"] as? NSButton)?.state = model.showClock ? .on : .off
        (clockControls["viewAs"] as? NSPopUpButton)?.selectItem(at: model.analog ? 1 : 0)
        (clockControls["seconds"] as? NSButton)?.state = model.showSeconds ? .on : .off
        (clockControls["ampm"] as? NSButton)?.state = model.showAMPM ? .on : .off
        (clockControls["weekday"] as? NSButton)?.state = model.showWeekday ? .on : .off
        (clockControls["flash"] as? NSButton)?.state = model.flashSeparators ? .on : .off
        (clockControls["hour24"] as? NSButton)?.state = model.hour24 ? .on : .off
    }

    public override func unlockedDidChange() {
        for c in lockedControls { c.isEnabled = isUnlocked }
        for a in arrows { a.isEnabled = isUnlocked }
        calendarView?.isEnabled = isUnlocked
        strip?.isUnlocked = isUnlocked
    }

    public func selectTab(_ index: Int) { tabs?.selectTabViewItem(at: index) }

    // MARK: Actions

    func arrowPressed(_ id: String) {
        guard isUnlocked else { return }
        switch id {
        case "monthBack": model.stepMonth(-1)
        case "monthForward": model.stepMonth(1)
        case "yearBack": model.stepYear(-1)
        default: model.stepYear(1)
        }
        refresh()
    }

    func dayPicked(_ d: Int) {
        guard isUnlocked else { return }
        model.setDate(year: model.year, month: model.month, day: d)
        refresh()
    }

    @IBAction public func timeTyped(_ sender: Any?) {
        guard isUnlocked, let f = sender as? NSTextField else { return }
        if let (h, m, s) = DateTimeModel.parseTime(f.stringValue) { model.setTime(hour: h, minute: m, second: s) }
        refresh()
    }

    @IBAction public func timeStepped(_ sender: Any?) {
        guard isUnlocked, let s = sender as? NSStepper else { return }
        model.stepMinute(s.doubleValue > 0 ? 1 : -1)
        s.doubleValue = 0
        refresh()
    }

    @IBAction public func revert(_ sender: Any?) {
        model.read(now())
        status = ""
        refresh()
    }

    /// Send what was changed: the zone, then the clock. Stops at the first refusal and says why.
    @IBAction public func save(_ sender: Any?) {
        guard isUnlocked else { status = "Click the lock to make changes."; return }
        for plan in model.plans() {
            let (s, m) = send(plan)
            guard s == .done else { status = Self.say(s, m); return }
            switch plan {
            case .setTimeZone: model.zoneApplied()
            case .setTime: model.clockApplied()
            default: break
            }
        }
        status = "The date and time were saved."
        refresh()
    }

    @IBAction public func cityChosen(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton else { return }
        guard isUnlocked else { refresh(); return }
        let zone = DateTimeModel.cities[p.indexOfSelectedItem].zone
        // Keep the wall clock the user sees when only the zone changes: the time is the system's, the zone moves it.
        let instant = model.clockEdited ? nil : now()
        model.setZone(zone)
        if let i = instant { model.read(i) }
        // The zone goes to the system at once, as it did in Jaguar.
        if model.zoneChanged, PlanWire.isValidTimeZone(zone) {
            let (s, m) = send(.setTimeZone(zone))
            if s == .done { model.zoneApplied(); status = "The time zone was changed." } else { status = Self.say(s, m) }
        }
        refresh()
    }

    @IBAction public func networkChanged(_ sender: Any?) {
        model.useNetworkTime = (sender as? NSButton)?.state == .on
        model.write(to: store)
    }

    @IBAction public func serverChosen(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton else { return }
        model.server = p.indexOfSelectedItem
        model.write(to: store)
    }

    @IBAction public func setTimeNow(_ sender: Any?) {
        status = "Network time is not available yet."
    }

    @IBAction public func clockOptionChanged(_ sender: Any?) {
        guard let c = sender as? NSControl, let id = c.identifier?.rawValue else { return }
        let on = (c as? NSButton)?.state == .on
        switch id {
        case "showClock": model.showClock = on
        case "viewAs": model.analog = (c as? NSPopUpButton)?.indexOfSelectedItem == 1
        case "seconds": model.showSeconds = on
        case "ampm": model.showAMPM = on
        case "weekday": model.showWeekday = on
        case "flash": model.flashSeparators = on
        case "hour24": model.hour24 = on
        default: return
        }
        model.write(to: store)
    }

    @IBAction public func openInternational(_ sender: Any?) { openPane("international") }

    private func send(_ plan: SettingsPlan) -> (HelperStatus, String) {
        do {
            let answer = try sender(plan)
            if answer.0 == .locked { padlock.wasRefused() }
            return answer
        } catch { return (.failed, "The settings helper could not be reached.") }
    }

    static func say(_ s: HelperStatus, _ m: String) -> String {
        switch s {
        case .done: return m
        case .notPermitted: return "Not permitted: you must be an administrator."
        case .invalid, .denied: return "The request was not valid."
        case .locked: return "The lock has shut. Click it to make changes."
        case .failed: return m.isEmpty ? "The change failed." : "The change failed: \(m)"
        }
    }
}

// MARK: Pictures and small controls

/// A small square button with a triangle (the date's month and year arrows).
@MainActor
final class ArrowButton: NSView {
    var pointsRight = false
    var isEnabled = true { didSet { needsDisplay = true } }
    var onPress: () -> Void = {}
    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        let r = bounds.insetBy(dx: 0.5, dy: 0.5)
        NSColor(calibratedWhite: isEnabled ? 0.97 : 0.88, alpha: 1).setFill()
        r.fill()
        NSColor(calibratedWhite: 0.35, alpha: 1).setStroke()
        NSBezierPath(rect: r).stroke()
        let p = NSBezierPath()
        let cx = bounds.midX, cy = bounds.midY
        if pointsRight {
            p.move(to: NSPoint(x: cx - 2, y: cy - 4)); p.line(to: NSPoint(x: cx + 3, y: cy)); p.line(to: NSPoint(x: cx - 2, y: cy + 4))
        } else {
            p.move(to: NSPoint(x: cx + 2, y: cy - 4)); p.line(to: NSPoint(x: cx - 3, y: cy)); p.line(to: NSPoint(x: cx + 2, y: cy + 4))
        }
        p.close()
        NSColor(calibratedWhite: isEnabled ? 0.1 : 0.55, alpha: 1).setFill()
        p.fill()
    }

    override func mouseDown(with event: NSEvent) { if isEnabled { onPress() } }
}

/// The month as a grid of days (`timedate-1`): the day picked is lit.
@MainActor
final class CalendarView: NSView {
    var onPick: (Int) -> Void = { _ in }
    private(set) var year = 2004, month = 1, day = 1
    var isEnabled = true
    override var isFlipped: Bool { true }

    static let columnWidth: CGFloat = 17, rowHeight: CGFloat = 14, left: CGFloat = 1.5, top: CGFloat = 8

    func show(year: Int, month: Int, day: Int) {
        self.year = year; self.month = month; self.day = day
        needsDisplay = true
    }

    /// The row and column of a day of the month.
    static func cell(forDay d: Int, year: Int, month: Int) -> (row: Int, column: Int) {
        let first = DateTimeModel.weekday(year: year, month: month, day: 1)
        return ((first + d - 1) / 7, (first + d - 1) % 7)
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.white.setFill()
        bounds.fill()
        NSColor(calibratedWhite: 0.55, alpha: 1).setStroke()
        NSBezierPath(rect: bounds.insetBy(dx: 0.5, dy: 0.5)).stroke()
        for (i, h) in ["S", "M", "T", "W", "T", "F", "S"].enumerated() {
            Self.draw(h, centredAt: NSPoint(x: Self.left + (CGFloat(i) + 0.5) * Self.columnWidth, y: Self.top))
        }
        for d in 1...DateTimeModel.daysIn(month: month, year: year) {
            let (row, col) = Self.cell(forDay: d, year: year, month: month)
            let centre = NSPoint(x: Self.left + (CGFloat(col) + 0.5) * Self.columnWidth,
                                 y: Self.top + 16 + CGFloat(row) * Self.rowHeight)
            if d == day {
                NSColor(calibratedRed: 0.76, green: 0.86, blue: 0.97, alpha: 1).setFill()
                NSRect(x: centre.x - 8, y: centre.y - 6, width: 16, height: 13).fill()
            }
            Self.draw(String(d), centredAt: centre)
        }
    }

    private static let font = NSFont.systemFont(ofSize: 10)

    private static func draw(_ s: String, centredAt p: NSPoint) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let w = font.advance(of: s)
        font.draw(s, baseline: CGPoint(x: p.x - w / 2, y: p.y + font.ascender / 2 - 1), color: .black, flipped: true, in: c)
    }

    /// The day under a point, or nil.
    func day(at p: NSPoint) -> Int? {
        for d in 1...DateTimeModel.daysIn(month: month, year: year) {
            let (row, col) = Self.cell(forDay: d, year: year, month: month)
            let r = NSRect(x: Self.left + CGFloat(col) * Self.columnWidth, y: Self.top + 9 + CGFloat(row) * Self.rowHeight,
                           width: Self.columnWidth, height: Self.rowHeight)
            if r.contains(p) { return d }
        }
        return nil
    }

    override func mouseDown(with event: NSEvent) {
        guard isEnabled, let d = day(at: convert(event.locationInWindow, from: nil)) else { return }
        onPick(d)
    }
}

/// An analogue clock: a face, the hour and minute hands, and the second hand.
@MainActor
final class ClockView: NSView {
    private(set) var hour = 0, minute = 0, second = 0
    override var isFlipped: Bool { true }

    func set(hour: Int, minute: Int, second: Int) {
        self.hour = hour; self.minute = minute; self.second = second
        needsDisplay = true
    }

    /// The angle of a hand, clockwise from twelve, in radians.
    static func angles(hour: Int, minute: Int, second: Int) -> (hour: Double, minute: Double, second: Double) {
        let s = Double(second), m = Double(minute) + s / 60, h = Double(hour % 12) + m / 60
        return (h / 12 * 2 * .pi, m / 60 * 2 * .pi, s / 60 * 2 * .pi)
    }

    override func draw(_ dirtyRect: NSRect) {
        let face = bounds.insetBy(dx: 2, dy: 2)
        NSColor(calibratedWhite: 0.62, alpha: 1).setFill()
        NSBezierPath(ovalIn: face).fill()
        NSColor(calibratedWhite: 0.97, alpha: 1).setFill()
        NSBezierPath(ovalIn: face.insetBy(dx: 4, dy: 4)).fill()
        let c = NSPoint(x: bounds.midX, y: bounds.midY)
        let radius = face.width / 2 - 4
        NSColor(calibratedRed: 0.3, green: 0.4, blue: 0.6, alpha: 1).setStroke()
        for i in 0..<12 {
            let a = Double(i) / 12 * 2 * .pi
            let p = NSBezierPath()
            p.lineWidth = i % 3 == 0 ? 2 : 1
            p.move(to: Self.point(c, radius - 7, a))
            p.line(to: Self.point(c, radius - 2, a))
            p.stroke()
        }
        let a = Self.angles(hour: hour, minute: minute, second: second)
        hand(c, radius * 0.5, a.hour, 3, NSColor(calibratedRed: 0.1, green: 0.2, blue: 0.4, alpha: 1))
        hand(c, radius * 0.78, a.minute, 2.5, NSColor(calibratedRed: 0.1, green: 0.2, blue: 0.4, alpha: 1))
        hand(c, radius * 0.85, a.second, 1, NSColor(calibratedRed: 0.95, green: 0.55, blue: 0.1, alpha: 1))
    }

    private static func point(_ c: NSPoint, _ r: CGFloat, _ angle: Double) -> NSPoint {
        NSPoint(x: c.x + r * CGFloat(sin(angle)), y: c.y - r * CGFloat(cos(angle)))
    }

    private func hand(_ c: NSPoint, _ length: CGFloat, _ angle: Double, _ width: CGFloat, _ color: NSColor) {
        color.setStroke()
        let p = NSBezierPath()
        p.lineWidth = width
        p.move(to: c)
        p.line(to: Self.point(c, length, angle))
        p.stroke()
    }
}

/// The world map of the Time Zone tab: a plain slate picture in this release (Otorongo's own; no photograph).
@MainActor
final class WorldMapView: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedRed: 0.42, green: 0.47, blue: 0.6, alpha: 1).setFill()
        bounds.fill()
        NSColor(calibratedRed: 0.35, green: 0.5, blue: 0.2, alpha: 1).setFill()
        for r in [NSRect(x: 10, y: 20, width: 90, height: 70), NSRect(x: 130, y: 20, width: 70, height: 60),
                  NSRect(x: 190, y: 30, width: 120, height: 80), NSRect(x: 70, y: 100, width: 50, height: 70),
                  NSRect(x: 160, y: 100, width: 60, height: 60)] {
            NSBezierPath(ovalIn: r).fill()
        }
    }
}
