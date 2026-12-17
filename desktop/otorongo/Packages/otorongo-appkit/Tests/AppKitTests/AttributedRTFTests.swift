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
        #expect(first.alignment == .left)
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
}
