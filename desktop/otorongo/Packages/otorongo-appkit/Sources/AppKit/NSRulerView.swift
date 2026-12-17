// SPDX-License-Identifier: BSD-2-Clause
//
// NSRulerView and NSRulerMarker (PHASE5 T4, "ruler-lite"): the horizontal
// ruler above a text view, as Jaguar's TextEdit has it (reference
// `texteditor`, measured 2026-12-17):
//
// - a band of the window pinstripe, 26 rows for the ruler proper and the
//   accessory view's rows above them, a grey line under all of it;
// - in the ruler's rows: markers at the top (11 rows), the scale line
//   under them, then the ticks hanging from it: an eighth of an inch
//   1 row, a quarter 2, a half 3, an inch to the foot of the band with its
//   number to the right (7 pt);
// - ▶ at every half inch where the paragraph has no tab stops of its own;
//   the first-line indent as a block over a house pointing down at the top;
//   the right indent a house pointing down at the container's right edge.
//   The markers are drawn pixel by pixel, as the reference's bitmaps are.
// - The band is as wide as the scroll view, over the scroller too; the scale
//   line is black as far as the text view's clip view goes and grey after.
//
// Zero is the text's left edge. **Deviations from Cocoa:** a marker is
// drawn from a `Shape`, not an `NSImage`; markers can't be dragged or
// added with the mouse; inches only (`measurementUnits` is stored, not
// used); vertical rulers aren't drawn. **Unverified:** the ruler's
// pinstripe phase against the reference, and the left-indent marker (the
// reference's paragraph had none apart from the first-line one).

@_spi(Otorongo) internal import OtoText
public import Foundation

#if OTO_OBJC
@objc(NSRulerMarker) @objcMembers
#endif
@MainActor
open class NSRulerMarker: NSObject {
    public enum Shape: Sendable { case firstLineIndent, leftIndent, rightIndent, leftTab, rightTab, centerTab, decimalTab, defaultTab }

    open weak var ruler: NSRulerView?
    open var markerLocation: CGFloat { didSet { ruler?.needsDisplay = true } }
    open var shape: Shape
    open var isMovable = false
    open var isRemovable = false
    open var representedObject: Any?

    public init(rulerView: NSRulerView, markerLocation location: CGFloat, shape: Shape) {
        ruler = rulerView; markerLocation = location; self.shape = shape
        super.init()
    }
}

#if OTO_OBJC
@objc(NSRulerView) @objcMembers
#endif
@MainActor
open class NSRulerView: NSView {
    public enum Orientation: Int, Sendable { case horizontal, vertical }

    open weak var scrollView: NSScrollView?
    open var orientation: Orientation
    /// The view whose coordinates the ruler measures; its text's left edge is zero.
    open weak var clientView: NSView? { didSet { needsDisplay = true } }
    open var measurementUnits = "Inches"
    open var originOffset: CGFloat = 0 { didSet { needsDisplay = true } }
    /// The ruler proper, below the accessory.
    open var ruleThickness: CGFloat = 26 { didSet { scrollView?.tile() } }
    open var reservedThicknessForMarkers: CGFloat = 0
    open var reservedThicknessForAccessoryView: CGFloat = 0 { didSet { scrollView?.tile() } }
    open var accessoryView: NSView? {
        didSet {
            oldValue?.removeFromSuperview()
            if let a = accessoryView { addSubview(a) }
            needsLayoutAccessory()
        }
    }
    open private(set) var markers: [NSRulerMarker] = []
    /// Where the right indent is, from the left edge (nil: none drawn).
    open var rightIndentLocation: CGFloat? { didSet { needsDisplay = true } }

    public init(scrollView: NSScrollView?, orientation: Orientation) {
        self.scrollView = scrollView; self.orientation = orientation
        super.init(frame: .zero)
    }
    public override init(frame frameRect: NSRect) { orientation = .horizontal; super.init(frame: frameRect) }
    public required init?(coder: NSCoder) { fatalError("a ruler is not coded") }

    open override var isFlipped: Bool { true }

    open var requiredThickness: CGFloat {
        reservedThicknessForAccessoryView + max(ruleThickness, reservedThicknessForMarkers) + 1   // and the foot line
    }

    open func addMarker(_ marker: NSRulerMarker) { marker.ruler = self; markers.append(marker); needsDisplay = true }
    open func removeMarker(_ marker: NSRulerMarker) { markers.removeAll { $0 === marker }; needsDisplay = true }
    open func setMarkers(_ new: [NSRulerMarker]) { markers = new; for m in new { m.ruler = self }; needsDisplay = true }

    private func needsLayoutAccessory() { layoutAccessory(); needsDisplay = true }
    private func layoutAccessory() {
        accessoryView?.frame = NSRect(x: 0, y: 0, width: bounds.width, height: reservedThicknessForAccessoryView)
    }
    open override func setFrameSize(_ newSize: NSSize) { super.setFrameSize(newSize); layoutAccessory() }

    /// Where, in this view's x, the text's left edge is: the client's container origin and padding,
    /// less how far the clip view is scrolled sideways.
    var zero: CGFloat {
        var x = originOffset
        if let t = clientView as? NSTextView {
            x += t.textContainerOrigin.x + (t.textContainer?.lineFragmentPadding ?? 0)
        }
        if let clip = clientView?.superview as? NSClipView { x -= clip.bounds.minX }
        return x
    }

    // MARK: Drawing

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext, orientation == .horizontal else { return }
        // The window's stripes run on from its top: the part starts three rows above this view,
        // which is where `texteditor`'s are (measured; the window body's pinstripe has the same period).
        drawPart("pinstripe", in: NSRect(x: 0, y: -3, width: bounds.width, height: bounds.height + 3), flipped: true, context: c)
        let top = reservedThicknessForAccessoryView
        let ruler = NSRect(x: 0, y: top, width: bounds.width, height: ruleThickness)
        // The band's foot line.
        c.setFillColor(CGColor(gray: 0x93 / 255.0, alpha: 1))
        c.fill(CGRect(x: 0, y: bounds.maxY - 1, width: bounds.width, height: 1))
        drawScale(in: ruler, context: c)
        drawMarkers(in: ruler, context: c)
    }

    private func drawScale(in r: NSRect, context c: CGContext) {
        let x0 = zero.rounded()
        let baseline = r.minY + 11            // markers above, ticks below
        func grey(_ v: Int) -> CGColor { CGColor(gray: CGFloat(v) / 255, alpha: 1) }
        let end = (clientView?.superview as? NSClipView).map { $0.frame.maxX } ?? bounds.width
        // The scale line: a lighter line left of zero, black to the clip view's edge, grey after.
        c.setFillColor(grey(0x93))
        c.fill(CGRect(x: 0, y: baseline, width: max(0, x0), height: 1))
        c.fill(CGRect(x: max(0, end), y: baseline, width: max(0, bounds.width - end), height: 1))
        c.setFillColor(grey(0))
        c.fill(CGRect(x: max(0, x0), y: baseline, width: max(0, end - max(0, x0)), height: 1))
        let eighth: CGFloat = 9
        var i = Int((-x0 / eighth).rounded(.down))
        let font = NSFont.systemFont(ofSize: 9)
        while x0 + CGFloat(i) * eighth < end {
            let x = x0 + CGFloat(i) * eighth
            if x >= 0 {
                // An eighth hangs 1 row, a quarter 2, a half 3, an inch ten; the next row is a fainter one.
                let rows: Int, tail: Int?
                if i % 8 == 0 { rows = 10; tail = nil }
                else if i % 4 == 0 { rows = 3; tail = 0xc6 }
                else if i % 2 == 0 { rows = 2; tail = 0xaa }
                else { rows = 1; tail = 0x76 }
                c.setFillColor(grey(0))
                c.fill(CGRect(x: x, y: baseline + 1, width: 1, height: CGFloat(rows)))
                if let tail { c.setFillColor(grey(tail)); c.fill(CGRect(x: x, y: baseline + 1 + CGFloat(rows), width: 1, height: 1)) }
                if i % 8 == 0, i >= 0 {
                    TextLine(String(i / 8), font: font).draw(at: CGPoint(x: x + 3, y: baseline + 12), flipped: true, color: grey(0), in: c)
                }
            }
            i += 1
        }
    }

    private func drawMarkers(in r: NSRect, context c: CGContext) {
        let x0 = zero.rounded()
        c.setFillColor(CGColor(gray: 0, alpha: 1))
        let hasTabs = markers.contains { [.leftTab, .rightTab, .centerTab, .decimalTab].contains($0.shape) }
        if !hasTabs {
            var x: CGFloat = 36
            while x0 + x < bounds.width - 12 { draw(.defaultTab, at: x0 + x, top: r.minY, c); x += 36 }
        }
        for m in markers { draw(m.shape, at: x0 + m.markerLocation.rounded(), top: r.minY, c) }
        if let right = rightIndentLocation { draw(.rightIndent, at: x0 + right.rounded(), top: r.minY, c) }
    }

    /// Rows of pixels, each `(first column, width)` from `x`, from `top` down.
    private func rows(_ spans: [(Int, Int)], at x: CGFloat, top: CGFloat, _ c: CGContext) {
        for (k, span) in spans.enumerated() where span.1 > 0 {
            c.fill(CGRect(x: x + CGFloat(span.0), y: top + CGFloat(k), width: CGFloat(span.1), height: 1))
        }
    }

    /// A house pointing down, nine wide, its roof of four rows narrowing to a point under `x`.
    private static let roof: [(Int, Int)] = [(-4, 9), (-4, 9), (-3, 7), (-2, 5), (-1, 3), (0, 1)]

    private func draw(_ shape: NSRulerMarker.Shape, at x: CGFloat, top: CGFloat, _ c: CGContext) {
        c.setFillColor(CGColor(gray: 0, alpha: 1))
        switch shape {
        case .firstLineIndent:
            // A block of four rows, a gap, then the house (`texteditor`'s).
            rows([(-4, 9), (-4, 9), (-4, 9), (-4, 9), (0, 0)], at: x, top: top, c)
            rows(Self.roof, at: x, top: top + 5, c)
            c.fill(CGRect(x: x, y: top + 4, width: 1, height: 8))   // the bar down to the scale line
        case .leftIndent:
            // Pointing up, at the foot of the markers' room.
            let up = Array(Self.roof.reversed())
            rows(up + [(-4, 9), (-4, 9)], at: x, top: top + 12, c)
        case .rightIndent:
            rows(Self.roof, at: x, top: top + 5, c)
        case .leftTab, .defaultTab:
            // ▶: 1 wide at the ends and 6 in the middle.
            rows((0..<11).map { (0, min($0, 10 - $0) + 1) }, at: x, top: top, c)
        case .rightTab:
            rows((0..<11).map { let w = min($0, 10 - $0) + 1; return (6 - w, w) }, at: x - 5, top: top, c)
        case .centerTab:
            rows((0..<11).map { let w = 2 * min(min($0, 10 - $0), 3) + 1; return (-w / 2, w) }, at: x, top: top, c)
        case .decimalTab:
            c.fillEllipse(in: CGRect(x: x - 4, y: top + 1, width: 8, height: 8))
        }
    }
}
