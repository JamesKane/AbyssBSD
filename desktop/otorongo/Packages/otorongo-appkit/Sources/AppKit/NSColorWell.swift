// SPDX-License-Identifier: BSD-2-Clause
//
// NSColorWell (PHASE5 T2): a bevelled square holding a colour. Composed from
// the push button's bezel and a swatch inset in it; **unverified** (the
// gallery has no colour well: REFERENCE-SCREENS §5). A click makes it
// active, as Cocoa's, and an active well tells the colour panel (T3) when
// that exists; until then `activate(_:)` and `color` are the whole of it.

@_spi(Otorongo) internal import Appearance

#if OTO_OBJC
@objc(NSColorWell) @objcMembers
#endif
@Responder
@MainActor
open class NSColorWell: NSControl {
    public static let colorDidChangeNotification = Notification.Name("NSColorPanelColorDidChangeNotification")

    open var color: NSColor = NSColor(calibratedRed: 0.4, green: 0.4, blue: 1, alpha: 1) {
        didSet { needsDisplay = true }
    }
    open var isBordered = true { didSet { needsDisplay = true } }
    open private(set) var isActive = false { didSet { needsDisplay = true } }
    private var pressed = false { didSet { needsDisplay = true } }

    public override init(frame frameRect: NSRect) { super.init(frame: frameRect) }

    open override var isFlipped: Bool { true }

    /// Colours dragged or panel-chosen arrive here.
    open func takeColor(from sender: Any?) {
        if let w = sender as? NSColorWell { color = w.color }
    }

    open func activate(_ exclusive: Bool) {
        if exclusive { for w in window?.contentView?._allSubviews.compactMap({ $0 as? NSColorWell }) ?? [] where w !== self { w.deactivate() } }
        isActive = true
        _showPanel()
    }

    open func deactivate() { isActive = false }

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        var s: DrawState = []
        if !isEnabled { s.insert(.disabled) }
        if pressed || isActive { s.insert(.pressed) }
        if isBordered { drawPart("button", state: PartState(s), in: bounds, flipped: true, context: c) }
        let swatch = bounds.insetBy(dx: isBordered ? 8 : 0, dy: isBordered ? 5 : 0)
        c.setFillColor(color.cgColor)
        c.fill(swatch)
        c.setStrokeColor(NSColor.black.cgColor)
        c.setLineWidth(1)
        c.stroke(swatch.insetBy(dx: 0.5, dy: 0.5))
    }

    open override func mouseDown(with event: NSEvent) {
        guard isEnabled else { return }
        pressed = true
        activate(true)
    }

    open override func mouseUp(with event: NSEvent) {
        pressed = false
        sendAction(action, to: target)
    }
}

extension NSView {
    /// This view and everything under it.
    var _allSubviews: [NSView] { [self] + subviews.flatMap(\._allSubviews) }
}
