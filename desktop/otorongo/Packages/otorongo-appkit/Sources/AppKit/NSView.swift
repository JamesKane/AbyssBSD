// SPDX-License-Identifier: BSD-2-Clause
//
// NSView (PHASE3 P3.4): frame and bounds, the view tree, hit-testing,
// drawing with a CGContext per window, dirty marking, springs-and-struts
// autoresizing and the key-view loop. Views are not layers: the window draws
// its tree once per frame (FRAMEWORKS §2.7).
//
// **What a view is asked to draw** is the part of it that shows: its
// `dirtyRect` is what its ancestors leave visible, and a view nothing shows
// of is not drawn. The window still draws every visible view each frame (no
// backing store is kept), so an invalid rectangle schedules a frame but
// doesn't narrow it.
//
// A view's bounds has its frame's size here; a bounds origin may move (it
// scrolls the view's contents), bounds scaling and rotation are not
// supported yet.

#if OTO_OBJC
@objc(NSView) @objcMembers
#endif
@Responder
@MainActor
open class NSView: NSResponder, NSUserInterfaceItemIdentification, NSDraggingDestination {
    private var _frame: NSRect
    private var _bounds: NSRect
    public private(set) weak var superview: NSView?

    /// The view's rectangle in its superview's coordinates.
    open var frame: NSRect {
        get { _frame }
        set { setFrameSize(newValue.size); setFrameOrigin(newValue.origin) }
    }

    /// The view's own coordinate system: its frame's size, at an origin
    /// that may move.
    open var bounds: NSRect {
        get { _bounds }
        set { setFrameSize(newValue.size); setBoundsOrigin(newValue.origin) }
    }
    /// The views in this one, back to front. Setting it removes the views
    /// left out with `removeFromSuperview()`, adds the new ones with
    /// `addSubview(_:)`, and reorders the rest without taking them out. A view
    /// listed twice counts where it is listed first.
    open var subviews: [NSView] {
        get { _subviews }
        set {
            var listed: Set<ObjectIdentifier> = []
            let wanted = newValue.filter { listed.insert(ObjectIdentifier($0)).inserted }
            for v in _subviews where !listed.contains(ObjectIdentifier(v)) { v.removeFromSuperview() }
            for v in wanted where v.superview !== self { addSubview(v) }
            // Only what is in the view now: an override may have declined a
            // view, or added or kept one of its own, which goes in front.
            let ordered = wanted.filter { $0.superview === self }
            let placed = Set(ordered.map(ObjectIdentifier.init))
            _subviews = ordered + _subviews.filter { !placed.contains(ObjectIdentifier($0)) }
            needsDisplay = true
        }
    }
    private var _subviews: [NSView] = []
    public internal(set) weak var window: NSWindow?

    open var isFlipped: Bool { false }
    open var isHidden = false { didSet { if isHidden != oldValue { superview?.needsDisplay = true } } }
    open var tag: Int { -1 }
    /// A name for the view, by which a table's `makeView` knows it again.
    open var identifier: NSUserInterfaceItemIdentifier?
    open var autoresizingMask: AutoresizingMask = []
    open var autoresizesSubviews = true
    /// The view Tab moves to from this one (set by the app, or by
    /// `NSWindow.recalculateKeyViewLoop()`).
    open weak var nextKeyView: NSView? {
        didSet { nextKeyView?.previousKeyViewStorage = self }
    }
    private weak var previousKeyViewStorage: NSView?
    open var previousKeyView: NSView? { previousKeyViewStorage }

    public init(frame frameRect: NSRect) {
        _frame = frameRect
        _bounds = NSRect(origin: .zero, size: frameRect.size)
        super.init()
    }

    public convenience override init() { self.init(frame: .zero) }

    // MARK: Geometry

    open func setFrameOrigin(_ newOrigin: NSPoint) {
        guard newOrigin != frame.origin else { return }
        superview?.needsDisplay = true
        _frame.origin = newOrigin
        superview?.needsDisplay = true
        superview?._subviewFrameChanged(self)
    }

    open func setFrameSize(_ newSize: NSSize) {
        guard newSize != frame.size else { return }
        let old = frame.size
        _frame.size = newSize
        _bounds.size = newSize
        if autoresizesSubviews { resizeSubviews(withOldSize: old) }
        needsDisplay = true
        superview?.needsDisplay = true
        superview?._subviewFrameChanged(self)
    }

    /// What a scroll view needs scrollers for: the frame, unless a view
    /// (a table) fills out its frame to the clip view's size.
    var _naturalSize: NSSize { frame.size }
    /// For a clip view's document: the clip view changed size, or what
    /// shows of the document moved.
    func _enclosingClipResized() {}
    func _visibleAreaChanged() {}

    /// A subview moved or changed size (a clip view minds its document's).
    func _subviewFrameChanged(_ view: NSView) {}

    /// Move the bounds' origin, which scrolls what the view draws.
    open func setBoundsOrigin(_ newOrigin: NSPoint) {
        guard newOrigin != _bounds.origin else { return }
        _bounds.origin = newOrigin
        needsDisplay = true
        if postsBoundsChangedNotifications {
            NotificationCenter.default.post(name: Self.boundsDidChangeNotification, object: self)
        }
    }

    public static let boundsDidChangeNotification = Notification.Name("NSViewBoundsDidChangeNotification")
    open var postsBoundsChangedNotifications = true

    // MARK: Clipping and scrolling

    /// Whether the view and its subviews draw only inside its bounds. True
    /// here, as it was until macOS 14, which made it false by default.
    open var clipsToBounds = true { didSet { if clipsToBounds != oldValue { needsDisplay = true } } }

    /// The part of the view that its ancestors don't clip away, in its own
    /// coordinates; empty when it is hidden. What lies over it is not
    /// counted.
    open var visibleRect: NSRect {
        guard !isHiddenOrHasHiddenAncestor else { return .zero }
        var r = bounds
        var ancestor = superview
        while let a = ancestor {
            if a.clipsToBounds { r = r.intersection(convert(a.bounds, from: a)) }
            if r.isEmpty { return .zero }
            ancestor = a.superview
        }
        return r
    }

    /// The nearest clip view this view is inside.
    var _enclosingClipView: NSClipView? {
        var v = superview
        while let cur = v {
            if let clip = cur as? NSClipView { return clip }
            v = cur.superview
        }
        return nil
    }

    open var enclosingScrollView: NSScrollView? {
        var v = superview
        while let cur = v {
            if let scroll = cur as? NSScrollView { return scroll }
            v = cur.superview
        }
        return nil
    }

    /// Scroll the enclosing clip view so `point` (this view's coordinates)
    /// is at its bounds' origin, as far as the document allows.
    open func scroll(_ point: NSPoint) {
        guard let clip = _enclosingClipView else { return }
        _ = clip._scroll(constrainedTo: convert(point, to: clip))
    }

    /// Scroll as little as shows `rect` (this view's coordinates); the
    /// start of one too big to show whole. False when nothing moved.
    @discardableResult
    open func scrollToVisible(_ rect: NSRect) -> Bool {
        guard let clip = _enclosingClipView else { return false }
        let r = convert(rect, to: clip), shown = clip.bounds
        func axis(_ origin: CGFloat, _ length: CGFloat, _ low: CGFloat, _ high: CGFloat) -> CGFloat {
            if low < origin { return high - low > length ? low : max(low, high - length) }
            if high > origin + length { return min(low, high - length) }
            return origin
        }
        return clip._scroll(constrainedTo: NSPoint(x: axis(shown.minX, shown.width, r.minX, r.maxX),
                                                   y: axis(shown.minY, shown.height, r.minY, r.maxY)))
    }

    /// For a drag past the edge of the enclosing clip view: scroll by how
    /// far the pointer is outside it. False when it isn't, or nothing moved.
    /// A view passes it up; the clip view does it.
    @discardableResult
    open func autoscroll(with event: NSEvent) -> Bool {
        superview?.autoscroll(with: event) ?? false
    }

    /// A document view's say in where scrolling comes to rest: the clip view
    /// asks with the rectangle about to show (this view's coordinates), when
    /// the person or `autoscroll(with:)` scrolls, not for `scroll(to:)`.
    open func adjustScroll(_ newVisible: NSRect) -> NSRect { newVisible }

    /// A clip view inside this view scrolled, or its document changed
    /// size.
    open func reflectScrolledClipView(_ clipView: NSClipView) {}

    // MARK: The view tree

    open func addSubview(_ view: NSView) {
        view.removeFromSuperview()
        _subviews.append(view)
        view.superview = self
        view.nextResponder = self
        view._setWindow(window)
        needsDisplay = true
    }

    /// The view joined a window's tree, or left it (`window` is nil).
    open func viewDidMoveToWindow() {}

    open func removeFromSuperview() {
        guard let s = superview else { return }
        if let w = window, let fr = w.firstResponder as? NSView, fr === self || fr.isDescendant(of: self) {
            _ = w.makeFirstResponder(w)
        }
        s._subviews.removeAll { $0 === self }
        superview = nil
        nextResponder = nil
        _setWindow(nil)
        s.needsDisplay = true
    }

    func _setWindow(_ w: NSWindow?) {
        let changed = window !== w
        window = w
        for v in subviews { v._setWindow(w) }
        if changed { viewDidMoveToWindow() }
    }

    open func isDescendant(of view: NSView) -> Bool {
        var v: NSView? = self
        while let cur = v { if cur === view { return true }; v = cur.superview }
        return false
    }

    open func viewWithTag(_ tag: Int) -> NSView? {
        if self.tag == tag { return self }
        for v in subviews { if let f = v.viewWithTag(tag) { return f } }
        return nil
    }

    // MARK: Coordinates

    /// The transform from this view's coordinates to its superview's (or to
    /// the window's base coordinates, for a view without a superview). The
    /// frame is in the superview's system, flipped or not; the bounds in
    /// this view's.
    func toSuperview() -> CGAffineTransform {
        let superFlipped = superview?.isFlipped ?? false
        let off0 = isFlipped ? bounds.maxY : -bounds.minY
        let c = superFlipped ? frame.maxY - off0 : frame.minY + off0
        let d: CGFloat = (isFlipped ? -1 : 1) * (superFlipped ? -1 : 1)
        return CGAffineTransform(a: 1, b: 0, c: 0, d: d, tx: frame.minX - bounds.minX, ty: c)
    }

    /// From this view's coordinates to the window's base coordinates.
    func toWindow() -> CGAffineTransform {
        var t = CGAffineTransform.identity
        var v: NSView? = self
        while let cur = v { t = t.concatenating(cur.toSuperview()); v = cur.superview }
        return t
    }

    /// Convert `point` from `view`'s coordinates (nil: the window's base
    /// coordinates) to this view's.
    open func convert(_ point: NSPoint, from view: NSView?) -> NSPoint {
        let inWindow = view.map { point.applying($0.toWindow()) } ?? point
        return inWindow.applying(toWindow().inverted())
    }

    /// Convert `point` from this view's coordinates to `view`'s (nil: the
    /// window's base coordinates).
    open func convert(_ point: NSPoint, to view: NSView?) -> NSPoint {
        let inWindow = point.applying(toWindow())
        return view.map { inWindow.applying($0.toWindow().inverted()) } ?? inWindow
    }

    open func convert(_ rect: NSRect, from view: NSView?) -> NSRect {
        let a = convert(rect.origin, from: view), b = convert(NSPoint(x: rect.maxX, y: rect.maxY), from: view)
        return NSRect(x: min(a.x, b.x), y: min(a.y, b.y), width: abs(b.x - a.x), height: abs(b.y - a.y))
    }

    open func convert(_ rect: NSRect, to view: NSView?) -> NSRect {
        let a = convert(rect.origin, to: view), b = convert(NSPoint(x: rect.maxX, y: rect.maxY), to: view)
        return NSRect(x: min(a.x, b.x), y: min(a.y, b.y), width: abs(b.x - a.x), height: abs(b.y - a.y))
    }

    /// Whether `point` (this view's coordinates) is in `rect`, counting the
    /// edge Cocoa counts (the top edge in a flipped view, the bottom one
    /// otherwise).
    open func isMousePoint(_ point: NSPoint, in rect: NSRect) -> Bool {
        guard point.x >= rect.minX, point.x < rect.maxX else { return false }
        return isFlipped ? (point.y >= rect.minY && point.y < rect.maxY) : (point.y > rect.minY && point.y <= rect.maxY)
    }

    /// The deepest visible view under `point`, given in the superview's
    /// coordinates (the window's, for a content view).
    open func hitTest(_ point: NSPoint) -> NSView? {
        guard !isHidden else { return nil }
        let local = point.applying(toSuperview().inverted())
        guard isMousePoint(local, in: bounds) else { return nil }
        for v in subviews.reversed() {
            if let hit = v.hitTest(local) { return hit }
        }
        return self
    }

    // MARK: Dragging destination

    /// What it takes a drop of. A view that registers answers as
    /// `NSDraggingDestination` says, by overriding these.
    public private(set) var registeredDraggedTypes: [NSPasteboard.PasteboardType] = []

    open func registerForDraggedTypes(_ newTypes: [NSPasteboard.PasteboardType]) {
        for type in newTypes where !registeredDraggedTypes.contains(type) { registeredDraggedTypes.append(type) }
    }

    open func unregisterDraggedTypes() { registeredDraggedTypes = [] }

    open func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation { [] }
    open func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
        (sender as? _Drag)?.enteredOperation ?? []
    }
    open func draggingExited(_ sender: (any NSDraggingInfo)?) {}
    open func prepareForDragOperation(_ sender: any NSDraggingInfo) -> Bool { true }
    open func performDragOperation(_ sender: any NSDraggingInfo) -> Bool { false }
    open func concludeDragOperation(_ sender: (any NSDraggingInfo)?) {}
    open func draggingEnded(_ sender: any NSDraggingInfo) {}
    open func wantsPeriodicDraggingUpdates() -> Bool { true }
    open func updateDraggingItemsForDrag(_ sender: (any NSDraggingInfo)?) {}

    // MARK: Dragging source

    /// Begin dragging `items`, from the press or drag `event`. The view
    /// hears no more of that press.
    @discardableResult
    open func beginDraggingSession(with items: [NSDraggingItem], event: NSEvent,
                                   source: any NSDraggingSource) -> NSDraggingSession {
        _beginDraggingSession(with: items, event: event, source: source, keepingPasteboard: false)
    }

    /// As above; with `keepingPasteboard` the drag pasteboard already holds
    /// what is dragged.
    func _beginDraggingSession(with items: [NSDraggingItem], event: NSEvent, source: any NSDraggingSource,
                               keepingPasteboard: Bool) -> NSDraggingSession {
        let base = event.locationInWindow, origin = window?.frame.origin ?? .zero
        window?._dragBegan()
        return _Drag.begin(items: items, source: source,
                           at: NSPoint(x: origin.x + base.x, y: origin.y + base.y), from: window,
                           keepingPasteboard: keepingPasteboard)
    }

    /// Whether a click that activates the window also reaches this view.
    open func acceptsFirstMouse(for event: NSEvent?) -> Bool { false }

    // MARK: Drawing

    /// Draw the view's contents; `dirtyRect` is the part being drawn, in
    /// its own coordinates.
    open func draw(_ dirtyRect: NSRect) {}

    /// The part of the view not yet drawn since it was marked.
    private var _invalid: NSRect?
    /// What `draw(_:)` was given, while it runs.
    private var _drawing: NSRect?

    /// Whether the view must be redrawn. Setting it schedules the window's
    /// next frame.
    open var needsDisplay: Bool {
        get { _invalid != nil }
        set {
            _invalid = newValue ? bounds : nil
            if newValue { window?._scheduleDisplay() }
        }
    }

    /// Mark part of the view (its coordinates) as needing to be redrawn.
    open func setNeedsDisplay(_ invalidRect: NSRect) {
        let r = invalidRect.intersection(bounds)
        guard !r.isEmpty else { return }
        _invalid = _invalid.map { $0.union(r) } ?? r
        window?._scheduleDisplay()
    }

    /// The invalid rectangle (empty when none): for tests.
    var _invalidRect: NSRect { _invalid ?? .zero }

    /// Whether any of `rect` is being drawn: for `draw(_:)` to skip what
    /// would be clipped away.
    open func needsToDraw(_ rect: NSRect) -> Bool {
        rect.intersects(_drawing ?? visibleRect)
    }

    /// Draw now, with the rest of the window.
    open func display() { window?.display() }

    /// Draw now if anything in the window was marked.
    open func displayIfNeeded() { window?.displayIfNeeded() }

    /// Draw this view and its subviews into `context`, whose CTM maps the
    /// superview's coordinates. `area` is what of the superview shows, in
    /// its coordinates (nil: all of it).
    func _draw(in context: CGContext, showing area: NSRect? = nil) {
        guard !isHidden else { return }
        let transform = toSuperview()
        var shown = bounds
        if let area {
            let mine = area.applying(transform.inverted())
            shown = clipsToBounds ? bounds.intersection(mine) : mine
        }
        // Nothing of it shows, and it keeps its subviews inside itself.
        if shown.isEmpty, clipsToBounds {
            _invalid = nil
            return
        }
        context.saveGState()
        context.concatenate(transform)
        if clipsToBounds { context.clip(to: bounds) }
        let previous = NSGraphicsContext.current
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: isFlipped)
        // Cleared first: a view that marks itself while drawing is drawn
        // again.
        _invalid = nil
        _drawing = shown
        draw(shown)
        _drawing = nil
        for v in subviews { v._draw(in: context, showing: shown) }
        // The keyboard focus halo lies outside its control, so the
        // superview draws it, over the subviews: Appearance's `focusring`,
        // 3 px beyond the control on every side (tasks-1, keyboard-1).
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: isFlipped)
        for case let v as NSControl in subviews where v._drawsFocusRing && !v.isHidden && v.window?.isKeyWindow == true {
            drawPart("focusring", in: v.frame.insetBy(dx: -3, dy: -3), flipped: isFlipped, context: context)
        }
        NSGraphicsContext.current = previous
        context.restoreGState()
    }

    // MARK: Autoresizing (springs and struts)

    open func resizeSubviews(withOldSize oldSize: NSSize) {
        for v in subviews { v.resize(withOldSuperviewSize: oldSize) }
    }

    /// Move and size this view for its superview's change from `oldSize`,
    /// by its autoresizing mask: the change is shared among the flexible
    /// parts of each axis (left margin, width, right margin) in proportion
    /// to their sizes, or equally when they are all zero.
    open func resize(withOldSuperviewSize oldSize: NSSize) {
        guard let s = superview, !autoresizingMask.isEmpty else { return }
        let m = autoresizingMask
        func share(_ delta: CGFloat, _ parts: [(Bool, CGFloat)]) -> [CGFloat] {
            let flexible = parts.filter { $0.0 }
            guard !flexible.isEmpty else { return parts.map { _ in 0 } }
            let total = flexible.reduce(0) { $0 + $1.1 }
            return parts.map { flex, size in
                guard flex else { return 0 }
                return total > 0 ? delta * size / total : delta / CGFloat(flexible.count)
            }
        }
        let new = s.bounds.size
        var f = frame
        let dx = share(new.width - oldSize.width, [(m.contains(.minXMargin), f.minX), (m.contains(.width), f.width),
                                                  (m.contains(.maxXMargin), oldSize.width - f.maxX)])
        f.origin.x += dx[0]; f.size.width += dx[1]
        // The margins are in the superview's coordinates: the min-y margin
        // is the one at the smaller y, the top one in a flipped superview.
        let dy = share(new.height - oldSize.height, [(m.contains(.minYMargin), f.minY), (m.contains(.height), f.height),
                                                    (m.contains(.maxYMargin), oldSize.height - f.maxY)])
        f.origin.y += dy[0]; f.size.height += dy[1]
        frame = f
    }

    // MARK: Key views

    /// Whether Tab may land here.
    open var canBecomeKeyView: Bool {    // 10.3
        acceptsFirstResponder && !isHiddenOrHasHiddenAncestor && window != nil
    }

    open var isHiddenOrHasHiddenAncestor: Bool {   // 10.3
        var v: NSView? = self
        while let cur = v { if cur.isHidden { return true }; v = cur.superview }
        return false
    }

    /// The next view after this one in the loop that can take focus.
    open var nextValidKeyView: NSView? {
        var v = nextKeyView
        var seen: [ObjectIdentifier] = []
        while let cur = v, !seen.contains(ObjectIdentifier(cur)) {
            if cur.canBecomeKeyView { return cur }
            seen.append(ObjectIdentifier(cur))
            v = cur.nextKeyView
        }
        return nil
    }

    open var previousValidKeyView: NSView? {
        var v = previousKeyView
        var seen: [ObjectIdentifier] = []
        while let cur = v, !seen.contains(ObjectIdentifier(cur)) {
            if cur.canBecomeKeyView { return cur }
            seen.append(ObjectIdentifier(cur))
            v = cur.previousKeyView
        }
        return nil
    }

    /// Key equivalents: ask each subview.
    open override func performKeyEquivalent(with event: NSEvent) -> Bool {
        for v in subviews where !v.isHidden {
            if v.performKeyEquivalent(with: event) { return true }
        }
        return false
    }
}
