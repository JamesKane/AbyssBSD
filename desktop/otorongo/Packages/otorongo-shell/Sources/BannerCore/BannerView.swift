// SPDX-License-Identifier: BSD-2-Clause
//
// The banners as drawn, and a click on them (PHASE4 S7.N). Composed from
// the theme's verified parts: the sheet's pinstripe and edge for the card
// (clipped to rounded corners), Aqua's push button for an action, the
// interface font; see refcheck/notification-banner-composed.md.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

package final class BannerView: NSView {
    package let model: BannerModel
    /// The person pressed and released on a card or one of its buttons.
    package var onActivate: ((BannerModel.Hit) -> Void)?
    /// What is held down, while the button is.
    private var pressed: BannerModel.Hit? { didSet { if pressed != oldValue { needsDisplay = true } } }
    /// Pictures made from the icons and images, by what they came from.
    private var pictures: [String: CGImage] = [:]

    package init(model: BannerModel, frame: NSRect) {
        self.model = model
        super.init(frame: frame)
    }

    package required init?(coder: NSCoder) { nil }

    package override var isFlipped: Bool { true }
    /// The banners never take the keyboard, and a press on one is never the
    /// first of a focus.
    package override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    package override var acceptsFirstResponder: Bool { false }

    nonisolated package static func measure(_ text: String, _ size: CGFloat, _ bold: Bool) -> CGFloat {
        Shaper.shape(text, size: size, fonts: Appearance.fonts(.interface, bold: bold)).width
    }

    // MARK: the pointer

    private func hit(_ event: NSEvent) -> BannerModel.Hit? {
        model.hit(convert(event.locationInWindow, from: nil))
    }

    package override func mouseDown(with event: NSEvent) { pressed = hit(event) }

    package override func mouseDragged(with event: NSEvent) {
        // Held on while the pointer stays where it went down.
        if let was = pressed, hit(event) != was { pressed = nil }
    }

    package override func mouseUp(with event: NSEvent) {
        let was = pressed
        pressed = nil
        if let was, hit(event) == was { onActivate?(was) }
    }

    // MARK: drawing

    /// The picture for a card's icon: the image it sent, else the file its
    /// icon names (a regular file, small), else the theme's icon.
    private func picture(of card: BannerCard, side: Int) -> CGImage? {
        let key = "\(card.post.id) \(card.post.icon) \(card.post.image == nil ? 0 : 1) \(side)"
        if let known = pictures[key] { return known }
        let made: CGImage?
        if let sent = card.post.image {
            made = Self.image(sent)
        } else {
            made = Self.render(Self.icon(named: card.post.icon, side: CGFloat(side)), side: side)
        }
        if pictures.count >= 64 { pictures = [:] }
        pictures[key] = made
        return made
    }

    /// The most an icon file may be: an application's choice is untrusted.
    package static let largestIconFile = 1 << 20

    package static func icon(named name: String, side: CGFloat) -> NSImage {
        let size = NSSize(width: side, height: side)
        if name.hasPrefix("/") {
            var info = stat()
            if unsafe stat(name, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_size <= largestIconFile,
               let image = NSImage(contentsOfFile: name) { return image }
        }
        // The few freedesktop names the theme has a picture for.
        let own: String
        switch name {
        case let n where n.hasPrefix("mail") || n.hasPrefix("email"): own = "dock.icon.mail"
        case let n where n.hasPrefix("dialog-") || n.hasPrefix("emblem-"): own = "dock.icon.genericApp"
        case let n where n.hasPrefix("folder"): own = "icon.folder"
        case let n where n.hasPrefix("user-trash"): own = "icon.trash"
        default: own = "dock.icon.genericApp"
        }
        return NSImage(themeIcon: own, size: size) ?? NSImage(size: size)
    }

    /// `image` as a bitmap `side` pixels square.
    private static func render(_ image: NSImage, side: Int) -> CGImage? {
        guard let c = unsafe CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue) else { return nil }
        c.clear(CGRect(x: 0, y: 0, width: side, height: side))
        let previous = NSGraphicsContext.current
        NSGraphicsContext.current = NSGraphicsContext(cgContext: c, flipped: false)
        image.draw(in: NSRect(x: 0, y: 0, width: side, height: side), from: .zero, operation: .sourceOver,
                   fraction: 1)
        NSGraphicsContext.current = previous
        return c.makeImage()
    }

    /// The pixels an application sent, premultiplied BGRA.
    private static func image(_ sent: NotificationWire.Image) -> CGImage? {
        guard sent.pixels.count == sent.width * sent.height * 4,
              let c = unsafe CGContext(data: nil, width: sent.width, height: sent.height, bitsPerComponent: 8,
                                bytesPerRow: sent.width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue),
              let data = unsafe c.data else { return nil }
        unsafe sent.pixels.withUnsafeBytes { raw in
            if let from = raw.baseAddress { unsafe data.copyMemory(from: from, byteCount: raw.count) }
        }
        return c.makeImage()
    }

    package override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        typealias M = BannerMetrics
        let ink = Appearance.theme.color("menuBarText") ?? CGColor(gray: 0, alpha: 1)
        let edge = Appearance.theme.color("chrome.sheetEdge") ?? CGColor(gray: 0.6, alpha: 1)
        for placed in model.placed {
            let box = placed.frame, card = placed.card
            let round = unsafe CGPath(roundedRect: box, cornerWidth: M.corner, cornerHeight: M.corner, transform: nil)
            // The drop shadow, from a filled card under the real one.
            c.saveGState()
            c.setShadow(offset: CGSize(width: 0, height: 2), blur: 7, color: CGColor(gray: 0, alpha: 0.45))
            c.addPath(round)
            c.setFillColor(CGColor(gray: 0.93, alpha: 1))
            c.fillPath()
            c.restoreGState()
            c.saveGState()
            c.addPath(round)
            c.clip()
            try? Appearance.drawPart("pinstripe.panel", in: box, context: c)
            c.restoreGState()
            c.addPath(unsafe CGPath(roundedRect: box.insetBy(dx: 0.5, dy: 0.5), cornerWidth: M.corner - 0.5,
                             cornerHeight: M.corner - 0.5, transform: nil))
            c.setStrokeColor(edge)
            c.setLineWidth(1)
            c.strokePath()

            let side = Int(M.iconSide)
            if let icon = picture(of: card, side: side) {
                // y runs down here; the bitmap is upright.
                c.saveGState()
                c.translateBy(x: box.minX + M.padding, y: box.minY + M.padding + M.iconSide)
                c.scaleBy(x: 1, y: -1)
                c.draw(icon, in: CGRect(x: 0, y: 0, width: M.iconSide, height: M.iconSide))
                c.restoreGState()
            }
            c.setFillColor(ink)
            text(card.summary, size: M.summarySize, bold: true,
                 at: CGPoint(x: box.minX + M.textX, y: box.minY + M.padding + 12), in: c)
            c.setFillColor(CGColor(gray: 0.2, alpha: 1))
            for (i, line) in card.body.enumerated() {
                text(line, size: M.bodySize, bold: false,
                     at: CGPoint(x: box.minX + M.textX,
                                 y: box.minY + M.padding + M.summaryLine + CGFloat(i) * M.bodyLine + 11), in: c)
            }
            for b in card.buttons {
                let frame = b.frame.offsetBy(dx: box.minX, dy: box.minY)
                let down = pressed == .button(card.post.id, b.key)
                try? Appearance.drawPart("button", state: PartState(down ? .pressed : []), in: frame, context: c)
                let width = Self.measure(b.label, M.summarySize, false)
                c.setFillColor(ink)
                // The label centred in the 21-high body, as a push button's is.
                text(b.label, size: M.summarySize, bold: false,
                     at: CGPoint(x: frame.minX + ((frame.width - width) / 2).rounded(), y: frame.minY + 15), in: c)
            }
        }
    }

    /// `string` with its baseline at `origin`, in the fill colour (the view runs down).
    private func text(_ string: String, size: CGFloat, bold: Bool, at origin: CGPoint, in c: CGContext) {
        guard !string.isEmpty else { return }
        let run = Shaper.shape(string, size: size, fonts: Appearance.fonts(.interface, bold: bold))
        c.saveGState()
        c.translateBy(x: origin.x, y: origin.y)
        c.scaleBy(x: 1, y: -1)
        c.draw(run, at: .zero)
        c.restoreGState()
    }
}
