// SPDX-License-Identifier: BSD-2-Clause
//
// NSBox (PHASE3 P3.5). A separator box draws Appearance's `rule.separator`
// (horizontal) or `rule.separator.vertical`, verified in Phase 1
// (appearance-1, display-1, keyboard-1). A titled primary box draws the
// `groupbox` part, which no gallery reference shows (unverified; Jaguar's
// panes use separators). The box's content view sits inside its border.

@_spi(Otorongo) internal import Appearance

extension NSBox {
    public typealias BoxType = NSBoxType
    public typealias TitlePosition = NSTitlePosition
}

#if OTO_OBJC
@objc(NSBox) @objcMembers
#endif
@Responder
@MainActor
open class NSBox: NSView {
    open var boxType: BoxType = .primary { didSet { relayout(); needsDisplay = true } }
    open var titlePosition: TitlePosition = .atTop { didSet { relayout(); needsDisplay = true } }
    open var title = "Title" { didSet { needsDisplay = true } }
    open var titleFont = NSFont.systemFont(ofSize: NSFont.smallSystemFontSize)
    open var borderType: NSBorderType = .grooveBorder { didSet { needsDisplay = true } }
    /// Space between the border and the content view.
    open var contentViewMargins = NSSize(width: 5, height: 5) { didSet { relayout() } }

    private var _contentView: NSView?

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        let v = NSView(frame: .zero)
        _contentView = v
        addSubview(v)
        relayout()
    }

    open override var isFlipped: Bool { true }

    /// The view inside the box.
    open var contentView: NSView? {
        get { _contentView }
        set {
            _contentView?.removeFromSuperview()
            _contentView = newValue
            if let v = newValue { addSubview(v); relayout() }
        }
    }

    var isSeparator: Bool { boxType == .separator }

    /// The rectangle the border is drawn in (the title notches into it).
    open var borderRect: NSRect {
        guard !isSeparator else { return bounds }
        let top: CGFloat = (titlePosition == .noTitle || title.isEmpty) ? 0 : 6
        return NSRect(x: 0, y: top, width: bounds.width, height: max(0, bounds.height - top))
    }

    func relayout() {
        guard let v = _contentView else { return }
        if isSeparator { v.frame = .zero; return }
        let b = borderRect.insetBy(dx: contentViewMargins.width, dy: contentViewMargins.height)
        v.frame = NSRect(x: b.minX, y: b.minY + (titlePosition == .noTitle ? 0 : 6), width: max(0, b.width),
                         height: max(0, b.height - (titlePosition == .noTitle ? 0 : 6)))
    }

    open override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        relayout()
    }

    open func sizeToFit() {
        guard let v = _contentView else { return }
        let m = contentViewMargins
        setFrameSize(NSSize(width: v.frame.width + 2 * m.width, height: v.frame.height + 2 * m.height + 12))
    }

    open override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        if isSeparator {
            if bounds.width >= bounds.height {
                let y = (bounds.midY - 0.5).rounded(.down)
                drawPart("rule.separator", in: NSRect(x: 0, y: y, width: bounds.width, height: 1),
                         flipped: isFlipped, context: c)
            } else {
                let x = (bounds.midX - 0.5).rounded(.down)
                drawPart("rule.separator.vertical", in: NSRect(x: x, y: 0, width: 1, height: bounds.height),
                         flipped: isFlipped, context: c)
            }
            return
        }
        guard borderType != .noBorder else { return }
        let label = (titlePosition == .noTitle) ? "" : title
        drawPart("groupbox", state: PartState(label: label), in: borderRect, flipped: isFlipped, context: c)
    }
}
