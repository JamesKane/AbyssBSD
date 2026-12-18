// SPDX-License-Identifier: BSD-2-Clause
//
// Keyboard (PHASE6 S2), laid out from the references `keyboard-1` (Settings:
// Key Repeat Rate, Delay Until Repeat, a field to test them in) and
// `keyboard-2` (Full Keyboard Access).
//
// The pane keeps the user's choices under Jaguar's keys (`KeyRepeat` and
// `InitialKeyRepeat`, in sixtieths of a second; `AppleKeyboardUIMode`). The
// compositor's repeat rate is not changed from here yet: the seat reads the
// keys when the session starts.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum KeyboardKeys {
    public static let repeatInterval = "KeyRepeat"              // 1/60 s between repeats
    public static let initialDelay = "InitialKeyRepeat"         // 1/60 s before the first; 0 turns repeat off
    public static let uiMode = "AppleKeyboardUIMode"            // 0 off, 2 text boxes and lists, 3 every control
    public static let allControls = "OtoKeyboardAllControls"    // the radio's choice, kept while the access is off
}

public struct KeyboardModel: Equatable {
    /// Seven ticks, Slow to Fast.
    public static let rateTicks = [120, 60, 30, 12, 6, 3, 2]
    /// Seven ticks, Off, then Long to Short.
    public static let delayTicks = [0, 120, 94, 68, 35, 25, 15]
    public static let functionKeys: [(key: String, area: String)] = [
        ("F2", "Menu"), ("F3", "Dock"), ("F4", "Window (active) or next window behind it"),
        ("F5", "Toolbar"), ("F6", "Utility window (palette)"),
    ]

    public var rateStep = 5
    public var delayStep = 4
    public var fullAccess = false
    public var allControls = false

    public init() {}

    public init(_ store: PreferenceStore) {
        rateStep = Self.nearest(store.int(KeyboardKeys.repeatInterval, default: Self.rateTicks[5]), in: Self.rateTicks)
        let d = store.int(KeyboardKeys.initialDelay, default: Self.delayTicks[4])
        delayStep = d <= 0 ? 0 : 1 + Self.nearest(d, in: Array(Self.delayTicks.dropFirst()))
        let mode = store.int(KeyboardKeys.uiMode, default: 0)
        fullAccess = mode != 0
        allControls = mode == 0 ? store.bool(KeyboardKeys.allControls, default: false) : mode == 3
    }

    public func write(to store: PreferenceStore) {
        store.set(Self.rateTicks[rateStep], for: KeyboardKeys.repeatInterval)
        store.set(Self.delayTicks[delayStep], for: KeyboardKeys.initialDelay)
        store.set(fullAccess ? (allControls ? 3 : 2) : 0, for: KeyboardKeys.uiMode)
        store.set(allControls, for: KeyboardKeys.allControls)
    }

    /// The index of the tick closest to `value` (an outside program may have written any number).
    static func nearest(_ value: Int, in ticks: [Int]) -> Int {
        ticks.indices.min { abs(ticks[$0] - value) < abs(ticks[$1] - value) } ?? 0
    }
}

@MainActor
@Responder
public final class KeyboardPane: NSPreferencePane, PaneTabSelecting {
    public static let height: CGFloat = 545 - 79
    public private(set) var model: KeyboardModel
    public let store: PreferenceStore
    public private(set) var tabView: NSTabView?
    public private(set) var rateSlider: NSSlider?
    public private(set) var delaySlider: NSSlider?
    public private(set) var testField: NSTextField?
    public private(set) var accessBox: NSButton?
    public private(set) var controlPopUp: NSPopUpButton?
    private let highlight = RadioGroup()

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = KeyboardModel(store)
        super.init()
    }

    public var highlightButtons: [NSButton] { highlight.buttons }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        let tv = NSTabView(frame: .zero)
        c.place(tv, [29, 91, 568, 439])
        tabView = tv
        let settings = Self.content(), access = Self.content()
        for (label, view) in [("Settings", settings), ("Full Keyboard Access", access)] {
            let item = NSTabViewItem(identifier: label)
            item.label = label
            item.view = view
            tv.addTabViewItem(item)
        }

        // Settings.
        hardwareHeading(settings, "Key Repeat Rate", [116, 143, 151, 16])
        rateSlider = Self.slider(settings, [116, 177, 151, 25], step: model.rateStep, ticks: 7,
                                 target: self, action: "rateChanged:")
        settings.label("Slow", [116, 200, 40, 12], size: 10)
        settings.label("Fast", [227, 200, 40, 12], size: 10, alignment: .right)
        hardwareHeading(settings, "Delay Until Repeat", [356, 143, 151, 16])
        delaySlider = Self.slider(settings, [356, 177, 151, 25], step: model.delayStep, ticks: 7,
                                  target: self, action: "delayChanged:")
        settings.label("Off", [356, 200, 40, 12], size: 10)
        settings.label("Long", [378, 200, 40, 12], size: 10)
        settings.label("Short", [467, 200, 40, 12], size: 10, alignment: .right)
        let rule = NSBox(frame: .zero)
        rule.boxType = .separator
        settings.place(rule, [311, 146, 1, 82])
        let field = NSTextField(frame: .zero)
        field.stringValue = "Type here to test settings"
        field.font = NSFont.systemFont(ofSize: 13)
        settings.place(field, [225, 245, 173, 22])
        testField = field

        // Full Keyboard Access.
        accessBox = access.checkbox("Turn on full keyboard access", on: model.fullAccess,
                                    [72, 140, 300, 18], target: self, action: Selector("accessChanged:"))
        access.label("Press Control (ctrl) + F1 to turn this on and off.", [95, 162, 400, 14], size: 11)
        access.label("Press Control (ctrl) with:", [95, 188, 160, 16])
        controlPopUp = access.popUp(["Function keys"], selected: 0, [254, 186, 156, 23])
        access.label("Press Control (ctrl) + the key shown to highlight the area:", [95, 219, 440, 16])
        for (i, row) in KeyboardModel.functionKeys.enumerated() {
            let y = 255 - 7 + CGFloat(i) * 28
            access.label(row.key, [106, y, 30, 16])
            access.label("\u{2013} \(row.area)", [138, y, 400, 16])
        }
        let rule2 = NSBox(frame: .zero)
        rule2.boxType = .separator
        access.place(rule2, [34, 431, 555, 1])
        access.label("For windows and dialogs, highlight:", [95, 456, 235, 16])
        access.label("Press Control (ctrl)+F7 to change setting", [95, 475, 235, 14], size: 11)
        access.label("temporarily.", [95, 489, 235, 14], size: 11)
        for (i, t) in ["Text boxes and lists only", "Any control"].enumerated() {
            let b = access.radio(t, on: (i == 1) == model.allControls, [325, 454 + CGFloat(i) * 19, 220, 18],
                                 target: self, action: Selector("highlightChosen:"))
            highlight.add(b)
        }
        highlight.onChange = { [weak self] in self?.model.allControls = $0 == 1; self?.save() }
        return c
    }

    public override func didSelect() {
        // The reference shows the field with its text selected, ready to type in.
        guard let f = testField, let w = f.window else { return }
        if w.makeFirstResponder(f) { f.selectText(nil) }
    }

    private static func content() -> PaneCanvas {
        let v = PaneCanvas(width: 557, height: 403)
        v.origin = NSPoint(x: 34, y: 122)
        return v
    }

    private static func slider(_ c: PaneCanvas, _ r: [CGFloat], step: Int, ticks: Int,
                               target: AnyObject, action: String) -> NSSlider {
        let s = NSSlider(value: Double(step), minValue: 0, maxValue: Double(ticks - 1), target: target, action: Selector(action))
        s.numberOfTickMarks = ticks
        s.allowsTickMarkValuesOnly = true
        hardwareGraduate(s, length: r[2])
        return c.place(s, r)
    }

    public func selectTab(_ index: Int) { tabView?.selectTabViewItem(at: index) }

    func save() { model.write(to: store) }

    @IBAction public func rateChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.rateStep = min(max(Int(s.doubleValue.rounded()), 0), KeyboardModel.rateTicks.count - 1)
        save()
    }

    @IBAction public func delayChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.delayStep = min(max(Int(s.doubleValue.rounded()), 0), KeyboardModel.delayTicks.count - 1)
        save()
    }

    @IBAction public func accessChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.fullAccess = b.state == .on
        save()
    }

    @IBAction public func highlightChosen(_ sender: Any?) { highlight.choose(sender) }
}

/// A bold head, centred over a slider.
@MainActor
func hardwareHeading(_ c: PaneCanvas, _ s: String, _ r: [CGFloat]) {
    c.label(s, r, alignment: .center).font = NSFont.boldSystemFont(ofSize: 13)
}

/// Jaguar's hardware sliders lighten the whole track (`slider` part, `graduated`
/// from frame x 0). `NSSlider` asks for it through `limitValue`, a value past
/// which the track lightens; the value that puts the limit at x 0 is below the
/// minimum by the knob's half width.
@MainActor
func hardwareGraduate(_ s: NSSlider, length: CGFloat) {
    s.limitValue = s.minValue - 8.5 / Double(length - 17) * (s.maxValue - s.minValue)
}
