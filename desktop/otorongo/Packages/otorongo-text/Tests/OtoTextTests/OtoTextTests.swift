// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

private let dejavu: Font = {
    let url = Bundle.module.url(forResource: "DejaVuSans", withExtension: "ttf", subdirectory: "Fonts")!
    return Font(path: url.path)!
}()

@Suite struct FontTests {
    @Test func aFontFileOpensWithItsNames() {
        #expect(dejavu.family == "DejaVu Sans")
        #expect(dejavu.style == "Book")
    }

    @Test func metricsScaleWithSize() {
        let m12 = dejavu.metrics(size: 12), m24 = dejavu.metrics(size: 24)
        #expect(m12.unitsPerEm == 2048)
        #expect(abs(m24.ascent - 2 * m12.ascent) < 1e-9)
        #expect(m12.ascent > 0 && m12.descent > 0 && m12.xHeight > 0 && m12.capHeight > m12.xHeight)
    }

    @Test func coverageIsReported() {
        #expect(dejavu.hasGlyph(for: "A"))
        #expect(dejavu.hasGlyph(for: "⌘"))
        #expect(!dejavu.hasGlyph(for: "\u{4E2D}"))   // 中: not in DejaVu Sans
    }

    @Test func aFamilyMatchesOnlyItself() {
        let dir = Bundle.module.url(forResource: "Fonts", withExtension: nil)!.path
        FontLibrary.addDirectory(dir)
        #expect(Font.matching(family: "DejaVu Sans")?.family == "DejaVu Sans")
        #expect(Font.matching(family: "No Such Family Anywhere") == nil, "a substitute is not the family")
    }
}

@Suite struct ShapingTests {
    @Test func advancesAreFractionalAndScale() {
        let a = Shaper.shape("Otorongo", size: 13, fonts: [dejavu])
        let b = Shaper.shape("Otorongo", size: 26, fonts: [dejavu])
        #expect(a.glyphs.count == 8)
        #expect(abs(b.width - 2 * a.width) < 0.05)
        #expect(a.width != a.width.rounded(), "unhinted advances are not whole pixels")
    }

    @Test func kerningTightensAV() {
        let av = Shaper.shape("AV", size: 20, fonts: [dejavu]).width
        let sum = Shaper.shape("A", size: 20, fonts: [dejavu]).width + Shaper.shape("V", size: 20, fonts: [dejavu]).width
        #expect(av < sum)
    }

    @Test func clustersAreUTF8Offsets() {
        let r = Shaper.shape("é⌘x", size: 12, fonts: [dejavu])
        #expect(r.glyphs.map(\.cluster) == [0, 2, 5])
    }

    @Test func missingScalarsAreReportedNotHidden() {
        let r = Shaper.shape("a中b", size: 12, fonts: [dejavu])
        #expect(r.missing == ["\u{4E2D}"])
        #expect(r.glyphs.count == 3)
    }

    @Test func runsAreCached() {
        let a = Shaper.shape("cached", size: 11, fonts: [dejavu])
        let b = Shaper.shape("cached", size: 11, fonts: [dejavu])
        #expect(a.glyphs == b.glyphs && a.width == b.width)
    }
}

@Suite struct DrawingTests {
    private func context() -> CGContext {
        CGContext(data: nil, width: 120, height: 30, bitsPerComponent: 8, bytesPerRow: 0,
                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                  bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    }

    /// Rows (top-down) that hold ink.
    private func inkRows(_ c: CGContext) -> [Int] {
        let img = c.makeImage()!
        return (0..<img.height).filter { y in (0..<img.width).contains { img.pixel(x: $0, y: y).a > 0 } }
    }

    @Test func textSitsOnItsBaselineUpright() {
        let c = context()
        c.setFillColor(gray: 0, alpha: 1)
        let run = Shaper.shape("Hxg", size: 20, fonts: [dejavu])
        c.draw(run, at: CGPoint(x: 4, y: 10))   // baseline 10 px above the bottom: row 19 from the top
        let rows = inkRows(c)
        let m = dejavu.metrics(size: 20)
        // Cap height above the baseline, the g's descender below it.
        #expect(abs(Double(rows.first!) - (19 - Double(m.capHeight))) <= 1.5, "rows \(rows.first!)…\(rows.last!)")
        #expect(rows.last! > 19, "the descender hangs below the baseline (upright, not mirrored)")
    }

    @Test func textTakesTheFillColourAndAlpha() {
        let c = context()
        c.setFillColor(red: 1, green: 0, blue: 0, alpha: 1)
        c.setAlpha(0.5)
        c.draw(Shaper.shape("█", size: 20, fonts: [dejavu]), at: CGPoint(x: 4, y: 8))
        let img = c.makeImage()!
        let p = img.pixel(x: 8, y: 14)
        #expect(abs(Int(p.a) - 128) <= 2 && p.r == p.a && p.g == 0)
    }
}
