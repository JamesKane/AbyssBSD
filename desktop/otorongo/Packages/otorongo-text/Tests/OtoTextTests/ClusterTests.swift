// SPDX-License-Identifier: BSD-2-Clause
//
// Regressions from the Phase 0/1 review: the shaping cache's key, fallback
// by whole characters, and tracking by spacing unit.

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) @testable import OtoText

private let dejavu: Font = {
    let url = Bundle.module.url(forResource: "DejaVuSans", withExtension: "ttf", subdirectory: "Fonts")!
    return Font(path: url.path)!
}()

@Suite struct ClusterTests {
    @Test func canonicallyEquivalentTextsAreCachedApart() {
        let pre = "\u{E9}", decomposed = "e\u{301}"
        #expect(pre == decomposed, "Swift calls them equal; the cache must not")
        let a = Shaper.shape(pre, size: 12, fonts: [dejavu])
        let b = Shaper.shape(decomposed, size: 12, fonts: [dejavu])
        #expect(Array(a.text.utf8) == Array(pre.utf8))
        #expect(Array(b.text.utf8) == Array(decomposed.utf8))
    }

    @Test func aCharacterIsNeverSplitAcrossFonts() {
        // Font 0 has the base but not the mark; font 1 has both.
        let text = "xa\u{301}y"
        let (items, missing) = Shaper.itemize(text, fontCount: 2) { font, sc in
            font == 1 || sc.value != 0x301
        }
        #expect(items.map(\.0) == [0, 1, 0])
        #expect(items.map(\.1) == [0..<1, 1..<4, 4..<5])
        #expect(missing.isEmpty)
    }

    @Test func joinersDoNotDecideTheFont() {
        // A ZWJ sequence: the joiner is in no font's map, and must not send
        // the character to the fallback.
        let text = "\u{1F469}\u{200D}\u{1F4BB}"
        let (items, missing) = Shaper.itemize(text, fontCount: 2) { font, sc in font == 1 && sc.value != 0x200D }
        #expect(items.map(\.0) == [1])
        #expect(missing.isEmpty)
    }

    @Test func trackingSpacesAMarkWithItsBase() {
        let run = Shaper.shape("x\u{301}o", size: 20, fonts: [dejavu])
        try? #require(run.glyphs.count == 3)
        let t = run.tracked(2)
        #expect(t.glyphs[0].advance == run.glyphs[0].advance, "the base keeps its advance; the mark stays on it")
        #expect(abs(t.width - (run.width + 4)) < 1e-9, "two spacing units, x+mark and o")
    }
}
