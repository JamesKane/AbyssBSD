// SPDX-License-Identifier: BSD-2-Clause
//
// NSCell, NSActionCell and NSControl (PHASE3 P3.5). A control is a view that
// owns a cell; the cell holds the value and state and draws, the control
// takes the events and sends the action. As in Cocoa, the control's value
// accessors forward to its cell, and controls are flipped.
//
// Actions follow Cocoa (checked on a Mac, PHASE3 P3.0b): a control with an
// explicit target sends unchecked (a target without the action traps, as
// Cocoa raises); a control with no target sends up the responder chain.

extension NSControl {
    public typealias StateValue = NSControlStateValue
    public typealias ControlSize = NSControlSize
}

extension NSControlStateValue {
    /// The state's integer (Cocoa's NSInteger).
    var int: Int { rawValue }
}

#if OTO_OBJC
@objc(NSCell) @objcMembers
#endif
@MainActor
open class NSCell: NSObject {
    /// The value the cell shows: a string for a text cell, a number for a
    /// slider. The typed accessors convert, as Cocoa's do.
    open var objectValue: Any? {
        didSet { controlView?.needsDisplay = true }
    }
    open var state: NSControl.StateValue = .off { didSet { if state != oldValue { controlView?.needsDisplay = true } } }
    open var allowsMixedState = false
    open var isEnabled = true { didSet { controlView?.needsDisplay = true } }
    open var isHighlighted = false { didSet { if isHighlighted != oldValue { controlView?.needsDisplay = true } } }
    open var isEditable = false
    open var isSelectable = false
    open var isBordered = false
    open var isBezeled = false
    open var isContinuous = false
    open var font: NSFont? = NSFont.systemFont(ofSize: NSFont.systemFontSize)
    open var alignment: NSTextAlignment = .natural
    open var controlSize: NSControl.ControlSize = .regular
    open var tag = 0
    open var representedObject: Any?
    public weak var controlView: NSView?

    /// What the cell is drawn onto (Apple's page: a table drawing a cell in a
    /// selected row sets it to dark, and a text cell may then draw white
    /// text). Set by the control that draws the cell.
    open var backgroundStyle: NSView.BackgroundStyle = .normal {
        didSet { if backgroundStyle != oldValue { controlView?.needsDisplay = true } }
    }

    /// What the cell's contents are drawn onto: the same, but for a cell
    /// with a bezel of its own.
    open var interiorBackgroundStyle: NSView.BackgroundStyle { backgroundStyle }

    public required override init() { super.init() }

    public init(textCell string: String) {
        super.init()
        objectValue = string
    }

    open var title: String {
        get { stringValue }
        set { stringValue = newValue }
    }

    open var stringValue: String {
        get {
            switch objectValue {
            case let s as String: return s
            case let d as Double: return Self.format(d)
            case let i as Int: return String(i)
            case nil: return ""
            case let other?: return String(describing: other)
            }
        }
        set { objectValue = newValue }
    }

    open var doubleValue: Double {
        get {
            switch objectValue {
            case let d as Double: return d
            case let i as Int: return Double(i)
            case let s as String: return Self.leadingNumber(s)
            default: return 0
            }
        }
        set { objectValue = newValue }
    }

    open var floatValue: Float {
        get { Float(doubleValue) }
        set { doubleValue = Double(newValue) }
    }

    open var integerValue: Int {
        get { Int(doubleValue) }
        set { objectValue = newValue }
    }

    open var intValue: Int32 {
        get { Int32(truncatingIfNeeded: integerValue) }
        set { integerValue = Int(newValue) }
    }

    /// The state a click moves to: off → on → (mixed, if allowed) → off.
    open var nextState: Int {
        switch state {
        case .off: return NSControl.StateValue.on.rawValue
        case .on: return allowsMixedState ? NSControl.StateValue.mixed.rawValue : NSControl.StateValue.off.rawValue
        default: return NSControl.StateValue.off.rawValue
        }
    }

    open func setNextState() { state = NSControl.StateValue(rawValue: nextState) }

    /// The size the cell needs to draw its content.
    open var cellSize: NSSize { NSSize(width: 0, height: 0) }

    /// Draw the whole cell (frame and contents) in `cellFrame` of
    /// `controlView`'s coordinates.
    open func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        drawInterior(withFrame: cellFrame, in: controlView)
    }

    open func drawInterior(withFrame cellFrame: NSRect, in controlView: NSView) {}

    open func highlight(_ flag: Bool, withFrame cellFrame: NSRect, in controlView: NSView) {
        isHighlighted = flag
    }

    /// Cocoa's text for a number: integers without a fraction.
    static func format(_ d: Double) -> String {
        if d.rounded() == d, abs(d) < 1e15 { return String(Int(d)) }
        return String(d)
    }

    /// The number a string starts with, as Cocoa's `doubleValue` reads it
    /// (leading spaces skipped; 0 if none).
    static func leadingNumber(_ s: String) -> Double {
        var t = Substring(s).drop { $0 == " " || $0 == "\t" }
        var digits = ""
        if let f = t.first, f == "-" || f == "+" { digits.append(f); t = t.dropFirst() }
        var seenPoint = false
        for ch in t {
            if ch.isASCII, ch.isNumber { digits.append(ch) }
            else if ch == ".", !seenPoint { seenPoint = true; digits.append(ch) }
            else { break }
        }
        return Double(digits) ?? 0
    }
}

/// A cell that sends an action to a target.
#if OTO_OBJC
@objc(NSActionCell) @objcMembers
#endif
@MainActor
open class NSActionCell: NSCell {
    open weak var target: AnyObject?
    open var action: Selector?
}

/// The text-editing delegate of a text control (`NSControlTextEditingDelegate`
/// and the notifications `NSControl` posts; default implementations
/// natively).
public protocol NSControlTextEditingDelegate: AnyObject {
    @MainActor func controlTextDidBeginEditing(_ obj: Notification)
    @MainActor func controlTextDidChange(_ obj: Notification)
    @MainActor func controlTextDidEndEditing(_ obj: Notification)
}

@MainActor extension NSControlTextEditingDelegate {
    public func controlTextDidBeginEditing(_ obj: Notification) {}
    public func controlTextDidChange(_ obj: Notification) {}
    public func controlTextDidEndEditing(_ obj: Notification) {}
}

#if OTO_OBJC
@objc(NSControl) @objcMembers
#endif
@Responder
@MainActor
open class NSControl: NSView {
    public static let textDidBeginEditingNotification = Notification.Name("NSControlTextDidBeginEditingNotification")
    public static let textDidChangeNotification = Notification.Name("NSControlTextDidChangeNotification")
    public static let textDidEndEditingNotification = Notification.Name("NSControlTextDidEndEditingNotification")

    /// The cell this control uses; a subclass names its class.
    open class var cellClass: AnyClass? { NSActionCell.self }

    open var cell: NSCell? {
        didSet { cell?.controlView = self; needsDisplay = true }
    }

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        let c = (Self.cellClass as? NSCell.Type)?.init() ?? NSActionCell()
        c.controlView = self
        cell = c
    }

    /// Controls are flipped, as in Cocoa: y grows down from the top.
    open override var isFlipped: Bool { true }

    // MARK: Target and action

    open var target: AnyObject? {
        get { (cell as? NSActionCell)?.target }
        set { (cell as? NSActionCell)?.target = newValue }
    }

    open var action: Selector? {
        get { (cell as? NSActionCell)?.action }
        set { (cell as? NSActionCell)?.action = newValue }
    }

    /// Send `action` to `target` (nil: the responder chain) through the
    /// application. False when nobody handled a nil-targeted action.
    @discardableResult
    open func sendAction(_ action: Selector?, to target: Any?) -> Bool {
        guard let action else { return false }
        return NSApplication.shared.sendAction(action, to: target, from: self)
    }

    open var isContinuous: Bool {
        get { cell?.isContinuous ?? false }
        set { cell?.isContinuous = newValue }
    }

    // MARK: Values (forwarded to the cell)

    open var isEnabled: Bool {
        get { cell?.isEnabled ?? true }
        set { cell?.isEnabled = newValue; needsDisplay = true }
    }
    open var objectValue: Any? {
        get { cell?.objectValue }
        set { cell?.objectValue = newValue; needsDisplay = true }
    }
    open var stringValue: String {
        get { cell?.stringValue ?? "" }
        set { cell?.stringValue = newValue; needsDisplay = true }
    }
    open var doubleValue: Double {
        get { cell?.doubleValue ?? 0 }
        set { cell?.doubleValue = newValue; needsDisplay = true }
    }
    open var floatValue: Float {
        get { cell?.floatValue ?? 0 }
        set { cell?.floatValue = newValue; needsDisplay = true }
    }
    open var integerValue: Int {
        get { cell?.integerValue ?? 0 }
        set { cell?.integerValue = newValue; needsDisplay = true }
    }
    open var intValue: Int32 {
        get { cell?.intValue ?? 0 }
        set { cell?.intValue = newValue; needsDisplay = true }
    }
    open var font: NSFont? {
        get { cell?.font }
        set { cell?.font = newValue; needsDisplay = true }
    }
    open var alignment: NSTextAlignment {
        get { cell?.alignment ?? .natural }
        set { cell?.alignment = newValue; needsDisplay = true }
    }
    open var controlSize: ControlSize {
        get { cell?.controlSize ?? .regular }
        set { cell?.controlSize = newValue; needsDisplay = true }
    }
    open override var tag: Int {
        get { cell?.tag ?? 0 }
        set { cell?.tag = newValue }
    }

    /// Take the value of `sender` (Cocoa's takeXValueFrom: actions).
    @IBAction open func takeStringValueFrom(_ sender: Any?) {
        if let c = sender as? NSControl { stringValue = c.stringValue }
    }
    @IBAction open func takeDoubleValueFrom(_ sender: Any?) {
        if let c = sender as? NSControl { doubleValue = c.doubleValue }
    }
    @IBAction open func takeIntValueFrom(_ sender: Any?) {
        if let c = sender as? NSControl { intValue = c.intValue }
    }

    /// Resize to the cell's size.
    open func sizeToFit() {
        guard let s = cell?.cellSize, s.width > 0 else { return }
        setFrameSize(s)
    }

    open override func draw(_ dirtyRect: NSRect) {
        cell?.draw(withFrame: bounds, in: self)
    }

    /// Whether this control draws a focus ring when it is first responder
    /// (text fields; Jaguar's buttons take no keyboard focus without full
    /// keyboard access).
    var _drawsFocusRing: Bool { false }
}
