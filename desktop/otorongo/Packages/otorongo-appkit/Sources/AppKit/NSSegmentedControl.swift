// SPDX-License-Identifier: BSD-2-Clause
//
// NSSegmentedControl (PHASE4 S5.6), from Apple's public documentation,
// drawn as Jaguar's Finder drew its view switch (`segmented.*`, measured on
// filemanager-2): segments with a point's divider between them.
//
// Not here: menus on segments, tool tips, styles, keyboard use and the
// momentary accelerator's force (it tracks as momentary). An index outside
// the segments is ignored (Apple's raises). A momentary one sends its action
// at the press, with `selectedSegment` the one pressed, and again at the
// release, with -1 (Apple's page for `momentary`). A continuous momentary one
// also sends at repeating intervals while the pointer is held on the pressed
// segment (the same page), between those two. Not here: the accelerator's
// force and its pressure-scaled interval (it repeats at the plain pace).
// The pages give no delay or interval, and none for the select modes, which
// don't repeat here (the repeating is only described for momentary ones).
//
// **Unverified:** the width a segment takes of itself (its label's or
// picture's, and 12), how a pressed segment looks (as a chosen one), and a
// disabled one (its content faded).

@_spi(Otorongo) internal import Appearance

#if OTO_OBJC
@objc(NSSegmentedControl) @objcMembers
#endif
@Responder
@MainActor
open class NSSegmentedControl: NSControl {
    private struct Segment {
        var label = ""
        var image: NSImage?
        /// 0 is the content's.
        var width: CGFloat = 0
        var isEnabled = true
        var isSelected = false
        var tag = 0
    }

    private var segments: [Segment] = []
    /// The most recently chosen, or -1.
    private var latest = -1
    /// The segment under a press, while the pointer is on it.
    private var pressed: Int? { didSet { if pressed != oldValue { needsDisplay = true } } }
    private var tracking: Int?
    private var repeating: Timer?
    /// **Unverified:** Apple's pages give no pace; these are the scroller's.
    var _repeatDelay: TimeInterval = 0.3
    var _repeatInterval: TimeInterval = 0.05

    private static let height: CGFloat = 23
    private static let padding: CGFloat = 12
    private static let labelSize: CGFloat = 11

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
    }

    public convenience init(labels: [String], trackingMode: NSSegmentedControl.SwitchTracking,
                            target: Any?, action: Selector?) {
        self.init(frame: .zero)
        segments = labels.map { Segment(label: $0) }
        finish(trackingMode, target, action)
    }

    public convenience init(images: [NSImage], trackingMode: NSSegmentedControl.SwitchTracking,
                            target: Any?, action: Selector?) {
        self.init(frame: .zero)
        segments = images.map { Segment(image: $0) }
        finish(trackingMode, target, action)
    }

    private func finish(_ mode: SwitchTracking, _ target: Any?, _ action: Selector?) {
        trackingMode = mode
        self.target = target as AnyObject?
        self.action = action
        sizeToFit()
    }

    open var segmentCount: Int {
        get { segments.count }
        set {
            let count = max(0, newValue)
            if count < segments.count { segments.removeLast(segments.count - count) }
            while segments.count < count { segments.append(Segment()) }
            if latest >= count { latest = segments.lastIndex(where: \.isSelected) ?? -1 }
            needsDisplay = true
        }
    }

    open var trackingMode: SwitchTracking = .selectOne {
        didSet {
            guard trackingMode != oldValue else { return }
            if isMomentary {
                for i in segments.indices { segments[i].isSelected = false }
                latest = -1
            } else if trackingMode == .selectOne {
                for i in segments.indices where i != latest { segments[i].isSelected = false }
            }
            needsDisplay = true
        }
    }

    private var isMomentary: Bool { trackingMode == .momentary || trackingMode == .momentaryAccelerator }

    private func change(_ segment: Int, _ body: (inout Segment) -> Void) {
        guard segments.indices.contains(segment) else { return }
        body(&segments[segment])
        needsDisplay = true
    }

    private func read<T>(_ segment: Int, _ otherwise: T, _ body: (Segment) -> T) -> T {
        segments.indices.contains(segment) ? body(segments[segment]) : otherwise
    }

    open func setLabel(_ label: String, forSegment segment: Int) { change(segment) { $0.label = label } }
    open func label(forSegment segment: Int) -> String? { read(segment, nil) { $0.label } }
    open func setImage(_ image: NSImage?, forSegment segment: Int) { change(segment) { $0.image = image } }
    open func image(forSegment segment: Int) -> NSImage? { read(segment, nil) { $0.image } }
    open func setWidth(_ width: CGFloat, forSegment segment: Int) {
        change(segment) { $0.width = width.isFinite ? max(0, width) : 0 }
    }
    open func width(forSegment segment: Int) -> CGFloat { read(segment, 0) { $0.width } }
    open func setEnabled(_ enabled: Bool, forSegment segment: Int) { change(segment) { $0.isEnabled = enabled } }
    open func isEnabled(forSegment segment: Int) -> Bool { read(segment, false) { $0.isEnabled } }
    open func setTag(_ tag: Int, forSegment segment: Int) { change(segment) { $0.tag = tag } }
    open func tag(forSegment segment: Int) -> Int { read(segment, 0) { $0.tag } }
    open func isSelected(forSegment segment: Int) -> Bool { read(segment, false) { $0.isSelected } }

    open func setSelected(_ selected: Bool, forSegment segment: Int) {
        guard !isMomentary, segments.indices.contains(segment) else { return }
        if selected, trackingMode == .selectOne {
            for i in segments.indices { segments[i].isSelected = false }
        }
        segments[segment].isSelected = selected
        if selected {
            latest = segment
        } else if latest == segment {
            latest = segments.lastIndex(where: \.isSelected) ?? -1
        }
        needsDisplay = true
    }

    open var selectedSegment: Int {
        get { latest }
        set {
            if newValue == -1 {
                for i in segments.indices { segments[i].isSelected = false }
                latest = -1
                needsDisplay = true
            } else if isMomentary {
                return
            } else {
                setSelected(true, forSegment: newValue)
            }
        }
    }

    @discardableResult
    open func selectSegment(withTag tag: Int) -> Bool {
        guard !isMomentary, let i = segments.firstIndex(where: { $0.tag == tag }) else { return false }
        setSelected(true, forSegment: i)
        return true
    }

    // MARK: Layout

    private func drawnWidth(_ segment: Segment) -> CGFloat {
        if segment.width > 0 { return segment.width }
        var content = segment.image?.size.width ?? 0
        if !segment.label.isEmpty {
            content = max(content, TextLine(segment.label, font: .systemFont(ofSize: Self.labelSize)).width)
        }
        return content.rounded(.up) + Self.padding
    }

    /// Where each segment is, across.
    private var spans: [(x: CGFloat, width: CGFloat)] {
        var x: CGFloat = 0
        return segments.map {
            let span = (x, drawnWidth($0))
            x += span.1 + 1
            return span
        }
    }

    private var naturalWidth: CGFloat { spans.last.map { $0.x + $0.width } ?? 0 }

    open override func sizeToFit() { setFrameSize(NSSize(width: naturalWidth, height: Self.height)) }

    /// The segment at `point`, or nil.
    func _segment(at point: NSPoint) -> Int? {
        guard point.y >= 0, point.y < bounds.height else { return nil }
        return spans.firstIndex { point.x >= $0.x && point.x < $0.x + $0.width }
    }

    // MARK: Drawing

    open override func draw(_ dirtyRect: NSRect) {
        guard !segments.isEmpty, let c = NSGraphicsContext.current?.cgContext else { return }
        let area = NSRect(x: 0, y: ((bounds.height - Self.height) / 2).rounded(.down),
                          width: naturalWidth, height: Self.height)
        drawPart("segmented.frame", in: area, flipped: true, context: c)
        let spans = spans
        for (i, span) in spans.enumerated() {
            let chosen = segments[i].isSelected || pressed == i
            let parameters = ["x": Double(span.x), "w": Double(span.width),
                              "first": i == 0 ? 1.0 : 0, "last": i == segments.count - 1 ? 1.0 : 0]
            drawPart("segmented.segment", state: PartState(chosen ? .selected : [], parameters: parameters),
                     in: area, flipped: true, context: c)
            if i > 0 {
                drawPart("segmented.divider", state: PartState(parameters: ["x": Double(span.x - 1)]),
                         in: area, flipped: true, context: c)
            }
            drawContent(segments[i], in: NSRect(x: span.x, y: area.minY, width: span.width, height: 21), c)
        }
    }

    private func drawContent(_ segment: Segment, in r: NSRect, _ c: CGContext) {
        let fade: CGFloat = isEnabled && segment.isEnabled ? 1 : 0.5
        if let image = segment.image {
            let size = image.size
            image._draw(upright: NSRect(x: (r.midX - size.width / 2).rounded(),
                                        y: (r.midY - size.height / 2).rounded(),
                                        width: size.width, height: size.height),
                        flipped: true, fraction: fade)
        } else if !segment.label.isEmpty {
            let line = TextLine(segment.label, font: .systemFont(ofSize: Self.labelSize))
            line.draw(at: CGPoint(x: (r.midX - line.width / 2).rounded(), y: r.midY + 4), flipped: true,
                      color: CGColor(gray: 0, alpha: fade), in: c)
        }
    }

    // MARK: Mouse

    private func usable(at event: NSEvent) -> Int? {
        _segment(at: convert(event.locationInWindow, from: nil)).flatMap { segments[$0].isEnabled ? $0 : nil }
    }

    open override func mouseDown(with event: NSEvent) {
        tracking = nil
        guard isEnabled, let i = usable(at: event) else { return }
        tracking = i
        pressed = i
        // A momentary segment sends at the press too, naming itself.
        if isMomentary {
            latest = i
            sendAction(action, to: target)
            // The action may have run a modal loop, which the release ended.
            if isContinuous, tracking != nil { startRepeating() }
        }
    }

    private func startRepeating() {
        stopRepeating()
        // `Timer(fire:interval:repeats:)`: on these toolchains the shorter
        // spelling fires at once.
        let timer = Timer(fire: Date(timeIntervalSinceNow: _repeatDelay), interval: _repeatInterval,
                          repeats: true) { [weak self] t in
            // Whatever it served has gone: so does it.
            guard let self else { return t.invalidate() }
            MainActor.assumeIsolated { self._repeat() }
        }
        RunLoop.current.add(timer, forMode: .common)
        repeating = timer
    }

    private func stopRepeating() {
        repeating?.invalidate()
        repeating = nil
    }

    /// Whether a held segment is repeating (for tests).
    var _isRepeating: Bool { repeating != nil }
    var _repeatTimer: Timer? { repeating }

    /// One repeat of a held momentary segment: it sends while the pointer is
    /// on it, and a control that left its window, was hidden or disabled, or
    /// lost the pointer to a modal loop stops.
    func _repeat() {
        guard tracking != nil, let window, window.isVisible, isEnabled, !isHiddenOrHasHiddenAncestor,
              NSApplication.shared.modalWindow.map({ $0 === window }) ?? true else { return stopRepeating() }
        if pressed != nil { sendAction(action, to: target) }
    }

    open override func mouseDragged(with event: NSEvent) {
        guard let tracking else { return }
        pressed = usable(at: event) == tracking ? tracking : nil
    }

    open override func mouseUp(with event: NSEvent) {
        guard let i = tracking else { return }
        tracking = nil
        pressed = nil
        stopRepeating()
        if isMomentary {
            // The final action, with none selected, wherever the pointer
            // let go: the press sent one that has to be ended. (Unverified:
            // what Apple's sends when the pointer left the segment first.)
            latest = -1
            sendAction(action, to: target)
            return
        }
        guard isEnabled, segments.indices.contains(i), usable(at: event) == i else { return }
        switch trackingMode {
        case .selectOne: setSelected(true, forSegment: i)
        case .selectAny: setSelected(!segments[i].isSelected, forSegment: i)
        default: break
        }
        sendAction(action, to: target)
    }

    /// The most recently chosen segment, as `selectedSegment` says it.
    open var indexOfSelectedItem: Int { latest }
}
