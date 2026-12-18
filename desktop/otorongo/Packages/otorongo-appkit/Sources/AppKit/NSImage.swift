// SPDX-License-Identifier: BSD-2-Clause
//
// NSImage (PHASE4 S1.3), from Apple's public documentation: what the menu
// bar and the Dock need to show an icon. The public members below have
// documentation pages today, except lockFocus() and unlockFocus(), whose
// pages exist, date them to Mac OS X 10.0 and mark them deprecated in
// macOS 27. The others' pages give no "introduced" version, so theirs is
// UNVERIFIED.
//
// Not here yet (documented versions in brackets, where given): image
// representations (NSImageRep), names and NSImage(named:), template images
// (10.5), draw(in:) (10.9) and the respectFlipped drawing method (10.6).
// An image holds one picture, a bitmap or a theme icon. A PNG is one point to a pixel: its resolution
// metadata is not read.
//
// Apple's class page shows no main-actor isolation, and this class has
// none. Apple's is Sendable and this one is not, since its size and
// picture can change. The methods that draw are @MainActor, because
// NSGraphicsContext.current is.

@_spi(Otorongo) internal import Appearance
@_spi(Otorongo) import CoreGraphics

#if OTO_OBJC
@objc(NSImage) @objcMembers
#endif
open class NSImage: NSObject {
    private enum Content {
        case empty
        case bitmap(CGImage)
        /// A draw list in the theme, drawn as vectors at whatever size.
        case themeIcon(String)
    }

    private var content = Content.empty
    private var focus: [(context: CGContext, previous: NSGraphicsContext?)] = []

    /// The size in points. Changing it scales the picture.
    open var size: NSSize

    /// An empty image, to be drawn into with `lockFocus()`.
    public init(size: NSSize) {
        self.size = size
        super.init()
    }

    /// An image from PNG, JPEG, GIF or TIFF data (told by the first bytes);
    /// nil for anything else.
    public convenience init?(data: Data) {
        guard let image = CGImage.decode(data) else { return nil }
        self.init(size: NSSize(width: image.width, height: image.height))
        content = .bitmap(image)
    }

    public convenience init?(contentsOf url: URL) {
        guard url.isFileURL, let data = try? Data(contentsOf: url) else { return nil }
        self.init(data: data)
    }

    public convenience init?(contentsOfFile fileName: String) {
        self.init(contentsOf: URL(fileURLWithPath: fileName))
    }

    /// An image of `cgImage` at `size` points; a zero size means a point
    /// to a pixel. SPI for the shell for now; Apple documents a public
    /// initialiser of this spelling, introduced in Mac OS X 10.6.
    @_spi(Otorongo)
    public convenience init(cgImage: CGImage, size: NSSize) {
        self.init(size: size == .zero ? NSSize(width: cgImage.width, height: cgImage.height) : size)
        content = .bitmap(cgImage)
    }

    /// The theme's icon part `name` (such as `icon.folder`); nil when the
    /// theme has no such part.
    @_spi(Otorongo)
    public convenience init?(themeIcon name: String, size: NSSize) {
        guard Appearance.partNames().contains(name) else { return nil }
        self.init(size: size)
        content = .themeIcon(name)
    }

    /// Whether there is anything to draw. (That an image made with
    /// `init(size:)` is not valid until drawn into is unverified.)
    open var isValid: Bool {
        if case .empty = content { return false }
        return size.width > 0 && size.height > 0
    }

    // MARK: Drawing the image

    /// Draw the part `fromRect` of the image (in its own points, origin at
    /// the bottom left; `.zero` for all of it) scaled into `rect`, combined
    /// by `op` at opacity `delta`. The picture follows the context's
    /// coordinates, so in a flipped view it is upside down.
    @MainActor open func draw(in rect: NSRect, from fromRect: NSRect, operation op: NSCompositingOperation,
                              fraction delta: CGFloat) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        render(in: rect, from: fromRect, mode: Self.blendMode(op), alpha: delta, context: context)
    }

    /// As `draw(in:from:operation:fraction:)`, unscaled, with its origin
    /// at `point`.
    @MainActor open func draw(at point: NSPoint, from fromRect: NSRect, operation op: NSCompositingOperation,
                              fraction delta: CGFloat) {
        let extent = fromRect == .zero ? size : fromRect.size
        draw(in: NSRect(origin: point, size: extent), from: fromRect, operation: op, fraction: delta)
    }

    /// Draw the whole image the right way up into `rect`, whichever way the
    /// context's y runs.
    @_spi(Otorongo)
    @MainActor public func _draw(upright rect: NSRect, flipped: Bool, fraction: CGFloat = 1) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        context.saveGState()
        defer { context.restoreGState() }
        if flipped {
            context.translateBy(x: 0, y: rect.minY + rect.maxY)
            context.scaleBy(x: 1, y: -1)
        }
        render(in: rect, from: .zero, mode: .normal, alpha: fraction, context: context)
    }

    // MARK: Drawing into the image

    /// Send drawing to the image, over what it holds, until the matching
    /// `unlockFocus()`. The result is a bitmap of one pixel to a point
    /// (sizes round up). Traps on a size with no pixels.
    @MainActor open func lockFocus() {
        guard let context = Self.bitmapContext(width: size.width, height: size.height) else {
            preconditionFailure("NSImage.lockFocus: cannot draw into an image of size \(size)")
        }
        render(in: NSRect(origin: .zero, size: size), from: .zero, mode: .normal, alpha: 1, context: context)
        focus.append((context, NSGraphicsContext.current))
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
    }

    @MainActor open func unlockFocus() {
        guard let (context, previous) = focus.popLast() else {
            preconditionFailure("NSImage.unlockFocus without lockFocus")
        }
        NSGraphicsContext.current = previous
        if let image = context.makeImage() { content = .bitmap(image) }
    }

    /// The picture as a bitmap at `scale` pixels to a point, for what
    /// cannot take an NSImage (a menu extra sent to the menu bar).
    @_spi(Otorongo)
    @MainActor public func rasterized(scale: CGFloat = 1) -> CGImage? {
        guard isValid,
              let context = Self.bitmapContext(width: size.width * scale, height: size.height * scale)
        else { return nil }
        context.scaleBy(x: scale, y: scale)
        render(in: NSRect(origin: .zero, size: size), from: .zero, mode: .normal, alpha: 1, context: context)
        return context.makeImage()
    }

    // MARK: Internals

    /// A clear premultiplied ARGB context, sizes rounded up; nil when that
    /// is no pixels, or too many.
    private static func bitmapContext(width: CGFloat, height: CGFloat) -> CGContext? {
        let w = width.rounded(.up), h = height.rounded(.up)
        guard w >= 1, h >= 1, w <= 16384, h <= 16384 else { return nil }
        return unsafe CGContext(data: nil, width: Int(w), height: Int(h), bitsPerComponent: 8, bytesPerRow: 0,
                         space: CGColorSpaceCreateDeviceRGB(),
                         bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                             | CGBitmapInfo.byteOrder32Little.rawValue)
    }

    @MainActor private func render(in rect: NSRect, from fromRect: NSRect, mode: CGBlendMode, alpha: CGFloat,
                                   context: CGContext) {
        let whole = NSRect(origin: .zero, size: size)
        let source = fromRect == .zero ? whole : fromRect
        guard rect.width > 0, rect.height > 0, source.width > 0, source.height > 0,
              size.width > 0, size.height > 0 else { return }
        // Where the whole image falls when `source` lands on `rect`.
        let sx = rect.width / source.width, sy = rect.height / source.height
        let full = NSRect(x: rect.minX - source.minX * sx, y: rect.minY - source.minY * sy,
                          width: size.width * sx, height: size.height * sy)
        context.saveGState()
        defer { context.restoreGState() }
        context.setAlpha(alpha)
        context.setBlendMode(mode)
        switch content {
        case .empty:
            return
        case .bitmap(let image):
            if source == whole {
                context.draw(image, in: rect)
            } else if let part = Self.crop(image, to: source, of: size) {
                // Cut out first, so scaling does not sample the neighbours.
                context.draw(part, in: rect)
            } else {
                context.clip(to: rect)
                context.draw(image, in: full)
            }
        case .themeIcon(let name):
            // Part of an icon, or an operation that acts outside what it
            // draws, must not reach past `rect`. A plain draw is left
            // unclipped, for the icon's shadow.
            if source != whole || mode != .normal { context.clip(to: rect) }
            // The layer makes the opacity and the operation act on the icon
            // as a whole, not on each of its strokes. (With `.copy`, a
            // layer's clear pixels leave the destination, unlike a bitmap's.)
            context.beginTransparencyLayer()
            defer { context.endTransparencyLayer() }
            do {
                try Appearance.drawPart(name, in: full, context: context)
            } catch {
                // The theme was changed for one without this icon.
                Unsupported.note("\(error)", instead: "nothing drawn", from: "AppKit")
            }
        }
    }

    /// The pixels of `source` (points, y up, in an image `size` points),
    /// when it falls on whole pixels inside the image.
    private static func crop(_ image: CGImage, to source: NSRect, of size: NSSize) -> CGImage? {
        let sx = CGFloat(image.width) / size.width, sy = CGFloat(image.height) / size.height
        let pixels = NSRect(x: source.minX * sx, y: (size.height - source.maxY) * sy,
                            width: source.width * sx, height: source.height * sy)
        guard pixels == pixels.integral,
              NSRect(x: 0, y: 0, width: image.width, height: image.height).contains(pixels) else { return nil }
        return image.cropping(to: pixels)
    }

    private static func blendMode(_ op: NSCompositingOperation) -> CGBlendMode {
        switch op {
        case .clear: .clear
        case .copy: .copy
        case .sourceOver: .normal
        case .sourceIn: .sourceIn
        case .sourceOut: .sourceOut
        case .sourceAtop: .sourceAtop
        case .destinationOver: .destinationOver
        case .destinationIn: .destinationIn
        case .destinationOut: .destinationOut
        case .destinationAtop: .destinationAtop
        case .xor: .xor
        case .plusDarker: .plusDarker     // CoreGraphics says it cannot, once
        case .plusLighter: .plusLighter
        @unknown default: .normal
        }
    }
}
