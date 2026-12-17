// SPDX-License-Identifier: BSD-2-Clause
//
// Universal Access (PHASE6 S2), laid out from the references `accessibility-1`
// to `accessibility-4`: Seeing (zoom, white on black, grayscale), Hearing
// (flash the screen for an alert), Keyboard (Sticky Keys, Slow Keys) and Mouse
// (Mouse Keys), with the three switches at the foot.
//
// The switches are kept in the defaults under the names Jaguar's
// `com.apple.universalaccess` used (as remembered, unverified). Nothing acts on
// them yet: the compositor and the input layer are what will read them.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum UniversalAccessKeys {
    public static let shortcuts = "closeViewHotkeysEnabled"
    public static let assistiveDevices = "AXEnabled"
    public static let speech = "speakUniversalAccessPrefs"
    public static let zoom = "closeViewZoomedIn"
    public static let whiteOnBlack = "whiteOnBlack"
    public static let grayscale = "grayscale"
    public static let flashScreen = "flashScreen"
    public static let stickyKeys = "stickyKey"
    public static let stickyBeep = "stickyKeyBeepOnModifier"
    public static let stickyShow = "stickyKeyShowWindow"
    public static let slowKeys = "slowKey"
    public static let slowClick = "slowKeyBeepOn"
    public static let slowDelay = "slowKeyDelay"                  // milliseconds
    public static let mouseKeys = "mouseDriver"
    public static let mouseInitialDelay = "mouseDriverInitialDelay"   // milliseconds
    public static let mouseMaxSpeed = "mouseDriverMaxSpeed"           // pixels per second
}

public struct UniversalAccessModel: Equatable {
    public static let slowDelays = [500, 400, 300, 200, 100]           // Long ... Short, in milliseconds
    public static let initialDelays = [100, 300, 500, 900, 1500]       // Short ... Long, in milliseconds
    public static let speeds = [50, 100, 150, 200, 250, 300, 400, 500, 650, 800, 1000]   // Slow ... Fast, pixels per second

    public var shortcuts = false
    public var assistiveDevices = false
    public var speech = true
    public var zoom = false
    public var whiteOnBlack = false
    public var grayscale = false
    public var flashScreen = false
    public var stickyKeys = false
    public var stickyBeep = true
    public var stickyShow = true
    public var slowKeys = false
    public var slowClick = true
    /// Indexes into the three tables above.
    public var slowDelay = 2
    public var mouseKeys = false
    public var initialDelay = 2
    public var maxSpeed = 5

    public init() {}

    public init(_ s: PreferenceStore) {
        shortcuts = s.bool(UniversalAccessKeys.shortcuts, default: false)
        assistiveDevices = s.bool(UniversalAccessKeys.assistiveDevices, default: false)
        speech = s.bool(UniversalAccessKeys.speech, default: true)
        zoom = s.bool(UniversalAccessKeys.zoom, default: false)
        whiteOnBlack = s.bool(UniversalAccessKeys.whiteOnBlack, default: false)
        grayscale = s.bool(UniversalAccessKeys.grayscale, default: false)
        flashScreen = s.bool(UniversalAccessKeys.flashScreen, default: false)
        stickyKeys = s.bool(UniversalAccessKeys.stickyKeys, default: false)
        stickyBeep = s.bool(UniversalAccessKeys.stickyBeep, default: true)
        stickyShow = s.bool(UniversalAccessKeys.stickyShow, default: true)
        slowKeys = s.bool(UniversalAccessKeys.slowKeys, default: false)
        slowClick = s.bool(UniversalAccessKeys.slowClick, default: true)
        slowDelay = Self.nearest(s.int(UniversalAccessKeys.slowDelay, default: 300), in: Self.slowDelays)
        mouseKeys = s.bool(UniversalAccessKeys.mouseKeys, default: false)
        initialDelay = Self.nearest(s.int(UniversalAccessKeys.mouseInitialDelay, default: 500), in: Self.initialDelays)
        maxSpeed = Self.nearest(s.int(UniversalAccessKeys.mouseMaxSpeed, default: 300), in: Self.speeds)
    }

    public func write(to s: PreferenceStore) {
        s.set(shortcuts, for: UniversalAccessKeys.shortcuts)
        s.set(assistiveDevices, for: UniversalAccessKeys.assistiveDevices)
        s.set(speech, for: UniversalAccessKeys.speech)
        s.set(zoom, for: UniversalAccessKeys.zoom)
        s.set(whiteOnBlack, for: UniversalAccessKeys.whiteOnBlack)
        s.set(grayscale, for: UniversalAccessKeys.grayscale)
        s.set(flashScreen, for: UniversalAccessKeys.flashScreen)
        s.set(stickyKeys, for: UniversalAccessKeys.stickyKeys)
        s.set(stickyBeep, for: UniversalAccessKeys.stickyBeep)
        s.set(stickyShow, for: UniversalAccessKeys.stickyShow)
        s.set(slowKeys, for: UniversalAccessKeys.slowKeys)
        s.set(slowClick, for: UniversalAccessKeys.slowClick)
        s.set(Self.slowDelays[slowDelay], for: UniversalAccessKeys.slowDelay)
        s.set(mouseKeys, for: UniversalAccessKeys.mouseKeys)
        s.set(Self.initialDelays[initialDelay], for: UniversalAccessKeys.mouseInitialDelay)
        s.set(Self.speeds[maxSpeed], for: UniversalAccessKeys.mouseMaxSpeed)
    }

    /// The index of the table entry nearest a stored value.
    static func nearest(_ v: Int, in table: [Int]) -> Int {
        table.indices.min { abs(table[$0] - v) < abs(table[$1] - v) } ?? 0
    }

    // What the big buttons say.
    public var zoomTitle: String { zoom ? "Turn Off Zoom" : "Turn On Zoom" }
    public var whiteOnBlackTitle: String { whiteOnBlack ? "Switch to Black on White" : "Switch to White on Black" }
    public var grayscaleTitle: String { grayscale ? "Set Display to Color" : "Set Display to Grayscale" }
}

@MainActor
@Responder
public final class UniversalAccessPane: NSPreferencePane, PaneTabSelecting {
    public static let height: CGFloat = 609 - 23 - 79
    public private(set) var model: UniversalAccessModel
    public let store: PreferenceStore
    /// Asked to show another pane (Sound, Keyboard); the shell sets it.
    public var openPane: (String) -> Void = { _ in }
    public private(set) var tabs: NSTabView?
    private var buttons: [String: NSButton] = [:]
    private var sliders: [String: NSSlider] = [:]
    private var checks: [String: NSButton] = [:]
    private let sticky = RadioGroup(), slow = RadioGroup(), mouse = RadioGroup()

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = UniversalAccessModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        c.label("When using the computer, I have difficulties with:", [34, 100, 556, 16], alignment: .center)
        let (tv, pages) = makeTabs(on: c, frame: [29, 124, 566, 369], labels: ["Seeing", "Hearing", "Keyboard", "Mouse"])
        tabs = tv
        seeing(pages[0])
        hearing(pages[1])
        keyboard(pages[2])
        mouseTab(pages[3])
        for (i, (title, key, on, action)) in [
            ("Allow Universal Access Shortcuts", "shortcuts", model.shortcuts, "switchChanged:"),
            ("Enable access for assistive devices", "assistiveDevices", model.assistiveDevices, "switchChanged:"),
            ("Enable text-to-speech for Universal Access preferences", "speech", model.speech, "switchChanged:"),
        ].enumerated() {
            let b = c.checkbox(title, on: on, [32, 506 + CGFloat(i) * 22, 420, 18], target: self, action: Selector(action))
            b.identifier = NSUserInterfaceItemIdentifier(key)
            checks[key] = b
        }
        return c
    }

    private func check(_ p: PaneCanvas, _ title: String, _ key: String, on: Bool, _ r: [CGFloat]) {
        let b = p.checkbox(title, on: on, r, target: self, action: Selector("switchChanged:"))
        b.identifier = NSUserInterfaceItemIdentifier(key)
        checks[key] = b
    }

    private func bold(_ p: PaneCanvas, _ s: String, _ r: [CGFloat]) {
        p.label(s, r).font = NSFont.boldSystemFont(ofSize: 13)
    }

    private func big(_ p: PaneCanvas, _ key: String, _ title: String, _ r: [CGFloat], size: CGFloat) {
        let b = BevelButton(title: title, font: NSFont.boldSystemFont(ofSize: size), target: self, action: Selector("bigButton:"))
        b.identifier = NSUserInterfaceItemIdentifier(key)
        p.place(b, r)
        buttons[key] = b
    }

    private func seeing(_ p: PaneCanvas) {
        big(p, "zoom", model.zoomTitle, [54, 175, 515, 56], size: 34)
        bold(p, "Universal Access shortcuts:", [56, 241, 300, 16])
        bold(p, "\u{2325}\u{2318}* turns on Zoom", [56, 257, 300, 16])
        bold(p, "\u{2325}\u{2318}+ zooms in", [56, 274, 300, 16])
        bold(p, "\u{2325}\u{2318}- zooms out", [56, 291, 300, 16])
        let options = BevelButton(title: "Zoom Options\u{2026}", font: NSFont.boldSystemFont(ofSize: 13), target: self, action: Selector("zoomOptions:"))
        options.isEnabled = model.zoom
        p.place(options, [422, 243, 147, 36])
        buttons["zoomOptions"] = options
        big(p, "whiteOnBlack", model.whiteOnBlackTitle, [54, 323, 515, 56], size: 34)
        bold(p, "^\u{2325}\u{2318}* switches to white on black", [56, 388, 400, 16])
        big(p, "grayscale", model.grayscaleTitle, [54, 425, 200, 36], size: 13)
    }

    private func hearing(_ p: PaneCanvas) {
        check(p, "Flash the screen whenever an alert sound occurs", "flashScreen", on: model.flashScreen, [147, 173, 380, 18])
        p.label("Test the alert sound substitute:", [60, 211, 300, 16], alignment: .right)
        p.place(NSButton(title: "Flash Screen", target: self, action: Selector("flashNow:")), [367, 209, 107, 23])
        p.label("Raise or lower the volume in Sound preferences:", [60, 250, 335, 16], alignment: .right)
        p.place(NSButton(title: "Adjust Sound\u{2026}", target: self, action: Selector("openSound:")), [402, 247, 129, 23])
    }

    private func radios(_ p: PaneCanvas, _ group: RadioGroup, on: Bool, x: CGFloat, y: CGFloat, gap: CGFloat = 42, action: String) {
        for (i, t) in ["On", "Off"].enumerated() {
            group.add(p.radio(t, on: (i == 0) == on, [x + CGFloat(i) * gap, y, 50, 18], target: self, action: Selector(action)))
        }
    }

    /// The small push button of `accessibility-3` and `-4`: the theme's `button.small`, 20 px high.
    private func smallButton(_ title: String) -> NSButton {
        let b = NSButton(title: title, target: self, action: Selector("openKeyboard:"))
        b.controlSize = .small
        b.font = NSFont.systemFont(ofSize: 11)
        return b
    }

    private func slider(_ p: PaneCanvas, _ key: String, stops: Int, value: Int, _ r: [CGFloat]) {
        let s = NSSlider(value: Double(value), minValue: 0, maxValue: Double(stops - 1), target: self, action: Selector("sliderChanged:"))
        s.numberOfTickMarks = stops
        s.allowsTickMarkValuesOnly = true
        s.limitValue = 0   // `accessibility-3` and `-4` show the track graduated from its start
        s.identifier = NSUserInterfaceItemIdentifier(key)
        p.place(s, r)
        sliders[key] = s
    }

    private func keyboard(_ p: PaneCanvas) {
        p.label("For difficulties pressing more than one key at a time", [53, 180, 340, 16])
        p.separator([393, 191, 175, 1])
        p.label("Sticky Keys:", [150, 202, 110, 16], alignment: .right)
        radios(p, sticky, on: model.stickyKeys, x: 265, y: 201, gap: 49, action: "stickyChosen:")
        p.label("Treats a sequence of modifier keys as a key combination.", [185, 222, 380, 14], size: 11)
        p.label("Universal Access shortcut:  Press the Shift key five", [185, 234, 380, 14], size: 11)
        check(p, "Beep when a modifier key is set", "stickyBeep", on: model.stickyBeep, [184, 255, 300, 18])
        check(p, "Show pressed keys on screen.", "stickyShow", on: model.stickyShow, [184, 277, 300, 18])
        p.label("For difficulties with keystrokes being repeated", [53, 305, 300, 16])
        p.separator([354, 321, 214, 1])
        p.label("Slow Keys:", [150, 331, 110, 16], alignment: .right)
        radios(p, slow, on: model.slowKeys, x: 257, y: 331, gap: 49, action: "slowChosen:")
        p.label("Puts a delay between when a key is pressed and when it is accepted.", [185, 351, 380, 14], size: 11)
        check(p, "Use click key sounds", "slowClick", on: model.slowClick, [184, 374, 300, 18])
        p.label("Acceptance Delay:", [150, 399, 150, 16], alignment: .right)
        slider(p, "slowDelay", stops: 5, value: model.slowDelay, [306, 401, 245, 25])
        p.label("Long", [296, 429, 40, 14], size: 11, alignment: .center)
        p.label("Short", [521, 429, 40, 14], size: 11, alignment: .center)
        p.label("Key repeat delay can be set or turned off in Keyboard preferences.", [82, 454, 360, 14], size: 11)
        p.place(smallButton("Set Key Repeat\u{2026}"), [444, 452, 113, 20])
    }

    private func mouseTab(_ p: PaneCanvas) {
        p.label("For difficulties using the mouse", [62, 176, 220, 16])
        p.separator([273, 191, 295, 1])
        p.label("Mouse Keys:", [60, 203, 130, 16], alignment: .right)
        radios(p, mouse, on: model.mouseKeys, x: 204, y: 203, gap: 46, action: "mouseChosen:")
        p.label("Use the numeric keypad in place of the mouse", [120, 227, 380, 14], size: 11)
        p.label("Universal Access shortcut: Press the Option key five times", [120, 249, 380, 14], size: 11)
        p.label("To control mouse pointer movement:", [120, 280, 300, 16])
        p.label("Initial Delay:", [60, 305, 175, 16], alignment: .right)
        slider(p, "initialDelay", stops: 5, value: model.initialDelay, [243, 307, 227, 25])
        p.label("Short", [231, 336, 40, 14], size: 11, alignment: .center)
        p.label("Long", [443, 336, 40, 14], size: 11, alignment: .center)
        p.label("Maximum Speed:", [60, 360, 175, 16], alignment: .right)
        slider(p, "maxSpeed", stops: UniversalAccessModel.speeds.count, value: model.maxSpeed, [243, 361, 279, 25])
        p.label("Slow", [231, 390, 40, 14], size: 11, alignment: .center)
        p.label("Medium", [350, 390, 60, 14], size: 11, alignment: .center)
        p.label("Fast", [503, 390, 40, 14], size: 11, alignment: .center)
        p.label("To enable full keyboard access:", [60, 426, 248, 14], size: 11, alignment: .right)
        p.place(smallButton("Open Keyboard Preferences\u{2026}"), [313, 424, 172, 20])
        sticky.onChange = { [weak self] in self?.model.stickyKeys = $0 == 0; self?.save() }
        slow.onChange = { [weak self] in self?.model.slowKeys = $0 == 0; self?.save() }
        mouse.onChange = { [weak self] in self?.model.mouseKeys = $0 == 0; self?.save() }
    }

    func save() { model.write(to: store) }

    public func selectTab(_ index: Int) { ensureMainView(); tabs?.selectTabViewItem(at: index) }

    // MARK: Actions

    @IBAction public func bigButton(_ sender: Any?) {
        guard let key = (sender as? NSView)?.identifier?.rawValue else { return }
        switch key {
        case "zoom": model.zoom.toggle()
        case "whiteOnBlack": model.whiteOnBlack.toggle()
        case "grayscale": model.grayscale.toggle()
        default: return
        }
        buttons["zoom"]?.title = model.zoomTitle
        buttons["zoomOptions"]?.isEnabled = model.zoom
        buttons["whiteOnBlack"]?.title = model.whiteOnBlackTitle
        buttons["grayscale"]?.title = model.grayscaleTitle
        for b in buttons.values { b.needsDisplay = true }
        save()
    }

    @IBAction public func switchChanged(_ sender: Any?) {
        guard let b = sender as? NSButton, let key = b.identifier?.rawValue else { return }
        let on = b.state == .on
        switch key {
        case "shortcuts": model.shortcuts = on
        case "assistiveDevices": model.assistiveDevices = on
        case "speech": model.speech = on
        case "flashScreen": model.flashScreen = on
        case "stickyBeep": model.stickyBeep = on
        case "stickyShow": model.stickyShow = on
        case "slowClick": model.slowClick = on
        default: return
        }
        save()
    }

    @IBAction public func sliderChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider, let key = s.identifier?.rawValue else { return }
        let v = Int(s.doubleValue.rounded())
        switch key {
        case "slowDelay": model.slowDelay = min(max(v, 0), UniversalAccessModel.slowDelays.count - 1)
        case "initialDelay": model.initialDelay = min(max(v, 0), UniversalAccessModel.initialDelays.count - 1)
        case "maxSpeed": model.maxSpeed = min(max(v, 0), UniversalAccessModel.speeds.count - 1)
        default: return
        }
        save()
    }

    @IBAction public func stickyChosen(_ sender: Any?) { sticky.choose(sender) }
    @IBAction public func slowChosen(_ sender: Any?) { slow.choose(sender) }
    @IBAction public func mouseChosen(_ sender: Any?) { mouse.choose(sender) }
    @IBAction public func zoomOptions(_ sender: Any?) {}
    @IBAction public func flashNow(_ sender: Any?) {}
    @IBAction public func openSound(_ sender: Any?) { openPane("sound") }
    @IBAction public func openKeyboard(_ sender: Any?) { openPane("keyboard") }

    // For tests.
    public func bigButton(_ key: String) -> NSButton? { buttons[key] }
    public func checkbox(_ key: String) -> NSButton? { checks[key] }
    public func slider(_ key: String) -> NSSlider? { sliders[key] }
    public var stickyButtons: [NSButton] { sticky.buttons }
    public var slowButtons: [NSButton] { slow.buttons }
    public var mouseButtons: [NSButton] { mouse.buttons }
}
