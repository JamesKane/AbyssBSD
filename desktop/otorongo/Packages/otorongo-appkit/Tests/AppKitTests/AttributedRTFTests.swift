// SPDX-License-Identifier: BSD-2-Clause
//
// PHASE5 T4: attributed strings to RTF and back. The bytes are OtoRTF's own
// tests'; these check what the adapter makes of them.

import Foundation
import Testing
@testable @_spi(Otorongo) import AppKit

@Suite struct AttributedRTFTests {
    private func sample() -> NSTextStorage {
        let s = NSTextStorage(string: "Plain bold italic\nCentred red\n")
        let font = NSFont(name: "Helvetica", size: 12)!
        s.addAttribute(.font, value: font, range: NSRange(location: 0, length: s.length))
        s.addAttribute(.font, value: NSFont(name: "Helvetica-Bold", size: 12)!, range: NSRange(location: 6, length: 4))
        s.addAttribute(.font, value: NSFont(name: "Helvetica-Italic", size: 14)!, range: NSRange(location: 11, length: 6))
        s.addAttribute(.underlineStyle, value: NSUnderlineStyle.single.rawValue, range: NSRange(location: 0, length: 5))
        s.addAttribute(.foregroundColor, value: NSColor(calibratedRed: 1, green: 0, blue: 0, alpha: 1), range: NSRange(location: 26, length: 3))
        let c = NSMutableParagraphStyle()
        c.alignment = .center; c.headIndent = 18; c.firstLineHeadIndent = 18
        c.addTabStop(NSTextTab(type: .rightTabStopType, location: 100))
        s.addAttribute(.paragraphStyle, value: c, range: NSRange(location: 18, length: 12))
        return s
    }

    @Test @MainActor func roundTripKeepsWhatItCarries() throws {
        let src = sample()
        let data = try #require(src.rtf(from: NSRange(location: 0, length: src.length)))
        #expect(data.starts(with: Data("{\\rtf1".utf8)))
        let back = try #require(NSTextStorage(rtf: data))
        #expect(back.string == src.string)
        func font(_ i: Int) -> NSFont? { back.attribute(.font, at: i, effectiveRange: nil) as? NSFont }
        #expect(font(0)?.isBold == false)
        #expect(font(7)?.isBold == true)
        #expect(font(12)?.isItalic == true && font(12)?.pointSize == 14)
        #expect(font(7)?.fontName.hasPrefix("Helvetica") == true)
        #expect(back.attribute(.underlineStyle, at: 2, effectiveRange: nil) as? Int == NSUnderlineStyle.single.rawValue)
        #expect(back.attribute(.underlineStyle, at: 8, effectiveRange: nil) == nil)
        let red = try #require(back.attribute(.foregroundColor, at: 27, effectiveRange: nil) as? NSColor)
        #expect(red._rgba.r == 1 && red._rgba.g == 0)
        let p = try #require(back.attribute(.paragraphStyle, at: 20, effectiveRange: nil) as? NSParagraphStyle)
        #expect(p.alignment == .center && p.headIndent == 18 && p.firstLineHeadIndent == 18)
        #expect(p.tabStops.map(\.location) == [100] && p.tabStops.first?.tabStopType == .rightTabStopType)
        let first = try #require(back.attribute(.paragraphStyle, at: 2, effectiveRange: nil) as? NSParagraphStyle)
        #expect(first.alignment == .natural)
    }

    @Test @MainActor func aSubrangeIsItsOwnDocument() throws {
        let src = sample()
        let data = try #require(src.rtf(from: NSRange(location: 6, length: 4)))
        #expect(NSTextStorage(rtf: data)?.string == "bold")
        #expect(src.rtf(from: NSRange(location: 0, length: src.length + 1)) == nil)
    }

    @Test @MainActor func notRTFIsRefused() {
        #expect(NSTextStorage(rtf: Data("hello".utf8)) == nil)
    }

    // MARK: Direction

    private func direction(_ s: NSAttributedString, _ at: Int) -> NSWritingDirection {
        ((s.attribute(.paragraphStyle, at: at, effectiveRange: nil) as? NSParagraphStyle)?.baseWritingDirection) ?? .natural
    }

    @Test @MainActor func paragraphDirectionsSurviveTheFile() throws {
        let hebrew = "\u{5E9}\u{5DC}\u{5D5}\u{5DD}\n", arabic = "\u{645}\u{631}\u{62D}\u{628}\u{627} abc\n"
        let src = NSTextStorage(string: hebrew + arabic + "abc\nfree \u{5D0}\n")
        func style(_ d: NSWritingDirection, _ a: NSTextAlignment) -> NSParagraphStyle {
            let s = NSMutableParagraphStyle(); s.baseWritingDirection = d; s.alignment = a; return s
        }
        let h = hebrew.utf16.count, a = arabic.utf16.count
        src.addAttribute(.paragraphStyle, value: style(.rightToLeft, .natural), range: NSRange(location: 0, length: h))
        src.addAttribute(.paragraphStyle, value: style(.rightToLeft, .left), range: NSRange(location: h, length: a))
        src.addAttribute(.paragraphStyle, value: style(.leftToRight, .natural), range: NSRange(location: h + a, length: 4))
        src.addAttribute(.writingDirection, value: 1, range: NSRange(location: h + 7, length: 3))
        src.addAttribute(.writingDirection, value: 0, range: NSRange(location: h + 3, length: 1))
        let data = try #require(src.rtf(from: NSRange(location: 0, length: src.length)))
        #expect(data.allSatisfy { $0 < 0x80 })
        let back = try #require(NSTextStorage(rtf: data))
        #expect(back.string == src.string)
        #expect(direction(back, 0) == .rightToLeft && direction(back, h - 1) == .rightToLeft)
        #expect(direction(back, h) == .rightToLeft && direction(back, h + a) == .leftToRight)
        #expect(direction(back, h + a + 4) == .natural)
        func align(_ i: Int) -> NSTextAlignment? { (back.attribute(.paragraphStyle, at: i, effectiveRange: nil) as? NSParagraphStyle)?.alignment }
        #expect(align(0) == .natural && align(h) == .left)
        func mark(_ i: Int) -> Int? { back.attribute(.writingDirection, at: i, effectiveRange: nil) as? Int }
        #expect(mark(h + 7) == 1 && mark(h + 9) == 1 && mark(h + 3) == 0)
        #expect(mark(0) == nil && mark(h + 6) == nil && mark(h + 10) == nil)
    }

    @Test @MainActor func aHandWrittenRightToLeftParagraphSetsTheBase() throws {
        let rtf = "{\\rtf1\\ansi{\\fonttbl{\\f0 Helvetica;}}\\pard\\rtlpar \\u1513?\\u1500?\\par\\pard \\u1513?\\par}"
        let s = try #require(NSTextStorage(rtf: Data(rtf.utf8)))
        #expect(s.string == "\u{5E9}\u{5DC}\n\u{5E9}\n")
        #expect(direction(s, 0) == .rightToLeft)
        #expect(direction(s, 3) == .natural)
    }
}
