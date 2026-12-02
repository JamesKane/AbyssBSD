// SPDX-License-Identifier: BSD-2-Clause
//
// NSScroller (PHASE4 S5.2): Jaguar's scroll bar, 15 points across, with both
// arrows together at the far end. It is drawn from Appearance's
// `scrolltrack`, `scrollthumb` and `scrollarrow` parts, laid out as the
// refcheck recipes lay them (scroller-h on openfile; scroller-v on
// filemanager-2): the channel takes all but the last 32 points, then two
// arrow boxes of 16. A scroller with nothing to scroll is an empty channel
// (`scrolltrack.disabled`, display-1; the horizontal one is that turned,
// which no reference shows).
//
// **Not as the Mac:** events come to a view one at a time, so
// `trackKnob(with:)` starts a drag and returns; the drag's own events carry
// it on. A pressed arrow looks as it did (the gallery shows none). The
// shortest thumb (18 points) and the repeat timings are not measured.

@_spi(Otorongo) internal import Appearance

extension NSScroller {
    public typealias Part = NSScrollerPart
    public typealias Style = NSScrollerStyle
}

#if OTO_OBJC
@objc(NSScroller) @objcMembers
#endif
@Responder
@MainActor
open class NSScroller: NSControl {
    static let width: CGFloat = 15
    static let arrowLength: CGFloat = 16
    static let minimumKnob: CGFloat = 18
    /// How far short of the channel's start (the end without arrows) the
    /// knob stops (filemanager-2, -3 and -4, each at its start). Its length
    /// is its share of what is left, which gives filemanager-2's to a point.
    static let knobInset: CGFloat = 6
    static let repeatDelay: TimeInterval = 0.3
    static let repeatInterval: TimeInterval = 0.05

    /// The width of a scroller. Jaguar's small scroller is in no reference:
    /// every size is the regular one.
    open class func scrollerWidth(for controlSize: NSControl.ControlSize, scrollerStyle: Style) -> CGFloat { 15 }

    /// How much of the document shows, 0…1: the knob's share of its slot.
    open var knobProportion: CGFloat = 1 {
        didSet {
            let p = min(max(knobProportion, 0), 1)
            if p != knobProportion { knobProportion = p }
            if p != oldValue { needsDisplay = true }
        }
    }

    private var _value = 0.0
    /// Where in the document the view is: 0 the top or left, 1 the end.
    open override var doubleValue: Double {
        get { _value }
        set {
            let v = newValue.isNaN ? 0 : min(max(newValue, 0), 1)
            guard v != _value else { return }
            _value = v
            needsDisplay = true
        }
    }

    /// A scroller has no cell: every reading of its value is this one's.
    open override var floatValue: Float {
        get { Float(doubleValue) }
        set { doubleValue = Double(newValue) }
    }
    open override var integerValue: Int {
        get { Int(doubleValue) }
        set { doubleValue = Double(newValue) }
    }
    open override var intValue: Int32 {
        get { Int32(doubleValue) }
        set { doubleValue = Double(newValue) }
    }

    /// What the person is doing, while the action is sent.
    open private(set) var hitPart: Part = .noPart

    var _isVertical: Bool { bounds.height >= bounds.width }

    /// Whether there is anything to scroll.
    private var scrolls: Bool { isEnabled && knobProportion < 1 }

    // MARK: Geometry

    private var length: CGFloat { _isVertical ? bounds.height : bounds.width }
    private var slotLength: CGFloat { max(0, length - 2 * Self.arrowLength) }

    /// A stretch along the scroller as a rectangle of it.
    private func along(_ start: CGFloat, _ size: CGFloat) -> NSRect {
        _isVertical ? NSRect(x: 0, y: start, width: bounds.width, height: size)
            : NSRect(x: start, y: 0, width: size, height: bounds.height)
    }

    /// How far the knob goes: the slot, short of its start by `knobInset`.
    private var travel: CGFloat { max(0, slotLength - Self.knobInset) }

    /// The knob's start and length along its slot.
    private var knob: (start: CGFloat, length: CGFloat)? {
        let room = travel
        guard scrolls, room > Self.minimumKnob else { return nil }
        let size = min(room, max(Self.minimumKnob, (room * knobProportion).rounded()))
        return (Self.knobInset + ((room - size) * CGFloat(_value)).rounded(), size)
    }

    /// Where `part` is, in the scroller's coordinates; empty if it isn't
    /// there.
    open func rect(for partCode: Part) -> NSRect {
        let slot = slotLength, arrow = min(Self.arrowLength, length / 2)
        switch partCode {
        case .knobSlot: return along(0, slot)
        case .knob: return knob.map { along($0.start, $0.length) } ?? .zero
        case .decrementPage: return knob.map { along(0, $0.start) } ?? .zero
        case .incrementPage: return knob.map { along($0.start + $0.length, slot - $0.start - $0.length) } ?? .zero
        case .decrementLine: return scrolls ? along(slot, arrow) : .zero
        case .incrementLine: return scrolls ? along(slot + arrow, arrow) : .zero
        default: return .zero
        }
    }

    /// The part at `point`, in the window's coordinates.
    open func testPart(_ point: NSPoint) -> Part {
        let p = convert(point, from: nil)
        for part: Part in [.knob, .decrementLine, .incrementLine, .decrementPage, .incrementPage]
        where rect(for: part).contains(p) {
            return part
        }
        return .noPart
    }

    // MARK: Drawing

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let vertical = _isVertical
        guard scrolls else {
            if vertical {
                drawPart("scrolltrack.disabled", in: bounds, flipped: true, context: c)
            } else {
                // The vertical channel with its axes swapped.
                c.saveGState()
                c.concatenate(CGAffineTransform(a: 0, b: 1, c: 1, d: 0, tx: 0, ty: 0))
                drawPart("scrolltrack.disabled", in: NSRect(x: 0, y: 0, width: bounds.height, height: bounds.width),
                         flipped: true, context: c)
                c.restoreGState()
            }
            return
        }
        let slot = rect(for: .knobSlot)
        if !slot.isEmpty {
            drawPart(vertical ? "scrolltrack" : "scrolltrack.h", in: slot, flipped: true, context: c)
        }
        let thumb = rect(for: .knob)
        if !thumb.isEmpty {
            drawPart(vertical ? "scrollthumb" : "scrollthumb.h", in: thumb, flipped: true, context: c)
        }
        drawPart(vertical ? "scrollarrow.up" : "scrollarrow.left", in: rect(for: .decrementLine),
                 flipped: true, context: c)
        // `active` is the part's end box.
        drawPart(vertical ? "scrollarrow.down" : "scrollarrow.right", state: PartState(.active),
                 in: rect(for: .incrementLine), flipped: true, context: c)
    }

    // MARK: Events

    /// Where along the knob it was taken hold of; nil unless dragging it.
    private var grab: CGFloat?
    private var repeating: Timer?
    private var pointer = NSPoint.zero

    private func offset(_ p: NSPoint) -> CGFloat { _isVertical ? p.y : p.x }

    open override func mouseDown(with event: NSEvent) {
        guard scrolls else { return }
        pointer = event.locationInWindow
        var part = testPart(pointer)
        switch part {
        case .noPart:
            return
        case .knob:
            trackKnob(with: event)
        default:
            // With Option, an arrow moves a page (Apple's NSScrollView
            // pages).
            if event.modifierFlags.contains(.option) {
                if part == .decrementLine { part = .decrementPage }
                if part == .incrementLine { part = .incrementPage }
            }
            stopRepeating()
            send(part)
            let held = part
            // `Timer(fire:interval:repeats:)`: on these toolchains the
            // shorter spelling fires at once.
            let timer = Timer(fire: Date(timeIntervalSinceNow: Self.repeatDelay), interval: Self.repeatInterval,
                              repeats: true) { [weak self] _ in
                MainActor.assumeIsolated { self?._repeat(held) }
            }
            RunLoop.current.add(timer, forMode: .common)
            repeating = timer
        }
    }

    /// Whether a held arrow or channel is repeating (for tests).
    var _isRepeating: Bool { repeating != nil }

    /// One repeat of a held arrow or channel. Paging stops when the knob
    /// reaches the pointer.
    func _repeat(_ part: Part) {
        if part == .decrementPage || part == .incrementPage, testPart(pointer) == .knob { return }
        send(part)
    }

    private func stopRepeating() {
        repeating?.invalidate()
        repeating = nil
    }

    /// Drag the knob from `event`, a press in it.
    open func trackKnob(with event: NSEvent) {
        guard let k = knob else { return }
        grab = offset(convert(event.locationInWindow, from: nil)) - k.start
    }

    open override func mouseDragged(with event: NSEvent) {
        pointer = event.locationInWindow
        guard let grab, let k = knob, travel > k.length else { return }
        let before = _value
        doubleValue = Double((offset(convert(pointer, from: nil)) - grab - Self.knobInset) / (travel - k.length))
        if _value != before { send(.knob) }
    }

    open override func mouseUp(with event: NSEvent) {
        grab = nil
        stopRepeating()
    }

    open override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil {
            stopRepeating()
            grab = nil
        }
    }

    private func send(_ part: Part) {
        hitPart = part
        sendAction(action, to: target)
        hitPart = .noPart
    }
}
