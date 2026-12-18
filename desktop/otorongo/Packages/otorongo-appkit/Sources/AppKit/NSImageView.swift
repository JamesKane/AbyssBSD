// SPDX-License-Identifier: BSD-2-Clause
//
// NSImageView (PHASE4 S5.6), from Apple's public documentation: a picture
// in a frame. Not here: editing it by dragging, cut and paste, frame styles
// and animation. A click goes to the view behind, as nothing here takes it.

#if OTO_OBJC
@objc(NSImageView) @objcMembers
#endif
@MainActor
open class NSImageView: NSControl {
    open var image: NSImage? { didSet { needsDisplay = true } }
    open var imageScaling: NSImageScaling = .scaleProportionallyDown { didSet { needsDisplay = true } }
    /// Where a picture smaller than the view goes in it; centred by default.
    /// A table gives its cell view the data source's value, which for a
    /// picture is an image. (**Unverified:** Apple's pages for `NSImageView`
    /// don't say.)
    open override var objectValue: Any? {
        get { image }
        set { image = newValue as? NSImage }
    }

    open var imageAlignment: NSImageAlignment = .alignCenter { didSet { needsDisplay = true } }

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
    }

    /// A view of `image`, its size.
    public convenience init(image: NSImage) {
        self.init(frame: NSRect(origin: .zero, size: image.size))
        self.image = image
    }

    /// Where the picture goes: centred, scaled as `imageScaling` says.
    var _imageRect: NSRect {
        guard let size = image?.size, size.width > 0, size.height > 0 else { return .zero }
        var drawn = size
        let across = bounds.width / size.width, down = bounds.height / size.height
        switch imageScaling {
        case .scaleAxesIndependently:
            drawn = bounds.size
        case .scaleProportionallyUpOrDown, .scaleProportionallyDown:
            var by = min(across, down)
            if imageScaling == .scaleProportionallyDown { by = min(by, 1) }
            drawn = NSSize(width: size.width * by, height: size.height * by)
        default:
            break
        }
        // Across by the alignment's left or right; up and down by its top or
        // bottom, which is the side of the view that is seen at the top.
        let left: Bool, right: Bool, top: Bool, bottom: Bool
        switch imageAlignment {
        case .alignTopLeft: (left, right, top, bottom) = (true, false, true, false)
        case .alignTopRight: (left, right, top, bottom) = (false, true, true, false)
        case .alignBottomLeft: (left, right, top, bottom) = (true, false, false, true)
        case .alignBottomRight: (left, right, top, bottom) = (false, true, false, true)
        case .alignTop: (left, right, top, bottom) = (false, false, true, false)
        case .alignBottom: (left, right, top, bottom) = (false, false, false, true)
        case .alignLeft: (left, right, top, bottom) = (true, false, false, false)
        case .alignRight: (left, right, top, bottom) = (false, true, false, false)
        default: (left, right, top, bottom) = (false, false, false, false)
        }
        let spareX = bounds.width - drawn.width, spareY = bounds.height - drawn.height
        let x = left ? 0 : right ? spareX : (spareX / 2).rounded(.down)
        let high = isFlipped ? top : bottom
        let low = isFlipped ? bottom : top
        let y = high ? 0 : low ? spareY : (spareY / 2).rounded(.down)
        return NSRect(x: x, y: y, width: drawn.width, height: drawn.height)
    }

    open override func draw(_ dirtyRect: NSRect) {
        guard let image, !_imageRect.isEmpty else { return }
        image._draw(upright: _imageRect, flipped: isFlipped, fraction: isEnabled ? 1 : 0.5)
    }

    open override func hitTest(_ point: NSPoint) -> NSView? { nil }
}
