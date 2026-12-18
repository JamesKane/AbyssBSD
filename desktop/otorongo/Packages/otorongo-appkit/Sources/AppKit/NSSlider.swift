// SPDX-License-Identifier: BSD-2-Clause
//
// NSSlider and NSSliderCell (PHASE3 P3.5), drawn with Appearance's
// `slider` part (power-1, keyboard-1). The part is 25 px tall with ticks
// below the track (ticks hang under it, 20–24); the knob's centre travels
// from 8.5 to w-8.5. A vertical slider (taller than wide) is the same part
// turned a quarter: no gallery reference shows one, so it takes the
// REFERENCE-SCREENS §5 route (refcheck/slider-vertical.md). Tick marks
// above the track are not drawn by the part and are not offered.

@_spi(Otorongo) internal import Appearance

extension NSSlider {
    public typealias TickMarkPosition = NSTickMarkPosition
}

#if OTO_OBJC
@objc(NSSliderCell) @objcMembers
#endif
@MainActor
open class NSSliderCell: NSActionCell {
    open var minValue: Double = 0 { didSet { controlView?.needsDisplay = true } }
    open var maxValue: Double = 1 { didSet { controlView?.needsDisplay = true } }
    open var numberOfTickMarks = 0 { didSet { controlView?.needsDisplay = true } }
    open var tickMarkPosition: NSSlider.TickMarkPosition = .below
    open var allowsTickMarkValuesOnly = false
    /// A value past which the track is lightened (the display's sleep may not outlast the computer's:
    /// power-1's second slider; the `slider` part's `graduated` and `limit`). nil: none.
    open var limitValue: Double? { didSet { controlView?.needsDisplay = true } }

    public required init() {
        super.init()
        objectValue = 0.0
        isContinuous = true
    }

    /// The value, kept within the range (and on a tick, if asked).
    open override var objectValue: Any? {
        get { super.objectValue }
        set {
            var d: Double
            switch newValue {
            case let x as Double: d = x
            case let i as Int: d = Double(i)
            case let s as String: d = Self.leadingNumber(s)
            default: d = minValue
            }
            d = min(max(d, minValue), maxValue)
            if allowsTickMarkValuesOnly, numberOfTickMarks > 1 { d = closestTickMarkValue(to: d) }
            super.objectValue = d
        }
    }

    open func closestTickMarkValue(to value: Double) -> Double {
        guard numberOfTickMarks > 1, maxValue > minValue else { return value }
        let step = (maxValue - minValue) / Double(numberOfTickMarks - 1)
        return minValue + ((value - minValue) / step).rounded() * step
    }

    open func tickMarkValue(at index: Int) -> Double {
        guard numberOfTickMarks > 1 else { return minValue }
        return minValue + Double(index) * (maxValue - minValue) / Double(numberOfTickMarks - 1)
    }

    /// The value as a fraction of the range.
    var fraction: Double {
        maxValue > minValue ? (doubleValue - minValue) / (maxValue - minValue) : 0
    }

    func isVertical(_ r: NSRect) -> Bool { r.height > r.width }

    open override var cellSize: NSSize { NSSize(width: 100, height: numberOfTickMarks > 0 ? 25 : 21) }

    /// The part's rectangle in the slider's along-axis space: `length` long.
    static let partHeight: CGFloat = 25

    open override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        var s: DrawState = []
        if !isEnabled { s.insert(.disabled) }
        var params: [String: Double] = [
            "value": fraction,
            "ticks": numberOfTickMarks > 0 ? 1 : 0,
            "tickCount": Double(numberOfTickMarks),
        ]
        if let l = limitValue, maxValue > minValue {
            let length = isVertical(cellFrame) ? cellFrame.height : cellFrame.width
            params["graduated"] = 1
            params["limit"] = 8.5 + Double((l - minValue) / (maxValue - minValue)) * Double(length - 17)
        }
        // The part places at most 13 ticks by count; more go by spacing,
        // the knob's travel (the length less 17) over the gaps between them
        // (power-1: 16 ticks, 22 px apart; refcheck appkit-slider@power-1).
        if numberOfTickMarks > 13 {
            let length = isVertical(cellFrame) ? cellFrame.height : cellFrame.width
            params["tickCount"] = 0
            params["tickSpacing"] = Double(length - 17) / Double(numberOfTickMarks - 1)
        }
        let state = PartState(s, parameters: params)
        let flipped = controlView.isFlipped
        if isVertical(cellFrame) {
            // Turn the horizontal part a quarter: its length runs down the
            // frame, the knob points right, ticks to the right. The value
            // grows upward, as Cocoa's vertical sliders do.
            c.saveGState()
            if flipped {
                c.translateBy(x: cellFrame.minX, y: cellFrame.maxY)
                c.rotate(by: -.pi / 2)
            } else {
                c.translateBy(x: cellFrame.minX, y: cellFrame.minY)
                c.rotate(by: .pi / 2)
                c.scaleBy(x: 1, y: -1)
            }
            drawPart("slider", state: state, in: NSRect(x: 0, y: 0, width: cellFrame.height, height: Self.partHeight),
                     flipped: true, context: c)
            c.restoreGState()
        } else {
            drawPart("slider", state: state,
                     in: NSRect(x: cellFrame.minX, y: cellFrame.minY, width: cellFrame.width, height: Self.partHeight),
                     flipped: flipped, context: c)
        }
    }

    /// The value at a point of the frame: the knob's centre under it.
    func value(at p: NSPoint, in r: NSRect, flipped: Bool) -> Double {
        let f: Double
        if isVertical(r) {
            let along = flipped ? r.maxY - p.y : p.y - r.minY
            f = Double((along - 8.5) / max(r.height - 17, 1))
        } else {
            f = Double((p.x - r.minX - 8.5) / max(r.width - 17, 1))
        }
        return minValue + min(max(f, 0), 1) * (maxValue - minValue)
    }
}

#if OTO_OBJC
@objc(NSSlider) @objcMembers
#endif
@Responder
@MainActor
open class NSSlider: NSControl {
    open override class var cellClass: AnyClass? { NSSliderCell.self }

    var sliderCell: NSSliderCell? { cell as? NSSliderCell }

    /// A slider over a range (10.12 spelling).
    public convenience init(value: Double, minValue: Double, maxValue: Double, target: AnyObject?, action: Selector?) {
        self.init(frame: NSRect(x: 0, y: 0, width: 100, height: 21))
        self.minValue = minValue; self.maxValue = maxValue
        doubleValue = value
        self.target = target; self.action = action
    }

    open var minValue: Double {
        get { sliderCell?.minValue ?? 0 }
        set { sliderCell?.minValue = newValue }
    }
    open var maxValue: Double {
        get { sliderCell?.maxValue ?? 1 }
        set { sliderCell?.maxValue = newValue }
    }
    open var numberOfTickMarks: Int {
        get { sliderCell?.numberOfTickMarks ?? 0 }
        set { sliderCell?.numberOfTickMarks = newValue }
    }
    open var tickMarkPosition: TickMarkPosition {
        get { sliderCell?.tickMarkPosition ?? .below }
        set { sliderCell?.tickMarkPosition = newValue }
    }
    /// See `NSSliderCell.limitValue`.
    open var limitValue: Double? {
        get { sliderCell?.limitValue }
        set { sliderCell?.limitValue = newValue }
    }
    open var allowsTickMarkValuesOnly: Bool {
        get { sliderCell?.allowsTickMarkValuesOnly ?? false }
        set { sliderCell?.allowsTickMarkValuesOnly = newValue }
    }
    /// Whether the slider runs up and down (its frame is taller than wide).
    open var isVertical: Bool { bounds.height > bounds.width }

    open func closestTickMarkValue(to value: Double) -> Double { sliderCell?.closestTickMarkValue(to: value) ?? value }
    open func tickMarkValue(at index: Int) -> Double { sliderCell?.tickMarkValue(at: index) ?? 0 }

    // MARK: Events

    private var tracking = false

    open override func mouseDown(with event: NSEvent) {
        guard isEnabled else { return }
        tracking = true
        track(event)
    }

    open override func mouseDragged(with event: NSEvent) {
        guard tracking else { return }
        track(event)
    }

    open override func mouseUp(with event: NSEvent) {
        guard tracking else { return }
        tracking = false
        track(event, final: true)
    }

    /// Jaguar's slider: a click on the track moves the knob there; the
    /// action goes on every move when continuous, else on release.
    private func track(_ event: NSEvent, final: Bool = false) {
        guard let sc = sliderCell else { return }
        let before = sc.doubleValue
        sc.doubleValue = sc.value(at: convert(event.locationInWindow, from: nil), in: bounds, flipped: isFlipped)
        needsDisplay = true
        if final ? !isContinuous || sc.doubleValue != before : (isContinuous && sc.doubleValue != before) {
            sendAction(action, to: target)
        }
    }
}
