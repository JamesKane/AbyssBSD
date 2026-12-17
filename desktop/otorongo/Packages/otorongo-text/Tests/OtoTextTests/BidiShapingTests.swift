// SPDX-License-Identifier: BSD-2-Clause
//
// Shaping in a direction: right-to-left runs come out in visual order, a
// mirrored character is mirrored once, and `.automatic` resolves UAX #9.

import Testing
import Foundation
@_spi(Otorongo) import OtoText

private let dejavu: Font = {
    let url = Bundle.module.url(forResource: "DejaVuSans", withExtension: "ttf", subdirectory: "Fonts")!
    return Font(path: url.path)!
}()

@Suite struct BidiShapingTests {
    private let hebrew = "\u{05D0}\u{05D1}\u{05D2}"   // alef bet gimel

    @Test func aRightToLeftRunIsInVisualOrder() {
        let r = Shaper.shape(hebrew, size: 20, fonts: [dejavu], direction: .rightToLeft)
        let l = Shaper.shape(hebrew, size: 20, fonts: [dejavu], direction: .leftToRight)
        #expect(r.glyphs.count == 3 && l.glyphs.count == 3)
        // Clusters descend (the last character is leftmost), and the glyphs are the same set.
        #expect(r.glyphs.map(\.cluster) == l.glyphs.map(\.cluster).reversed())
        #expect(r.glyphs.map(\.id) == l.glyphs.map(\.id).reversed())
        #expect(abs(r.width - l.width) < 0.001)
    }

    @Test func aPairedCharacterIsMirroredOnceInARightToLeftRun() {
        let open = Shaper.shape("(", size: 20, fonts: [dejavu], direction: .leftToRight).glyphs[0].id
        let close = Shaper.shape(")", size: 20, fonts: [dejavu], direction: .leftToRight).glyphs[0].id
        #expect(open != close)
        #expect(Shaper.shape("(", size: 20, fonts: [dejavu], direction: .rightToLeft).glyphs[0].id == close)
        #expect(Shaper.shape(")", size: 20, fonts: [dejavu], direction: .rightToLeft).glyphs[0].id == open)
    }

    @Test func automaticOrdersMixedTextVisually() {
        // "ab " + Hebrew: left to right paragraph; the Hebrew run is last and reversed.
        let r = Shaper.shape("ab \(hebrew)", size: 20, fonts: [dejavu])
        #expect(r.glyphs.map(\.cluster) == [0, 1, 2, 7, 5, 3])
    }

    @Test func automaticMakesAHebrewParagraphRightToLeft() {
        // Hebrew first: the paragraph is RTL, so the Latin word is leftmost and the Hebrew rightmost, reversed.
        let r = Shaper.shape("\(hebrew) ab", size: 20, fonts: [dejavu])
        #expect(r.glyphs.map(\.cluster) == [7, 8, 6, 4, 2, 0])
    }

    @Test func plainTextIsUnchanged() {
        let a = Shaper.shape("Otorongo", size: 13, fonts: [dejavu], direction: .automatic)
        let b = Shaper.shape("Otorongo", size: 13, fonts: [dejavu], direction: .leftToRight)
        #expect(a.glyphs == b.glyphs && a.width == b.width)
    }
}
