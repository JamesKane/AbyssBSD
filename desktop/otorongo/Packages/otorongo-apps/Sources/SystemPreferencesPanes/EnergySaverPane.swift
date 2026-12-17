// SPDX-License-Identifier: BSD-2-Clause
//
// Energy Saver (PHASE6 S2), laid out from the references `power-1` and
// `power-2`: how long the computer and the display stay awake with no use,
// whether the disk may sleep and whether the machine restarts after a power
// failure. There is no power control behind it yet: the choices are the
// user's, kept in the defaults for the part that will sleep the machine.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum EnergySaverKeys {
    public static let systemSleep = "EnergySaverSystemSleepMinutes"       // 0 is never
    public static let displaySleep = "EnergySaverDisplaySleepMinutes"
    public static let separateDisplay = "EnergySaverSeparateDisplayTime"
    public static let diskSleep = "EnergySaverDiskSleep"
    public static let restart = "EnergySaverRestartAfterPowerFailure"
}

public struct EnergySaverModel: Equatable {
    /// The slider's marks, in minutes: `1 min` to `3 hrs`, then `Never` (0).
    public static let minutes = [1, 5, 10, 15, 20, 25, 30, 40, 50, 60, 75, 90, 120, 150, 180, 0]

    /// Marks, as indexes into `minutes`: the computer's, and the display's.
    public private(set) var systemIndex = 3
    public private(set) var displayIndex = 2
    public var separateDisplay = true
    public var diskSleep = true
    public var restartAfterPowerFailure = false

    public init() {}

    public init(_ store: PreferenceStore) {
        systemIndex = Self.index(of: store.int(EnergySaverKeys.systemSleep, default: 15), fallback: 3)
        displayIndex = Self.index(of: store.int(EnergySaverKeys.displaySleep, default: 10), fallback: 2)
        separateDisplay = store.bool(EnergySaverKeys.separateDisplay, default: true)
        diskSleep = store.bool(EnergySaverKeys.diskSleep, default: true)
        restartAfterPowerFailure = store.bool(EnergySaverKeys.restart, default: false)
        displayIndex = min(displayIndex, systemIndex)
    }

    public func write(to store: PreferenceStore) {
        store.set(Self.minutes[systemIndex], for: EnergySaverKeys.systemSleep)
        store.set(Self.minutes[displayIndex], for: EnergySaverKeys.displaySleep)
        store.set(separateDisplay, for: EnergySaverKeys.separateDisplay)
        store.set(diskSleep, for: EnergySaverKeys.diskSleep)
        store.set(restartAfterPowerFailure, for: EnergySaverKeys.restart)
    }

    static func index(of minutes: Int, fallback: Int) -> Int { Self.minutes.firstIndex(of: minutes) ?? fallback }

    /// The computer sleeps after this mark; the display can never sleep after it, so it is pulled down with it.
    public mutating func setSystem(index i: Int) {
        systemIndex = min(max(i, 0), Self.minutes.count - 1)
        displayIndex = min(displayIndex, systemIndex)
    }

    public mutating func setDisplay(index i: Int) {
        displayIndex = min(min(max(i, 0), Self.minutes.count - 1), systemIndex)
    }

    /// The display's sleep, in minutes (0 is never): its own, or the computer's when not separate.
    public var displayMinutes: Int { Self.minutes[separateDisplay ? displayIndex : systemIndex] }
    public var systemMinutes: Int { Self.minutes[systemIndex] }

    /// The words under the slider for a mark.
    public static func caption(_ minutes: Int) -> String {
        switch minutes {
        case 0: return "Never"
        case 1: return "1 min"
        case 60: return "1 hr"
        case let m where m % 60 == 0: return "\(m / 60) hrs"
        case let m where m > 60: return "\(m / 60) hr \(m % 60) min"
        case let m: return "\(m) min"
        }
    }
}

@MainActor
@Responder
public final class EnergySaverPane: NSPreferencePane, PaneTabSelecting {
    public static let height: CGFloat = 437 - 79
    public private(set) var model: EnergySaverModel
    public let store: PreferenceStore
    /// Asked to show another pane (the Screen Effects button): the shell sets it.
    public var openPane: (String) -> Void = { _ in }
    private(set) var tabs: NSTabView?
    private(set) var systemSlider: NSSlider?
    private(set) var displaySlider: NSSlider?
    private(set) var separateBox: NSButton?
    private(set) var diskBox: NSButton?
    private(set) var restartBox: NSButton?

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = EnergySaverModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        let (tv, pages) = makeTabs(on: c, frame: [29, 92, 567, 299], labels: ["Sleep", "Options"])
        tabs = tv
        let sleep = pages[0]
        sleep.label("Put the computer to sleep when it is inactive for:", [53, 144, 380, 16])
        systemSlider = slider(sleep, index: model.systemIndex, y: 168, id: "system")
        captions(sleep, y: 199)
        separateBox = sleep.checkbox("Use separate time to put the display to sleep", on: model.separateDisplay,
                                     [64, 222, 340, 18], target: self, action: Selector("separateChanged:"))
        displaySlider = slider(sleep, index: model.displayIndex, y: 246, id: "display")
        captions(sleep, y: 277)
        let warning = WarningGlyph(frame: .zero)
        sleep.place(warning, [90, 301, 28, 28])
        sleep.label("The display will sleep before your screen effects activate.", [135, 304, 300, 14], size: 11)
        sleep.label("Click the button to change Screen Effects settings.", [135, 319, 300, 14], size: 11)
        let effects = NSButton(title: "Screen Effects\u{2026}", target: self, action: Selector("screenEffects:"))
        sleep.place(effects, [444, 311, 120, 23])
        diskBox = sleep.checkbox("Put the hard disk to sleep when possible.", on: model.diskSleep,
                                 [64, 348, 340, 18], target: self, action: Selector("diskChanged:"))
        let options = pages[1]
        options.label("Other Options", [53, 138, 200, 16])
        restartBox = options.checkbox("Restart automatically after a power failure", on: model.restartAfterPowerFailure,
                                      [111, 158, 360, 18], target: self, action: Selector("restartChanged:"))
        let strip = PaneLockStrip(frame: .zero)
        c.place(strip, [39, 401, 420, 24])
        applyModel()
        return c
    }

    private func slider(_ page: PaneCanvas, index: Int, y: CGFloat, id: String) -> NSSlider {
        let s = NSSlider(value: Double(index), minValue: 0, maxValue: Double(EnergySaverModel.minutes.count - 1),
                         target: self, action: Selector("sleepChanged:"))
        s.numberOfTickMarks = EnergySaverModel.minutes.count
        s.allowsTickMarkValuesOnly = true
        s.identifier = NSUserInterfaceItemIdentifier(id)
        page.place(s, [147, y, 347, 25])
        return s
    }

    private func captions(_ page: PaneCanvas, y: CGFloat) {
        for (text, centre) in [("1 min", 155.0), ("15 min", 243), ("1 hr", 353), ("3 hrs", 460), ("Never", 495)] {
            page.label(text, [CGFloat(centre) - 30, y, 60, 14], size: 11, alignment: .center)
        }
    }

    /// Put the model's values in the controls.
    func applyModel() {
        systemSlider?.doubleValue = Double(model.systemIndex)
        displaySlider?.doubleValue = Double(model.displayIndex)
        displaySlider?.isEnabled = model.separateDisplay
        displaySlider?.limitValue = Double(model.systemIndex)
        separateBox?.state = model.separateDisplay ? .on : .off
        diskBox?.state = model.diskSleep ? .on : .off
        restartBox?.state = model.restartAfterPowerFailure ? .on : .off
    }

    func save() { model.write(to: store) }

    public func selectTab(_ index: Int) { tabs?.selectTabViewItem(at: index) }

    @IBAction public func sleepChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        let i = Int(s.doubleValue.rounded())
        if s.identifier?.rawValue == "system" { model.setSystem(index: i) } else { model.setDisplay(index: i) }
        applyModel()
        save()
    }

    @IBAction public func separateChanged(_ sender: Any?) {
        model.separateDisplay = (sender as? NSButton)?.state == .on
        applyModel()
        save()
    }

    @IBAction public func diskChanged(_ sender: Any?) {
        model.diskSleep = (sender as? NSButton)?.state == .on
        save()
    }

    @IBAction public func restartChanged(_ sender: Any?) {
        model.restartAfterPowerFailure = (sender as? NSButton)?.state == .on
        save()
    }

    @IBAction public func screenEffects(_ sender: Any?) { openPane("screenEffects") }
}

/// The yellow caution triangle by the note about screen effects (Otorongo's own drawing).
@MainActor
final class WarningGlyph: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        let w = bounds.width, h = bounds.height
        let p = NSBezierPath()
        p.move(to: NSPoint(x: w / 2, y: 1))
        p.line(to: NSPoint(x: w - 1, y: h - 2))
        p.line(to: NSPoint(x: 1, y: h - 2))
        p.close()
        NSColor(calibratedRed: 0.99, green: 0.82, blue: 0.2, alpha: 1).setFill()
        p.fill()
        NSColor(calibratedWhite: 0.25, alpha: 1).setStroke()
        p.lineWidth = 1
        p.stroke()
        NSColor.black.setFill()
        NSRect(x: w / 2 - 1.5, y: 9, width: 3, height: 9).fill()
        NSRect(x: w / 2 - 1.5, y: 20, width: 3, height: 3).fill()
    }
}
