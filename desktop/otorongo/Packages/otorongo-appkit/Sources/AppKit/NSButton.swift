// SPDX-License-Identifier: BSD-2-Clause
//
// NSButton and NSButtonCell (PHASE3 P3.5): push buttons, checkboxes and
// radio buttons, drawn with the Aqua parts verified in Phase 1 (`button`,
// `button.default`, `checkbox`, `radio`; Themes/Aqua/PARTS.md).
//
// Geometry: the push-button part is the drawn bezel, 23 px tall (21 of
// body, 2 of shadow) and as wide as its frame. A frame taller than that
// (Cocoa's 32-pt layout frame) has the bezel centred in it and inset 6 pt
// at each side, as Cocoa's alignment rectangle does.
//
// A button whose key equivalent is Return is the default button and draws
// with `button.default`. Jaguar pulses it; the pulse has no reference (the
// gallery's screenshots are stills) and the part has one frame, so it is
// drawn still: refcheck/default-button-pulse.md.

@_spi(Otorongo) internal import Appearance

extension NSButton {
    public typealias ButtonType = NSButtonType
    public typealias BezelStyle = NSBezelStyle
}

#if OTO_OBJC
@objc(NSButtonCell) @objcMembers
#endif
@MainActor
open class NSButtonCell: NSActionCell {
    @_spi(Otorongo) open var buttonType: NSButton.ButtonType = .momentaryPushIn { didSet { controlView?.needsDisplay = true } }
    open var bezelStyle: NSButton.BezelStyle = .rounded { didSet { controlView?.needsDisplay = true } }
    /// The button's title (its value is its state).
    @_spi(Otorongo) open var buttonTitle = "Button" { didSet { controlView?.needsDisplay = true } }
    open var keyEquivalent = "" { didSet { controlView?.needsDisplay = true } }
    open var keyEquivalentModifierMask: NSEvent.ModifierFlags = []
    open var isTransparent = false { didSet { controlView?.needsDisplay = true } }
    /// The picture the button shows when off (Apple's page: shown on a
    /// button that doesn't change its contents when highlighted or on).
    /// Here drawn only on a borderless button, centred, in place of its
    /// title; a bezelled button doesn't draw it yet. (Not here: its position
    /// or an alternate.)
    open var image: NSImage? { didSet { controlView?.needsDisplay = true } }

    public required init() {
        super.init()
        isBordered = true
    }

    public init(textCell string: String, buttonType: NSButton.ButtonType = .momentaryPushIn) {
        super.init()
        isBordered = true
        buttonTitle = string
        self.buttonType = buttonType
    }

    open override var title: String {
        get { buttonTitle }
        set { buttonTitle = newValue }
    }

    /// How the button behaves and shows its state. There is no getter, as in
    /// Cocoa.
    open func setButtonType(_ type: NSButton.ButtonType) { buttonType = type }

    /// A button's object value is its state, as a number.
    open override var objectValue: Any? {
        get { state.rawValue }
        set {
            switch newValue {
            case let i as Int: state = NSControl.StateValue(rawValue: i)
            case let d as Double: state = NSControl.StateValue(rawValue: Int(d))
            case let s as String: state = NSControl.StateValue(rawValue: Int(Self.leadingNumber(s)))
            default: state = .off
            }
        }
    }

    open override var stringValue: String {
        get { String(state.rawValue) }
        set { objectValue = newValue }
    }

    var isCheckbox: Bool { buttonType == .switch }
    var isRadio: Bool { buttonType == .radio }

    /// Whether a click moves the state on (a momentary button keeps its).
    var changesState: Bool {
        switch buttonType {
        case .switch, .radio, .toggle, .pushOnPushOff, .onOff: true
        default: false
        }
    }

    open override func setNextState() {
        if isRadio { state = .on } else { super.setNextState() }
    }

    /// Return makes a default button.
    var isDefaultButton: Bool { keyEquivalent == "\r" }

    // MARK: Geometry

    static let bezelHeight: CGFloat = 23
    /// A small push button (`controlSize == .small`): an 18 px body and two rows of shadow.
    static let smallBezelHeight: CGFloat = 20
    var pushBezelHeight: CGFloat { controlSize == .small ? Self.smallBezelHeight : Self.bezelHeight }
    static let boxSize: CGFloat = 18
    static let titleGap: CGFloat = 4
    static let disclosureSize: CGFloat = 11
    static let disclosureGap: CGFloat = 3

    open override var cellSize: NSSize {
        let f = font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let tw = TextLine(buttonTitle, font: f).width.rounded(.up)
        if isCheckbox || isRadio { return NSSize(width: Self.boxSize + Self.titleGap + tw, height: Self.boxSize) }
        return NSSize(width: max(tw + 34, 69), height: pushBezelHeight)
    }

    /// The bezel's rectangle in a frame (see the file comment).
    func bezelRect(_ r: NSRect) -> NSRect {
        let h = pushBezelHeight
        guard r.height > h else { return r }
        let inset: CGFloat = r.width > 12 ? 6 : 0
        return NSRect(x: r.minX + inset, y: r.minY + ((r.height - h) / 2).rounded(.down),
                      width: r.width - 2 * inset, height: h)
    }

    /// The square of a checkbox or radio, at the left, centred vertically.
    func boxRect(_ r: NSRect) -> NSRect {
        let h: CGFloat = isRadio ? 17 : Self.boxSize
        return NSRect(x: r.minX, y: r.minY + ((r.height - h) / 2).rounded(.down), width: Self.boxSize, height: h)
    }

    // MARK: Drawing

    var drawState: DrawState {
        var s: DrawState = []
        if !isEnabled { s.insert(.disabled) }
        if isHighlighted { s.insert(.pressed) }
        switch state {
        case .on: if isCheckbox || isRadio || changesState { s.insert(.on) }
        case .mixed: s.insert(.mixed)
        default: break
        }
        return s
    }

    open override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard !isTransparent, let c = NSGraphicsContext.current?.cgContext else { return }
        let flipped = controlView.isFlipped
        if isCheckbox || isRadio {
            drawPart(isRadio ? "radio" : "checkbox", state: PartState(drawState), in: boxRect(cellFrame),
                     flipped: flipped, context: c)
            drawTitle(in: cellFrame, x: cellFrame.minX + Self.boxSize + Self.titleGap, flipped: flipped, context: c)
            return
        }
        if bezelStyle == .disclosure {
            // The triangle of a panel's "More Info" (the `disclosure` part, on
            // when open), then the title; no bezel.
            let box = NSRect(x: cellFrame.minX, y: cellFrame.minY + ((cellFrame.height - Self.disclosureSize) / 2).rounded(.down),
                             width: Self.disclosureSize, height: Self.disclosureSize)
            drawPart("disclosure", state: PartState(state == .on ? [.on] : []), in: box, flipped: flipped, context: c)
            drawTitle(in: cellFrame, x: cellFrame.minX + Self.disclosureSize + Self.disclosureGap, flipped: flipped, context: c)
            return
        }
        guard isBordered else {
            if image != nil { return drawImage(in: cellFrame, flipped: flipped) }
            drawTitle(in: cellFrame, x: nil, flipped: flipped, context: c)
            return
        }
        var s = drawState
        // A toggle pushed in looks pressed.
        if changesState, state == .on { s.insert(.pressed) }
        s.remove(.on)
        let useDefault = isDefaultButton && isEnabled && !s.contains(.pressed)
        let part = useDefault ? "button.default" : (controlSize == .small ? "button.small" : "button")
        drawPart(part, state: PartState(s, label: buttonTitle),
                 in: bezelRect(cellFrame), flipped: flipped, context: c)
    }

    func drawImage(in r: NSRect, flipped: Bool) {
        guard let image else { return }
        let size = image.size
        image._draw(upright: NSRect(x: (r.midX - size.width / 2).rounded(), y: (r.midY - size.height / 2).rounded(),
                                    width: size.width, height: size.height),
                    flipped: flipped, fraction: isEnabled ? 1 : 0.5)
    }

    /// The title beside a checkbox or radio (`x`), or centred for a
    /// borderless button.
    func drawTitle(in r: NSRect, x: CGFloat?, flipped: Bool, context c: CGContext) {
        guard !buttonTitle.isEmpty else { return }
        let f = font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let line = TextLine(buttonTitle, font: f)
        let left = x ?? (r.midX - line.width / 2)
        // Centre the cap height on the frame's middle.
        let mid = r.midY
        let baseline = flipped ? (mid + f.capHeight / 2).rounded() : (mid - f.capHeight / 2).rounded()
        let color = isEnabled ? (NSColor.controlTextColor.cgColor) : NSColor.disabledControlTextColor.cgColor
        line.draw(at: CGPoint(x: left, y: baseline), flipped: flipped, color: color, in: c)
    }
}

#if OTO_OBJC
@objc(NSButton) @objcMembers
#endif
@Responder
@MainActor
open class NSButton: NSControl {
    open override class var cellClass: AnyClass? { NSButtonCell.self }

    var buttonCell: NSButtonCell? { cell as? NSButtonCell }

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
    }

    /// A push button (10.12 spelling).
    public convenience init(title: String, target: AnyObject?, action: Selector?) {
        self.init(frame: .zero)
        self.title = title; self.target = target; self.action = action
        sizeToFit()
    }

    /// A checkbox (10.12 spelling).
    public convenience init(checkboxWithTitle title: String, target: AnyObject?, action: Selector?) {
        self.init(frame: .zero)
        setButtonType(.switch)
        self.title = title; self.target = target; self.action = action
        sizeToFit()
    }

    /// A radio button (10.12 spelling).
    public convenience init(radioButtonWithTitle title: String, target: AnyObject?, action: Selector?) {
        self.init(frame: .zero)
        setButtonType(.radio)
        self.title = title; self.target = target; self.action = action
        sizeToFit()
    }

    open var title: String {
        get { buttonCell?.title ?? "" }
        set { buttonCell?.title = newValue }
    }

    open var image: NSImage? {
        get { buttonCell?.image }
        set { buttonCell?.image = newValue }
    }

    open func setButtonType(_ type: ButtonType) { buttonCell?.setButtonType(type) }

    open var bezelStyle: BezelStyle {
        get { buttonCell?.bezelStyle ?? .rounded }
        set { buttonCell?.bezelStyle = newValue }
    }

    open var state: StateValue {
        get { cell?.state ?? .off }
        set { cell?.state = newValue }
    }

    open var allowsMixedState: Bool {
        get { cell?.allowsMixedState ?? false }
        set { cell?.allowsMixedState = newValue }
    }

    open var isBordered: Bool {
        get { cell?.isBordered ?? true }
        set { cell?.isBordered = newValue; needsDisplay = true }
    }

    open var isTransparent: Bool {
        get { buttonCell?.isTransparent ?? false }
        set { buttonCell?.isTransparent = newValue }
    }

    open var keyEquivalent: String {
        get { buttonCell?.keyEquivalent ?? "" }
        set { buttonCell?.keyEquivalent = newValue }
    }

    open var keyEquivalentModifierMask: NSEvent.ModifierFlags {
        get { buttonCell?.keyEquivalentModifierMask ?? [] }
        set { buttonCell?.keyEquivalentModifierMask = newValue }
    }

    open func highlight(_ flag: Bool) { cell?.isHighlighted = flag }

    /// Click the button from code: move its state on (for a toggle,
    /// checkbox or radio) and send its action.
    @IBAction open func performClick(_ sender: Any?) {
        guard isEnabled else { return }
        click()
    }

    private func click() {
        if let bc = buttonCell, bc.changesState {
            bc.setNextState()
            if bc.isRadio { turnOffSiblingRadios() }
        }
        sendAction(action, to: target)
    }

    /// Radios with the same superview and action are one group: turning
    /// one on turns the others off (10.8's rule; Jaguar grouped radios with
    /// NSMatrix, which comes later).
    private func turnOffSiblingRadios() {
        guard let parent = superview else { return }
        for case let b as NSButton in parent.subviews where b !== self {
            if b.buttonCell?.isRadio == true, b.action == action { b.state = .off }
        }
    }

    // MARK: Events

    private var tracking = false

    open override func mouseDown(with event: NSEvent) {
        guard isEnabled else { return }
        tracking = true
        highlight(true)
    }

    open override func mouseDragged(with event: NSEvent) {
        guard tracking else { return }
        highlight(isMousePoint(convert(event.locationInWindow, from: nil), in: bounds))
    }

    open override func mouseUp(with event: NSEvent) {
        guard tracking else { return }
        tracking = false
        let inside = isMousePoint(convert(event.locationInWindow, from: nil), in: bounds)
        highlight(false)
        if inside { click() }
    }

    /// The button's key equivalent: the characters (ignoring modifiers)
    /// and the modifiers named in its mask must match.
    open override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let k = keyEquivalent
        guard !k.isEmpty, isEnabled, !isHiddenOrHasHiddenAncestor else { return super.performKeyEquivalent(with: event) }
        let relevant: NSEvent.ModifierFlags = [.command, .option, .control, .shift]
        let mods = event.modifierFlags.intersection(relevant)
        let wanted = keyEquivalentModifierMask.intersection(relevant)
        let chars = event.charactersIgnoringModifiers ?? ""
        if chars == k || chars.lowercased() == k, mods.subtracting(.shift) == wanted.subtracting(.shift) {
            performClick(self)
            return true
        }
        return super.performKeyEquivalent(with: event)
    }
}
