// SPDX-License-Identifier: BSD-2-Clause
//
// NSScrollView (PHASE4 S5.2): a clip view, its scrollers and a border.
// Jaguar's scrollers take their own room: the vertical one at the right, the
// horizontal one at the bottom, and a blank square where they meet (drawn
// white; no reference shows that corner in a plain scroll view).
//
// A table document's header stands above the clip view, with the table's
// corner view over the vertical scroller.
//
// From Apple's pages. The line and page amounts start at 10, and the border
// at none; neither default is on those pages. The bezel and groove borders
// are both drawn as the list's frame (`listview.frame`, display-1).

@_spi(Otorongo) internal import Appearance

#if OTO_OBJC
@objc(NSScrollView) @objcMembers
#endif
@Responder
@MainActor
open class NSScrollView: NSView {
    private var _clip: NSClipView

    public override init(frame frameRect: NSRect) {
        _clip = NSClipView(frame: NSRect(origin: .zero, size: frameRect.size))
        super.init(frame: frameRect)
        addSubview(_clip)
    }

    /// Laid out from the top.
    open override var isFlipped: Bool { true }

    // MARK: Contents

    open var contentView: NSClipView {
        get { _clip }
        set {
            guard newValue !== _clip else { return }
            _clip.removeFromSuperview()
            _clip = newValue
            addSubview(newValue)
            tile()
        }
    }

    open var documentView: NSView? {
        get { _clip.documentView }
        set {
            _clip.documentView = newValue
            tile()
        }
    }

    open var documentVisibleRect: NSRect { _clip.documentVisibleRect }
    /// The size of the clip view: what is left for the document.
    open var contentSize: NSSize { _clip.frame.size }

    open var drawsBackground: Bool {
        get { _clip.drawsBackground }
        set {
            _clip.drawsBackground = newValue
            needsDisplay = true
        }
    }
    open var backgroundColor: NSColor {
        get { _clip.backgroundColor }
        set {
            _clip.backgroundColor = newValue
            needsDisplay = true
        }
    }

    open var borderType: NSBorderType = .noBorder { didSet { if borderType != oldValue { tile() } } }

    // MARK: Scrollers

    private var _vertical: NSScroller?
    private var _horizontal: NSScroller?

    open var hasVerticalScroller = false {
        didSet {
            if hasVerticalScroller, _vertical == nil { verticalScroller = makeScroller(vertical: true) }
            tile()
        }
    }
    open var hasHorizontalScroller = false {
        didSet {
            if hasHorizontalScroller, _horizontal == nil { horizontalScroller = makeScroller(vertical: false) }
            tile()
        }
    }
    open var autohidesScrollers = false { didSet { if autohidesScrollers != oldValue { tile() } } }

    open var verticalScroller: NSScroller? {
        get { _vertical }
        set {
            guard newValue !== _vertical else { return }
            _vertical?.removeFromSuperview()
            _vertical = newValue
            adopt(newValue)
        }
    }
    open var horizontalScroller: NSScroller? {
        get { _horizontal }
        set {
            guard newValue !== _horizontal else { return }
            _horizontal?.removeFromSuperview()
            _horizontal = newValue
            adopt(newValue)
        }
    }

    private func makeScroller(vertical: Bool) -> NSScroller {
        NSScroller(frame: NSRect(x: 0, y: 0, width: vertical ? NSScroller.width : 100,
                                 height: vertical ? 100 : NSScroller.width))
    }

    private func adopt(_ scroller: NSScroller?) {
        if let scroller {
            scroller.target = self
            scroller.action = Selector("_scrollerAction:")
            scroller.isHidden = true
            addSubview(scroller)
        }
        tile()
    }

    // MARK: Amounts

    open var verticalLineScroll: CGFloat = 10
    open var horizontalLineScroll: CGFloat = 10
    /// How much of what showed still shows after a page.
    open var verticalPageScroll: CGFloat = 10
    open var horizontalPageScroll: CGFloat = 10
    open var lineScroll: CGFloat {
        get { verticalLineScroll }
        set {
            verticalLineScroll = newValue
            horizontalLineScroll = newValue
        }
    }
    open var pageScroll: CGFloat {
        get { verticalPageScroll }
        set {
            verticalPageScroll = newValue
            horizontalPageScroll = newValue
        }
    }

    // MARK: Layout

    private var tiling = false

    /// Inside the border. A scroll view too small for its border has nothing
    /// inside (an inset that large is CGRect.null, whose origin is infinite,
    /// and put the clip view there).
    private var inner: NSRect {
        guard borderType != .noBorder else { return bounds }
        let r = bounds.insetBy(dx: 1, dy: 1)
        return r.isNull ? NSRect(origin: NSPoint(x: bounds.midX, y: bounds.midY), size: .zero) : r
    }

    /// Which scrollers show. One takes room, which can be what makes the
    /// other needed.
    private func scrollersShown() -> (vertical: Bool, horizontal: Bool) {
        let canV = hasVerticalScroller && _vertical != nil, canH = hasHorizontalScroller && _horizontal != nil
        guard autohidesScrollers else { return (canV, canH) }
        var area = inner
        area.size.height = max(0, area.height - headerHeight - rulerHeight)
        let document = _clip.documentView?._naturalSize ?? .zero
        var v = false, h = false
        for _ in 0..<2 {
            v = canV && document.height > area.height - (h ? NSScroller.width : 0)
            h = canH && document.width > area.width - (v ? NSScroller.width : 0)
        }
        return (v, h)
    }

    /// Place the clip view and the scrollers.
    open func tile() {
        guard !tiling else { return }
        tiling = true
        defer { tiling = false }
        let area = inner, shown = scrollersShown(), w = NSScroller.width
        let header = headerHeight
        let ruler = rulerHeight
        let size = NSSize(width: max(0, area.width - (shown.vertical ? w : 0)),
                          height: max(0, area.height - header - ruler - (shown.horizontal ? w : 0)))
        placeHeader(in: area, height: header, clipWidth: size.width, besideScroller: shown.vertical)
        placeRuler(in: area, height: ruler, clipWidth: size.width)
        _clip.frame = NSRect(x: area.minX, y: area.minY + header + ruler, width: size.width, height: size.height)
        if let s = _vertical {
            s.isHidden = !shown.vertical
            // Over the window's grow box the scroller stops short, as a Jaguar one does (`texteditor`).
            let room = leavesRoomForGrowBox && shown.vertical && !shown.horizontal ? w : 0
            s.frame = NSRect(x: area.maxX - w, y: area.minY + header + ruler, width: w, height: max(0, size.height - room))
        }
        if let s = _horizontal {
            s.isHidden = !shown.horizontal
            s.frame = NSRect(x: area.minX, y: area.maxY - w, width: size.width, height: w)
        }
        reflect()
        needsDisplay = true
    }

    // MARK: The grow box's corner (PHASE5 T4)

    /// The scroll view is in the window's bottom right corner, under its grow box: its vertical
    /// scroller stops a scroller's width short and the corner is a white square with a grey edge
    /// above and to its left (`texteditor`). Not Cocoa's: there it is automatic. Here it is asked
    /// for, so the Finder's windows, checked against their references without it, stay as they are.
    @_spi(Otorongo) open var leavesRoomForGrowBox = false { didSet { if leavesRoomForGrowBox != oldValue { tile() } } }

    // MARK: The ruler (PHASE5 T4)

    /// Whether the scroll view has a horizontal ruler to show; `rulersVisible` shows it.
    open var hasHorizontalRuler = false { didSet { if hasHorizontalRuler != oldValue { tile() } } }
    open var rulersVisible = false { didSet { if rulersVisible != oldValue { tile() } } }
    private var _rulerView: NSRulerView?
    open var horizontalRulerView: NSRulerView? {
        get { _rulerView }
        set {
            if _rulerView !== newValue { _rulerView?.removeFromSuperview() }
            _rulerView = newValue
            newValue?.scrollView = self
            tile()
        }
    }
    open func toggleRuler(_ sender: Any?) { rulersVisible.toggle() }

    private var rulerHeight: CGFloat {
        hasHorizontalRuler && rulersVisible ? (_rulerView?.requiredThickness ?? 0) : 0
    }

    private func placeRuler(in area: NSRect, height: CGFloat, clipWidth: CGFloat) {
        guard let ruler = _rulerView else { return }
        if height > 0 {
            if ruler.superview !== self { addSubview(ruler) }
            ruler.isHidden = false
            // As wide as the scroll view: the band runs over the scroller too, as the reference's does.
            ruler.frame = NSRect(x: area.minX, y: area.minY + headerHeight, width: area.width, height: height)
        } else {
            ruler.isHidden = true
        }
    }

    // MARK: A table's header

    private var headerStrip: _NSTableHeaderStrip?
    private var corner: NSView?

    private var table: NSTableView? { _clip.documentView as? NSTableView }

    private var headerHeight: CGFloat { table?.headerView == nil ? 0 : NSTableHeaderView.height }

    /// The header above the clip view, and beside it the corner view over
    /// the vertical scroller; a table without one has its header go on there.
    private func placeHeader(in area: NSRect, height: CGFloat, clipWidth: CGFloat, besideScroller: Bool) {
        let header = height > 0 ? table?.headerView : nil
        if let header {
            let strip = headerStrip ?? _NSTableHeaderStrip(frame: .zero)
            if strip.superview !== self {
                headerStrip = strip
                addSubview(strip)
            }
            if header.superview !== strip { strip.subviews = [header] }
            let over = besideScroller && table?.cornerView == nil ? NSScroller.width : 0
            strip.frame = NSRect(x: area.minX, y: area.minY, width: clipWidth + over, height: height)
        } else {
            headerStrip?.subviews = []
            headerStrip?.removeFromSuperview()
            headerStrip = nil
        }
        let wanted = header != nil && besideScroller ? table?.cornerView : nil
        if corner !== wanted {
            if corner?.superview === self { corner?.removeFromSuperview() }
            corner = wanted
            if let wanted { addSubview(wanted) }
        }
        // The corner cell takes the frame's column too, so that its right edge is the cell's own (`tasks-1`, x518).
        wanted?.frame = NSRect(x: area.maxX - NSScroller.width, y: area.minY, width: bounds.maxX - (area.maxX - NSScroller.width), height: height)
    }

    /// The header as wide as the table, and moved sideways as it is.
    private func reflectHeader() {
        guard let strip = headerStrip, let table, let header = table.headerView else { return }
        header.frame = NSRect(x: 0, y: 0, width: max(table.frame.width, strip.frame.width), height: strip.frame.height)
        strip.setBoundsOrigin(NSPoint(x: _clip.bounds.minX, y: 0))
    }

    open override func setFrameSize(_ newSize: NSSize) {
        guard newSize != frame.size else { return }
        super.setFrameSize(newSize)
        tile()
    }

    open override func reflectScrolledClipView(_ clipView: NSClipView) {
        guard clipView === _clip, !tiling else { return }
        // A document that grew or shrank may bring a scroller or take one.
        let shown = scrollersShown()
        if shown.vertical != (_vertical.map { !$0.isHidden } ?? false)
            || shown.horizontal != (_horizontal.map { !$0.isHidden } ?? false) {
            tile()
        } else {
            reflect()
        }
    }

    private func reflect() {
        reflectHeader()
        let all = _clip.documentRect, shown = _clip.bounds
        func set(_ scroller: NSScroller?, _ length: CGFloat, _ whole: CGFloat, _ past: CGFloat, fromEnd: Bool) {
            guard let scroller else { return }
            guard whole > length, whole > 0 else {
                scroller.knobProportion = 1
                scroller.doubleValue = 0
                scroller.isEnabled = false
                return
            }
            scroller.isEnabled = true
            scroller.knobProportion = length / whole
            let f = Double(past / (whole - length))
            scroller.doubleValue = fromEnd ? 1 - f : f
        }
        // A vertical scroller's 0 is the top: the far end of a document
        // that isn't flipped.
        set(_vertical, shown.height, all.height, shown.minY - all.minY, fromEnd: !_clip.isFlipped)
        set(_horizontal, shown.width, all.width, shown.minX - all.minX, fromEnd: false)
    }

    // MARK: Scrolling

    /// Move by `right` and `down` as the person sees them.
    private func move(right: CGFloat, down: CGFloat) -> Bool {
        let o = _clip.bounds.origin
        return _clip._scroll(constrainedTo: NSPoint(x: o.x + right, y: o.y + (_clip.isFlipped ? down : -down)))
    }

    @IBAction func _scrollerAction(_ sender: Any?) {
        guard let scroller = sender as? NSScroller else { return }
        let vertical = scroller === _vertical
        let line = vertical ? verticalLineScroll : horizontalLineScroll
        let length = vertical ? _clip.bounds.height : _clip.bounds.width
        let page = max(line, length - (vertical ? verticalPageScroll : horizontalPageScroll))
        let by: CGFloat
        switch scroller.hitPart {
        case .decrementLine: by = -line
        case .incrementLine: by = line
        case .decrementPage: by = -page
        case .incrementPage: by = page
        default:
            // The knob: go where it is.
            let all = _clip.documentRect, shown = _clip.bounds
            var o = shown.origin
            if vertical {
                let f = CGFloat(_clip.isFlipped ? scroller.doubleValue : 1 - scroller.doubleValue)
                o.y = all.minY + f * (all.height - shown.height)
            } else {
                o.x = all.minX + CGFloat(scroller.doubleValue) * (all.width - shown.width)
            }
            _ = _clip._scroll(constrainedTo: o)
            return
        }
        _ = vertical ? move(right: 0, down: by) : move(right: by, down: 0)
    }

    /// The wheel's turn scrolls by its deltas; what can't move here goes on
    /// up, to a scroll view around this one.
    open override func scrollWheel(with event: NSEvent) {
        // A positive delta moves the content down or right: the view goes
        // up or left.
        if !move(right: -event.scrollingDeltaX, down: -event.scrollingDeltaY) { super.scrollWheel(with: event) }
    }

    // MARK: Drawing

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        if let v = _vertical, let h = _horizontal, !v.isHidden, !h.isHidden {
            c.setFillColor(NSColor.white.cgColor)
            c.fill(NSRect(x: v.frame.minX, y: h.frame.minY, width: v.frame.width, height: h.frame.height))
        }
        if leavesRoomForGrowBox, let v = _vertical, !v.isHidden {
            let corner = NSRect(x: v.frame.minX, y: v.frame.maxY, width: v.frame.width, height: NSScroller.width)
            c.setFillColor(NSColor.white.cgColor)
            c.fill(corner)
            c.setFillColor(CGColor(gray: 0xd9 / 255.0, alpha: 1))
            c.fill(CGRect(x: corner.minX, y: corner.minY, width: corner.width, height: 1))
            c.fill(CGRect(x: corner.minX, y: corner.minY, width: 1, height: corner.height))
        }
        switch borderType {
        case .noBorder:
            break
        case .lineBorder:
            c.setStrokeColor(NSColor.black.cgColor)
            c.setLineWidth(1)
            c.stroke(bounds.insetBy(dx: 0.5, dy: 0.5))
        default:
            // A list with a header has no line of its own above it: the header's
            // top edge is the frame's (`tasks-1`). The frame is drawn one row
            // higher, the row clipped away.
            var r = bounds
            if headerHeight > 0 {
                c.saveGState()
                c.clip(to: bounds)
                r = NSRect(x: bounds.minX, y: bounds.minY - 1, width: bounds.width, height: bounds.height + 1)
            }
            drawPart("listview.frame", in: r, flipped: true, context: c)
            if headerHeight > 0 {
                c.restoreGState()
            }
        }
    }
}
