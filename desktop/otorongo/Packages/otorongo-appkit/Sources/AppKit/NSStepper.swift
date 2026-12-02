// SPDX-License-Identifier: BSD-2-Clause
//
// NSStepper (PHASE5 T2), drawn with Appearance's `stepper` (15×24; timedate-1).
// The upper half steps up and the lower half down; held, it repeats.
// `pressed` darkens the whole part: the reference has no half-pressed look.

@_spi(Otorongo) internal import Appearance

#if OTO_OBJC
@objc(NSStepper) @objcMembers
#endif
@Responder
@MainActor
open class NSStepper: NSControl {
    open var minValue = 0.0 { didSet { clamp() } }
    open var maxValue = 59.0 { didSet { clamp() } }
    open var increment = 1.0
    open var valueWraps = true
    open var autorepeat = true
    private var value = 0.0

    private var pressedPart = false { didSet { if pressedPart != oldValue { needsDisplay = true } } }
    private var direction = 0
    private var repeating: Timer?
    var _repeatDelay: TimeInterval = 0.4
    var _repeatInterval: TimeInterval = 0.1

    public override init(frame frameRect: NSRect) { super.init(frame: frameRect) }

    open override var isFlipped: Bool { true }

    open override var doubleValue: Double {
        get { value }
        set { value = newValue; clamp(); needsDisplay = true }
    }
    open override var integerValue: Int { get { Int(value.rounded()) } set { doubleValue = Double(newValue) } }
    open override var intValue: Int32 { get { Int32(value.rounded()) } set { doubleValue = Double(newValue) } }
    open override var floatValue: Float { get { Float(value) } set { doubleValue = Double(newValue) } }

    private func clamp() { value = min(max(value, minValue), maxValue) }

    /// One step, up (+1) or down (-1); at an end it wraps or stays.
    func step(_ dir: Int) {
        let next = value + Double(dir) * increment
        if next > maxValue { value = valueWraps ? minValue : maxValue }
        else if next < minValue { value = valueWraps ? maxValue : minValue }
        else { value = next }
        needsDisplay = true
        sendAction(action, to: target)
    }

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        var s: DrawState = []
        if !isEnabled { s.insert(.disabled) }
        if pressedPart { s.insert(.pressed) }
        drawPart("stepper", state: PartState(s), in: NSRect(x: 0, y: 0, width: 15, height: 24), flipped: true, context: c)
    }

    open override func mouseDown(with event: NSEvent) {
        guard isEnabled else { return }
        let p = convert(event.locationInWindow, from: nil)
        direction = p.y < bounds.midY ? 1 : -1
        pressedPart = true
        step(direction)
        guard autorepeat else { return }
        let t = Timer(fire: Date(timeIntervalSinceNow: _repeatDelay), interval: _repeatInterval, repeats: true) { [weak self] tm in
            guard let self else { return tm.invalidate() }
            if MainActor.assumeIsolated({ self.pressedPart }) { MainActor.assumeIsolated { self.step(self.direction) } } else { tm.invalidate() }
        }
        RunLoop.current.add(t, forMode: .common)
        repeating = t
    }

    open override func mouseUp(with event: NSEvent) {
        pressedPart = false
        repeating?.invalidate(); repeating = nil
    }

    var _isRepeating: Bool { repeating != nil }
}
