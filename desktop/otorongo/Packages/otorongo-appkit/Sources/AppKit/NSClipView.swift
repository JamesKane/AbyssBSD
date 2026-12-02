// SPDX-License-Identifier: BSD-2-Clause
//
// NSClipView (PHASE4 S5.2): the window onto a document view. Scrolling moves
// its bounds' origin. It is flipped when its document is, so a flipped
// document starts at the top and any other at the bottom, as Cocoa has them.
//
// From Apple's pages. `scroll(to:)` goes where it is told; scrolling that a
// person asks for (the wheel, the scrollers, `NSView.scroll(_:)`) is kept
// within the document by `constrainBoundsRect(_:)`.

#if OTO_OBJC
@objc(NSClipView) @objcMembers
#endif
@Responder
@MainActor
open class NSClipView: NSView {
    private var _document: NSView?

    open var documentView: NSView? {
        get { _document }
        set {
            guard newValue !== _document else { return }
            _document?.removeFromSuperview()
            _document = newValue
            if let v = newValue {
                addSubview(v)
                // The bounds' origin becomes the document frame's (Apple's
                // page): its top if it is flipped, its bottom if not.
                setBoundsOrigin(v.frame.origin)
                v._enclosingClipResized()
            }
            needsDisplay = true
            superview?.reflectScrolledClipView(self)
        }
    }

    open override var isFlipped: Bool { _document?.isFlipped ?? false }

    open var drawsBackground = true { didSet { needsDisplay = true } }
    open var backgroundColor: NSColor = .white { didSet { needsDisplay = true } }

    /// The document view's frame, made at least as big as the clip view.
    open var documentRect: NSRect {
        guard let d = _document else { return bounds }
        var r = d.frame
        r.size.width = max(r.width, bounds.width)
        r.size.height = max(r.height, bounds.height)
        return r
    }

    /// What of the document view shows, in its own coordinates.
    open var documentVisibleRect: NSRect {
        guard let d = _document else { return .zero }
        return convert(bounds, to: d).intersection(d.bounds)
    }

    /// `proposedBounds` moved to lie within the document.
    open func constrainBoundsRect(_ proposedBounds: NSRect) -> NSRect {
        let d = documentRect
        var r = proposedBounds
        r.origin.x = min(max(r.minX, d.minX), max(d.minX, d.maxX - r.width))
        r.origin.y = min(max(r.minY, d.minY), max(d.minY, d.maxY - r.height))
        return r
    }

    open func scroll(to newOrigin: NSPoint) {
        guard newOrigin != bounds.origin else { return }
        setBoundsOrigin(newOrigin)
        superview?.reflectScrolledClipView(self)
    }

    /// Scroll to `origin` as far as the document allows; false when that is
    /// where it already is.
    func _scroll(constrainedTo origin: NSPoint) -> Bool {
        var wanted = NSRect(origin: origin, size: bounds.size)
        if let d = _document { wanted = convert(d.adjustScroll(convert(wanted, to: d)), from: d) }
        let to = constrainBoundsRect(NSRect(origin: wanted.origin, size: bounds.size)).origin
        guard to != bounds.origin else { return false }
        scroll(to: to)
        return true
    }

    @discardableResult
    open override func autoscroll(with event: NSEvent) -> Bool {
        let p = convert(event.locationInWindow, from: nil), shown = bounds
        func past(_ v: CGFloat, _ low: CGFloat, _ high: CGFloat) -> CGFloat {
            v < low ? v - low : v > high ? v - high : 0
        }
        let dx = past(p.x, shown.minX, shown.maxX), dy = past(p.y, shown.minY, shown.maxY)
        guard dx != 0 || dy != 0 else { return false }
        return _scroll(constrainedTo: NSPoint(x: shown.minX + dx, y: shown.minY + dy))
    }

    open override func setFrameSize(_ newSize: NSSize) {
        guard newSize != frame.size else { return }
        super.setFrameSize(newSize)
        _document?._enclosingClipResized()
        _settle()
    }

    open override func setBoundsOrigin(_ newOrigin: NSPoint) {
        guard newOrigin != bounds.origin else { return }
        super.setBoundsOrigin(newOrigin)
        _document?._visibleAreaChanged()
    }

    override func _subviewFrameChanged(_ view: NSView) {
        if view === _document { _settle() }
    }

    /// After a change of size: back within the document, and say so.
    private func _settle() {
        setBoundsOrigin(constrainBoundsRect(bounds).origin)
        superview?.reflectScrolledClipView(self)
    }

    open override func draw(_ dirtyRect: NSRect) {
        guard drawsBackground, let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(backgroundColor.cgColor)
        c.fill(dirtyRect)
    }
}
