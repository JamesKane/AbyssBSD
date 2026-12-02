// SPDX-License-Identifier: BSD-2-Clause
//
// The colour panel (PHASE5 T3): one panel per app, a swatch with three
// sliders and number fields for red, green and blue (0 to 255), and a field
// for the colour in hexadecimal. There is no gallery reference for Jaguar's
// panel, and its colour wheel, crayons and spectrum pages are not built; the
// panel is composed from verified parts (`refcheck/appkit-colorpanel.md`).
//
// A change goes to the panel's target and action, or else up the responder
// chain as `changeColor:`, and is posted as `colorDidChangeNotification`. An
// active colour well takes it.

public import Foundation

extension NSColor {
    /// Red, green, blue and alpha, each 0...1, whatever the colour's own model (a grey has one).
    var _rgba: (r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat) {
        let c = cgColor.components ?? [0, 0, 0, 1]
        switch c.count {
        case 2: return (c[0], c[0], c[0], c[1])
        case 3: return (c[0], c[1], c[2], 1)
        case 4...: return (c[0], c[1], c[2], c[3])
        default: return (0, 0, 0, 1)
        }
    }
}

@Responder
@MainActor
open class NSColorPanel: NSPanel {
    public static let colorDidChangeNotification = Notification.Name("NSColorPanelColorDidChangeNotification")

    /// The app's panel, made when first asked for.
    public static let shared = NSColorPanel()
    public static var sharedColorPanelExists: Bool { _made }
    private static var _made = false

    open var color: NSColor = .white {
        didSet { if !changing { sync(); notify() } }
    }
    open var isContinuous = true
    open var showsAlpha = false
    open weak var target: AnyObject?
    open var action: Selector?

    private let swatch = NSColorWell(frame: NSRect(x: 12, y: 12, width: 214, height: 40))
    private var sliders: [NSSlider] = []
    private var fields: [NSTextField] = []
    private let hex = NSTextField(string: "")
    private var changing = false

    public init() {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 238, height: 156),
                   styleMask: [.titled, .closable, .utilityWindow], backing: .buffered, defer: false)
        Self._made = true
        title = "Colors"
        isReleasedWhenClosed = false
        build()
        sync()
    }

    private func build() {
        let c = contentView!
        let h: CGFloat = 156
        swatch.frame = NSRect(x: 12, y: h - 52, width: 214, height: 40)
        swatch.isBordered = false
        swatch.isEnabled = false
        c.addSubview(swatch)
        for (i, name) in ["Red", "Green", "Blue"].enumerated() {
            let y = h - 80 - CGFloat(i) * 24
            let label = NSTextField(labelWithString: name)
            label.font = .systemFont(ofSize: 11)
            label.frame = NSRect(x: 12, y: y, width: 40, height: 16)
            c.addSubview(label)
            let slider = NSSlider(value: 0, minValue: 0, maxValue: 255, target: self, action: Selector("slid:"))
            slider.tag = i
            slider.isContinuous = true
            slider.frame = NSRect(x: 54, y: y - 2, width: 120, height: 21)
            c.addSubview(slider)
            sliders.append(slider)
            let field = NSTextField(string: "0")
            field.tag = i
            field.font = .systemFont(ofSize: 11)
            field.frame = NSRect(x: 180, y: y - 2, width: 46, height: 19)
            field.target = self
            field.action = Selector("typed:")
            c.addSubview(field)
            fields.append(field)
        }
        let label = NSTextField(labelWithString: "Hex")
        label.font = .systemFont(ofSize: 11)
        label.frame = NSRect(x: 12, y: 10, width: 40, height: 16)
        c.addSubview(label)
        hex.font = .systemFont(ofSize: 11)
        hex.frame = NSRect(x: 54, y: 8, width: 90, height: 19)
        hex.target = self
        hex.action = Selector("typedHex:")
        c.addSubview(hex)
    }

    private func sync() {
        let v = color._rgba
        let parts = [v.r, v.g, v.b].map { Int(($0 * 255).rounded()) }
        for i in 0..<3 {
            sliders[i].doubleValue = Double(parts[i])
            fields[i].stringValue = String(parts[i])
        }
        hex.stringValue = String(format: "#%02X%02X%02X", parts[0], parts[1], parts[2])
        swatch.color = color
    }

    /// A change the person made here.
    private func take(_ r: Double, _ g: Double, _ b: Double) {
        func unit(_ x: Double) -> CGFloat { CGFloat(min(255, max(0, x.rounded())) / 255) }
        changing = true
        color = NSColor(calibratedRed: unit(r), green: unit(g), blue: unit(b), alpha: color._rgba.a)
        changing = false
        sync()
        notify()
    }

    @IBAction func slid(_ sender: Any?) {
        guard sliders.count == 3 else { return }
        take(sliders[0].doubleValue, sliders[1].doubleValue, sliders[2].doubleValue)
    }
    @IBAction func typed(_ sender: Any?) {
        guard fields.count == 3 else { return }
        take(fields[0].doubleValue, fields[1].doubleValue, fields[2].doubleValue)
    }
    @IBAction func typedHex(_ sender: Any?) {
        var s = hex.stringValue.trimmingCharacters(in: .whitespaces)
        if s.hasPrefix("#") { s.removeFirst() }
        guard s.count == 6, let n = UInt32(s, radix: 16) else { sync(); NSApplication.shared._beep(); return }
        take(Double((n >> 16) & 255), Double((n >> 8) & 255), Double(n & 255))
    }

    private func notify() {
        NotificationCenter.default.post(name: Self.colorDidChangeNotification, object: self)
        for well in NSApplication.shared.windows.flatMap({ $0.contentView?._allSubviews ?? [] }).compactMap({ $0 as? NSColorWell })
        where well.isActive && well !== swatch {
            well.color = color
            _ = well.sendAction(well.action, to: well.target)
        }
        if let action {
            _ = NSApplication.shared.sendAction(action, to: target, from: self)
        } else {
            _ = NSApplication.shared.sendAction(Selector("changeColor:"), to: nil, from: self)
        }
    }

    open override func orderFront(_ sender: Any?) {
        if frame.origin == .zero { center() }
        super.orderFront(sender)
    }
}

extension NSColorWell {
    /// An active well shows the panel with its colour, and takes what the panel makes.
    func _showPanel() {
        let panel = NSColorPanel.shared
        panel.color = color
        panel.orderFront(nil)
    }
}
