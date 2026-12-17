// SPDX-License-Identifier: BSD-2-Clause
//
// Bidirectional text in NSLayoutManager (UAX #9, PHASE6 S5): where lines put
// right-to-left text, where the insertion point and selection go, and what
// the arrow keys do. Positions are compared with each other, not with fixed
// numbers, because the fonts are the theme's.

import Testing
@testable @_spi(Otorongo) import AppKit

@MainActor private var kept: [NSTextStorage] = []

@MainActor
private func setup(_ text: String, width: CGFloat = 300, style: NSParagraphStyle? = nil) -> (NSTextStorage, NSLayoutManager, NSTextContainer) {
    var a: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: 13)]
    if let style { a[.paragraphStyle] = style }
    let storage = NSTextStorage(string: text, attributes: a)
    let lm = NSLayoutManager()
    let tc = NSTextContainer(size: NSSize(width: width, height: NSTextContainer.unboundedSize))
    lm.addTextContainer(tc)
    storage.addLayoutManager(lm)
    kept.append(storage)
    return (storage, lm, tc)
}

private let alef = "\u{05D0}", bet = "\u{05D1}", gimel = "\u{05D2}"

@MainActor @Suite struct BidiLayoutTests {
    @Test func aHebrewParagraphIsRightAligned() {
        let (_, lm, tc) = setup("\(alef)\(bet)\(gimel)")
        let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil)
        #expect(abs(used.maxX - (tc.size.width - tc.lineFragmentPadding)) < 0.5, "used \(used) in \(tc.size.width)")
        // The start of the text is at the right edge; its end at the left.
        let start = lm.insertionPoint(forCharacterIndex: 0).x, end = lm.insertionPoint(forCharacterIndex: 3).x
        #expect(start > end)
        #expect(abs(start - used.maxX) < 0.5 && abs(end - used.minX) < 0.5)
    }

    @Test func latinTextInAnExplicitlyRightToLeftParagraphIsRightAligned() {
        let style = NSMutableParagraphStyle()
        style.baseWritingDirection = .rightToLeft
        let (_, lm, tc) = setup("abc", style: style)
        let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil)
        #expect(abs(used.maxX - (tc.size.width - tc.lineFragmentPadding)) < 0.5)
        // The Latin run reads left to right inside it, and the insertion point at the text's start
        // is where a right-to-left character typed there would go: at the right edge.
        #expect(lm.insertionPoint(forCharacterIndex: 1).x < lm.insertionPoint(forCharacterIndex: 2).x)
        #expect(abs(lm.insertionPoint(forCharacterIndex: 0).x - used.maxX) < 0.5)
        #expect(abs(lm.insertionPoint(forCharacterIndex: 3).x - used.minX) < 0.5)
    }

    @Test func hebrewInALatinLineReadsRightToLeftAndTheRestStays() {
        let (_, lm, _) = setup("ab \(alef)\(bet)\(gimel) cd")   // indices: a0 b1 _2 א3 ב4 ג5 _6 c7 d8
        func x(_ i: Int) -> CGFloat { lm.insertionPoint(forCharacterIndex: i).x }
        #expect(x(0) < x(1) && x(1) < x(2))
        // Inside the Hebrew word the later letters are to the left: after alef is right of after bet.
        #expect(x(5) < x(4))
        #expect(x(7) < x(8))
        // "cd" is to the right of the Hebrew word and "ab" to its left.
        #expect(x(7) > max(x(3), x(4), x(5)) && x(2) <= min(x(3), x(4), x(5)) + 0.5 && x(6) <= x(7))
    }

    @Test func hitTestingFindsTheIndexUnderTheCaret() {
        let (_, lm, tc) = setup("ab \(alef)\(bet)\(gimel) cd")
        for i in [0, 1, 4, 5, 7, 8] {
            let p = lm.insertionPoint(forCharacterIndex: i)
            let hit = lm.characterIndex(for: NSPoint(x: p.x, y: p.line.midY), in: tc, fractionOfDistanceBetweenInsertionPoints: nil)
            #expect(hit == i, "index \(i) drawn at \(p.x) is hit as \(hit)")
        }
    }

    @Test func aSelectionAcrossADirectionChangeIsTwoRectangles() {
        let (_, lm, _) = setup("ab \(alef)\(bet)\(gimel) cd")
        var rects: [NSRect] = []
        // "b " and the first two Hebrew letters: the Hebrew part is at the run's right, so a gap (the third letter) lies between.
        lm.enumerateEnclosingRects(forGlyphRange: NSRange(location: 1, length: 4)) { rects.append($0) }
        #expect(rects.count == 2, "\(rects)")
        // A selection inside the Hebrew word alone is one rectangle between two of its letters' edges.
        var inner: [NSRect] = []
        lm.enumerateEnclosingRects(forGlyphRange: NSRange(location: 3, length: 3)) { inner.append($0) }
        #expect(inner.count == 1)
        let w = [lm.insertionPoint(forCharacterIndex: 3).x, lm.insertionPoint(forCharacterIndex: 5).x]
        #expect(abs(inner[0].minX - w.min()!) < 0.6 || abs(inner[0].maxX - w.max()!) < 0.6)
    }

    @Test func plainSelectionsAreOneRectangleAsBefore() {
        let (_, lm, _) = setup("hello world")
        var rects: [NSRect] = []
        lm.enumerateEnclosingRects(forGlyphRange: NSRange(location: 2, length: 6)) { rects.append($0) }
        #expect(rects.count == 1)
    }

    @Test func arrowStepsGoByTheScreenAndReachEveryIndex() {
        let (_, lm, _) = setup("ab \(alef)\(bet)")   // a0 b1 _2 א3 ב4 end5; Latin paragraph
        var i = 0, visited = [0]
        var lastX = lm.insertionPoint(forCharacterIndex: 0).x
        for _ in 0..<10 {
            guard case .to(let j) = lm.visualMove(from: i, left: false) else { break }
            let x = lm.insertionPoint(forCharacterIndex: j).x
            #expect(x > lastX, "stepping right moved to \(j) at \(x) from \(lastX)")
            lastX = x; i = j; visited.append(j)
        }
        #expect(Set(visited) == Set(0...5), "\(visited)")
        // And back again to the start.
        for _ in 0..<10 { guard case .to(let j) = lm.visualMove(from: i, left: true) else { break }; i = j }
        #expect(i == 0)
        // At the right end of a left-to-right paragraph the step leaves the line, towards the next one.
        guard case .pastEnd(let forward, _) = lm.visualMove(from: i == 0 ? 5 : i, left: false) else { Issue.record("expected pastEnd"); return }
        #expect(forward)
    }

    @Test func leftToRightTextKeepsLogicalSteps() {
        let (_, lm, _) = setup("plain text")
        #expect(lm.visualMove(from: 3, left: true) == .logical)
    }

    @Test func aRightToLeftParagraphWrapsFromTheRight() {
        let word = "\(alef)\(bet)\(gimel)"
        let (_, lm, tc) = setup(Array(repeating: word, count: 12).joined(separator: " "), width: 120)
        var r = NSRange()
        var lines = 0, i = 0
        while i < lm.numberOfGlyphs {
            let rect = unsafe lm.lineFragmentRect(forGlyphAt: i, effectiveRange: &r)
            let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: i, effectiveRange: nil)
            #expect(used.maxX <= tc.size.width - tc.lineFragmentPadding + 0.5 && used.minX >= -0.5)
            #expect(abs(used.maxX - (tc.size.width - tc.lineFragmentPadding)) < 0.5, "line \(lines) is flush right")
            _ = rect
            lines += 1; i = max(NSMaxRange(r), i + 1)
        }
        #expect(lines > 2)
    }
}
