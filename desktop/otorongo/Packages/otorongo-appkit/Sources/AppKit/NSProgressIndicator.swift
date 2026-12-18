// SPDX-License-Identifier: BSD-2-Clause
//
// NSProgressIndicator (PHASE5 T2), drawn with Appearance's `progress`
// (determinate; verified, copying-1/2) and `progress.indeterminate` (the
// barber pole; composed, no gallery image: REFERENCE-SCREENS §5). The bar is
// 16 px tall in a part 19 px high (shading below). The spinning style is not
// built: it draws the bar's indeterminate form.

@_spi(Otorongo) internal import Appearance

#if OTO_OBJC
@objc(NSProgressIndicator) @objcMembers
#endif
@MainActor
open class NSProgressIndicator: NSView {
    public enum Style: Int, Sendable { case bar = 0, spinning = 1 }

    open var minValue = 0.0 { didSet { needsDisplay = true } }
    open var maxValue = 100.0 { didSet { needsDisplay = true } }
    open var doubleValue = 0.0 {
        didSet { let c = min(max(doubleValue, minValue), maxValue); if c != doubleValue { doubleValue = c } else { needsDisplay = true } }
    }
    open var isIndeterminate = false { didSet { if isIndeterminate != oldValue { needsDisplay = true; if !isIndeterminate { stopTimer() } } } }
    open var style = Style.bar
    open var isDisplayedWhenStopped = true { didSet { needsDisplay = true } }
    open var usesThreadedAnimation = false
    open var isBezeled = true
    open var controlSize = NSControl.ControlSize.regular

    public override init(frame frameRect: NSRect) { super.init(frame: frameRect) }

    open override var isFlipped: Bool { true }

    open func increment(by delta: Double) { doubleValue += delta }

    // MARK: Animation (the barber pole)

    private var timer: Timer?
    private(set) var phase: Double = 0
    open private(set) var isAnimating = false
    /// Sixteen pixels a cycle, 0.05 s a step: about what Jaguar's turned.
    static let interval: TimeInterval = 0.05

    open func startAnimation(_ sender: Any?) {
        isAnimating = true
        needsDisplay = true
        guard isIndeterminate, timer == nil else { return }
        let t = Timer(fire: Date(timeIntervalSinceNow: Self.interval), interval: Self.interval, repeats: true) { [weak self] tm in
            guard let self else { return tm.invalidate() }
            MainActor.assumeIsolated { self.advance() }
        }
        RunLoop.current.add(t, forMode: .common)
        timer = t
    }

    open func stopAnimation(_ sender: Any?) {
        isAnimating = false
        stopTimer()
        needsDisplay = true
    }

    private func stopTimer() { timer?.invalidate(); timer = nil }

    /// One step of the stripes.
    func advance() {
        phase = (phase + 2).truncatingRemainder(dividingBy: 16)
        needsDisplay = true
    }

    /// The fill in pixels of the bar (the part's `$fill`).
    var fillWidth: CGFloat {
        let bar = bounds.width - 4
        guard maxValue > minValue, bar > 0 else { return 0 }
        return (bar * CGFloat((doubleValue - minValue) / (maxValue - minValue))).rounded()
    }

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        if !isAnimating, !isDisplayedWhenStopped, isIndeterminate { return }
        let rect = NSRect(x: bounds.minX, y: bounds.minY, width: bounds.width, height: 19)
        if isIndeterminate {
            drawPart("progress.indeterminate", state: PartState(parameters: ["phase": phase]), in: rect, flipped: true, context: c)
        } else {
            drawPart("progress", state: PartState(parameters: ["fill": Double(fillWidth)]), in: rect, flipped: true, context: c)
        }
    }

}
