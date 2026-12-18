// SPDX-License-Identifier: BSD-2-Clause
//
// NSSplitView (PHASE5 T2): panes along one axis with a divider between each
// pair. `isVertical` is Cocoa's: the dividers are vertical lines, the panes
// side by side. Thin dividers are one pixel (`rule.separator`); thick ones are
// Jaguar's 8-px bar with a dimple, **composed and unverified** (the gallery
// has no split view). Autosaving positions and the collapse animation are
// not built.

@_spi(Otorongo) internal import Appearance

public protocol NSSplitViewDelegate: AnyObject {
    @MainActor func splitView(_ splitView: NSSplitView, canCollapseSubview subview: NSView) -> Bool
    @MainActor func splitView(_ splitView: NSSplitView, constrainMinCoordinate proposedMin: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat
    @MainActor func splitView(_ splitView: NSSplitView, constrainMaxCoordinate proposedMax: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat
    @MainActor func splitView(_ splitView: NSSplitView, constrainSplitPosition proposedPosition: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat
    @MainActor func splitViewWillResizeSubviews(_ notification: Notification)
    @MainActor func splitViewDidResizeSubviews(_ notification: Notification)
}

@MainActor extension NSSplitViewDelegate {
    public func splitView(_ splitView: NSSplitView, canCollapseSubview subview: NSView) -> Bool { false }
    public func splitView(_ splitView: NSSplitView, constrainMinCoordinate proposedMin: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat { proposedMin }
    public func splitView(_ splitView: NSSplitView, constrainMaxCoordinate proposedMax: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat { proposedMax }
    public func splitView(_ splitView: NSSplitView, constrainSplitPosition proposedPosition: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat { proposedPosition }
    public func splitViewWillResizeSubviews(_ notification: Notification) {}
    public func splitViewDidResizeSubviews(_ notification: Notification) {}
}

#if OTO_OBJC
@objc(NSSplitView) @objcMembers
#endif
@MainActor
open class NSSplitView: NSView {
    public enum DividerStyle: Int, Sendable { case thick = 1, thin = 2, paneSplitter = 3 }
    public static let willResizeSubviewsNotification = Notification.Name("NSSplitViewWillResizeSubviewsNotification")
    public static let didResizeSubviewsNotification = Notification.Name("NSSplitViewDidResizeSubviewsNotification")

    open weak var delegate: (any NSSplitViewDelegate)?
    open var isVertical = false { didSet { adjustSubviews(); needsDisplay = true } }
    open var dividerStyle = DividerStyle.thick { didSet { adjustSubviews(); needsDisplay = true } }
    /// The smallest a pane may be dragged to without collapsing.
    open var minimumPaneLength: CGFloat = 20

    public override init(frame frameRect: NSRect) { super.init(frame: frameRect) }

    open override var isFlipped: Bool { true }

    open var dividerThickness: CGFloat { dividerStyle == .thin ? 1 : 8 }

    /// Panes are the subviews; each is laid out along the axis.
    private var length: CGFloat { isVertical ? bounds.width : bounds.height }
    private func along(_ r: NSRect) -> (CGFloat, CGFloat) { isVertical ? (r.minX, r.width) : (r.minY, r.height) }

    open func isSubviewCollapsed(_ subview: NSView) -> Bool { subview.isHidden || along(subview.frame).1 <= 0 }

    private func place(_ v: NSView, at pos: CGFloat, length len: CGFloat) {
        v.frame = isVertical ? NSRect(x: pos, y: 0, width: len, height: bounds.height) : NSRect(x: 0, y: pos, width: bounds.width, height: len)
    }

    /// Lay the panes out again at their present proportions to fill the view.
    open func adjustSubviews() {
        let panes = subviews
        guard !panes.isEmpty else { return }
        let gaps = CGFloat(panes.count - 1) * dividerThickness
        let room = max(0, length - gaps)
        let have = panes.reduce(CGFloat(0)) { $0 + (isSubviewCollapsed($1) ? 0 : max(0, along($1.frame).1)) }
        var pos: CGFloat = 0
        var used: CGFloat = 0
        for (i, v) in panes.enumerated() {
            let collapsed = isSubviewCollapsed(v)
            var len: CGFloat = 0
            if !collapsed {
                let share = have > 0 ? max(0, along(v.frame).1) / have : 1 / CGFloat(panes.count)
                len = i == panes.count - 1 ? room - used : (room * share).rounded()
            }
            len = max(0, len)
            place(v, at: pos, length: len)
            used += len
            pos += len + dividerThickness
        }
        needsDisplay = true
    }

    open override func resizeSubviews(withOldSize oldSize: NSSize) {
        let n = Notification(name: Self.willResizeSubviewsNotification, object: self)
        delegate?.splitViewWillResizeSubviews(n)
        adjustSubviews()
        let d = Notification(name: Self.didResizeSubviewsNotification, object: self)
        delegate?.splitViewDidResizeSubviews(d)
        NotificationCenter.default.post(d)
    }

    open override func setFrameSize(_ newSize: NSSize) {
        let old = frame.size
        super.setFrameSize(newSize)
        if old != newSize, !subviews.isEmpty { resizeSubviews(withOldSize: old) }
    }

    // MARK: Dividers

    open func rectOfDivider(at index: Int) -> NSRect {
        guard index >= 0, index < subviews.count - 1 else { return .zero }
        let v = subviews[index]
        let (p, l) = along(v.frame)
        let at = p + l
        return isVertical ? NSRect(x: at, y: 0, width: dividerThickness, height: bounds.height)
                          : NSRect(x: 0, y: at, width: bounds.width, height: dividerThickness)
    }

    /// The least and greatest the divider after pane `index` may be put at.
    func range(ofDivider index: Int) -> (CGFloat, CGFloat) {
        let panes = subviews
        let start = index == 0 ? 0 : along(panes[index].frame).0
        var lo = start + minimumPaneLength
        let nextStart = along(panes[index + 1].frame).0
        let nextEnd = nextStart + along(panes[index + 1].frame).1
        var hi = nextEnd - dividerThickness - minimumPaneLength
        if index + 1 == panes.count - 1 { hi = length - dividerThickness - minimumPaneLength }
        if let d = delegate {
            lo = d.splitView(self, constrainMinCoordinate: lo, ofSubviewAt: index)
            hi = d.splitView(self, constrainMaxCoordinate: hi, ofSubviewAt: index)
        }
        return (lo, max(lo, hi))
    }

    /// Put divider `index` at `position` (this view's coordinates along the axis).
    open func setPosition(_ position: CGFloat, ofDividerAt index: Int) {
        let panes = subviews
        guard index >= 0, index < panes.count - 1 else { return }
        var p = position
        if let d = delegate { p = d.splitView(self, constrainSplitPosition: p, ofSubviewAt: index) }
        let (lo, hi) = range(ofDivider: index)
        let before = panes[index], after = panes[index + 1]
        let start = along(before.frame).0
        if p < lo, delegate?.splitView(self, canCollapseSubview: before) == true, p < start + minimumPaneLength / 2 { p = start }
        else if p > hi, delegate?.splitView(self, canCollapseSubview: after) == true, p > hi + minimumPaneLength / 2 { p = length - dividerThickness }
        else { p = min(max(p, lo), hi) }
        let afterEnd = along(after.frame).0 + along(after.frame).1
        place(before, at: start, length: max(0, p - start))
        before.isHidden = p - start <= 0
        place(after, at: p + dividerThickness, length: max(0, afterEnd - p - dividerThickness))
        after.isHidden = afterEnd - p - dividerThickness <= 0
        let d = Notification(name: Self.didResizeSubviewsNotification, object: self)
        delegate?.splitViewDidResizeSubviews(d)
        NotificationCenter.default.post(d)
        needsDisplay = true
    }

    // MARK: Drawing and the mouse

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        for i in 0..<max(0, subviews.count - 1) {
            let r = rectOfDivider(at: i)
            if dividerStyle == .thin {
                drawPart(isVertical ? "rule.separator.vertical" : "rule.separator", in: r, flipped: true, context: c)
            } else {
                c.setFillColor(NSColor(calibratedWhite: 0.87, alpha: 1).cgColor)
                c.fill(r)
                c.setFillColor(NSColor(calibratedWhite: 0.6, alpha: 1).cgColor)
                c.fill(isVertical ? NSRect(x: r.minX, y: r.minY, width: 1, height: r.height) : NSRect(x: r.minX, y: r.minY, width: r.width, height: 1))
                // The dimple at the middle.
                let m = NSPoint(x: r.midX, y: r.midY)
                c.setFillColor(NSColor(calibratedWhite: 0.5, alpha: 1).cgColor)
                c.fillEllipse(in: NSRect(x: m.x - 2, y: m.y - 2, width: 4, height: 4))
            }
        }
    }

    private var dragging: Int?

    func dividerIndex(at p: NSPoint) -> Int? {
        for i in 0..<max(0, subviews.count - 1) {
            let r = rectOfDivider(at: i)
            // A thin divider is hard to hit: it takes a pixel either side.
            if r.insetBy(dx: isVertical ? -2 : 0, dy: isVertical ? 0 : -2).contains(p) { return i }
        }
        return nil
    }

    open override func mouseDown(with event: NSEvent) {
        dragging = dividerIndex(at: convert(event.locationInWindow, from: nil))
        if dragging == nil { super.mouseDown(with: event) }
    }

    open override func mouseDragged(with event: NSEvent) {
        guard let i = dragging else { return }
        let p = convert(event.locationInWindow, from: nil)
        let pos = (isVertical ? p.x : p.y) - dividerThickness / 2
        setPosition(pos, ofDividerAt: i)
    }

    open override func mouseUp(with event: NSEvent) { dragging = nil }
}
