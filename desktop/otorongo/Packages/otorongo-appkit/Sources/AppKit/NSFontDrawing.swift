// SPDX-License-Identifier: BSD-2-Clause
//
// Text for a view that places every glyph itself: Terminal's grid puts one
// character in each cell, so it needs a font's advance and a way to draw a
// run at a baseline. Cocoa's own route is `NSString.draw(at:withAttributes:)`;
// this is the same drawing without the attribute dictionary, as SPI until
// the string-drawing API is built (PHASE5 T5).

import CoreGraphics
import Foundation

extension NSFont {
    /// The width of `text` set in this font.
    @_spi(Otorongo) public func advance(of text: String) -> CGFloat {
        TextLine(text, font: self).width
    }

    /// Ascent plus descent plus leading, the height of one line of this font.
    @_spi(Otorongo) public var lineHeight: CGFloat { ascender - descender + leading }

    /// Draw `text` with its baseline starting at `baseline`, in the
    /// coordinates of a view that is flipped or not as `flipped` says.
    @_spi(Otorongo) public func draw(_ text: String, baseline: CGPoint, color: NSColor, flipped: Bool,
                                     in context: CGContext) {
        guard !text.isEmpty else { return }
        TextLine(text, font: self).draw(at: baseline, flipped: flipped, color: color.cgColor, in: context)
    }
}
