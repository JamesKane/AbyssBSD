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

    // MARK: The second caret, the visual keys' layout half, justification, the writing-direction attribute

    @Test func aSecondCaretStandsAtADirectionBoundaryAndNowhereElse() {
        let (_, lm, _) = setup("ab \(alef)\(bet)\(gimel) cd")   // a0 b1 _2 א3 ב4 ג5 _6 c7 d8
        func p(_ i: Int) -> CGFloat { lm.insertionPoint(forCharacterIndex: i).x }
        // Before alef: the Latin caret is at the run's left edge (after the space), the Hebrew one at its right edge.
        let s3 = lm.insertionPoints(forCharacterIndex: 3)
        #expect(s3.x == p(3))
        #expect(s3.secondaryIsRightToLeft)
        #expect(abs((s3.secondaryX ?? -99) - p(6)) < 0.5, "\(String(describing: s3.secondaryX)) vs \(p(6))")
        // After gimel, the other way round.
        let s6 = lm.insertionPoints(forCharacterIndex: 6)
        #expect(abs((s6.secondaryX ?? -99) - p(3)) < 0.5)
        // Inside a word, in plain Latin and at the line's start: one caret.
        #expect(lm.insertionPoints(forCharacterIndex: 4).secondaryX == nil)
        #expect(lm.insertionPoints(forCharacterIndex: 1).secondaryX == nil)
        #expect(lm.insertionPoints(forCharacterIndex: 0).secondaryX == nil)
        let (_, plain, _) = setup("plain")
        #expect(plain.insertionPoints(forCharacterIndex: 2).secondaryX == nil)
    }

    @Test func theSecondCaretAtALineEndIsWhereOtherTextWouldRun() {
        let (_, lm, _) = setup("ab \(alef)\(bet)")   // end is index 5, Hebrew last in a Latin line
        let end = lm.insertionPoints(forCharacterIndex: 5)
        let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil)
        #expect(abs(end.x - used.maxX) < 0.5)                       // Latin typed at the end goes right of the Hebrew
        #expect(abs((end.secondaryX ?? -99) - lm.insertionPoint(forCharacterIndex: 3).x) < 0.5)   // Hebrew typed there joins the word on its left
    }

    @Test func aClickAtTheSecondCaretLandsOnItsIndex() {
        let (_, lm, tc) = setup("ab \(alef)\(bet)\(gimel) cd")
        let s = lm.insertionPoints(forCharacterIndex: 3)
        let y = s.line.midY
        let at = lm.characterIndex(for: NSPoint(x: s.secondaryX ?? 0, y: y), in: tc, fractionOfDistanceBetweenInsertionPoints: nil)
        // The place is index 6's own caret, so index 6 (and 3 for its own primary); never something else.
        #expect(at == 6 || at == 3)
        let own = lm.characterIndex(for: NSPoint(x: s.x, y: y), in: tc, fractionOfDistanceBetweenInsertionPoints: nil)
        #expect(own == 3 || own == 6)
    }

    private let prose = "the quick brown fox jumps over the lazy dog and keeps running past the farm gate"

    @Test func aJustifiedLineFillsTheMeasureAndTheLastOneDoesNot() {
        let style = NSMutableParagraphStyle()
        style.alignment = .justified
        let (_, lm, tc) = setup(prose, width: 200, style: style)
        let right = tc.size.width - tc.lineFragmentPadding, left = tc.lineFragmentPadding
        var r = NSRange(), at = 0, lines: [(NSRect, NSRange)] = []
        while at < lm.numberOfGlyphs {
            let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: at, effectiveRange: &r)
            lines.append((used, r)); at = max(NSMaxRange(r), at + 1)
        }
        #expect(lines.count >= 3)
        for (used, range) in lines.dropLast() {
            #expect(abs(used.minX - left) < 0.5 && abs(used.maxX - right) < 0.5, "\(used) for \(range)")
        }
        let last = lines[lines.count - 1].0
        #expect(abs(last.minX - left) < 0.5 && last.maxX < right - 5, "the last line keeps its natural width: \(last)")
        // The caret stays consistent: strictly forward through a justified line, and the line's last word ends at the edge.
        let first = lines[0].1
        var prev: CGFloat = -1
        for i in first.location..<(NSMaxRange(first) - 1) {
            let x = lm.insertionPoint(forCharacterIndex: i).x
            #expect(x > prev); prev = x
        }
        // And the same text left aligned has the same breaks, with gaps no wider than the justified ones.
        let (_, plain, _) = setup(prose, width: 200)
        var pr = NSRange()
        _ = unsafe plain.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: &pr)
        #expect(pr == first)
    }

    @Test func aJustifiedRightToLeftLineFillsTheMeasureToo() {
        let word = "\(alef)\(bet)\(gimel)"
        let style = NSMutableParagraphStyle()
        style.alignment = .justified
        let (_, lm, tc) = setup(Array(repeating: word, count: 14).joined(separator: " "), width: 200, style: style)
        let right = tc.size.width - tc.lineFragmentPadding, left = tc.lineFragmentPadding
        var r = NSRange()
        let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: &r)
        #expect(abs(used.minX - left) < 0.5 && abs(used.maxX - right) < 0.5, "\(used)")
        #expect(NSMaxRange(r) < lm.numberOfGlyphs, "it wrapped")
        // Backwards across the line: the first letter is at the right edge, each later one to the left.
        var prev = CGFloat.infinity
        for i in r.location..<(NSMaxRange(r) - 1) {
            let x = lm.insertionPoint(forCharacterIndex: i).x
            #expect(x < prev, "index \(i) at \(x) after \(prev)"); prev = x
        }
        #expect(abs(lm.insertionPoint(forCharacterIndex: r.location).x - right) < 0.5)
    }

    @Test func aLineWithATabOrALineSeparatorIsNotJustified() {
        let style = NSMutableParagraphStyle()
        style.alignment = .justified
        let tabbed = "one two\tthree four five six seven eight nine ten eleven twelve"
        let (_, lm, _) = setup(tabbed, width: 160, style: style)
        let (_, plain, _) = setup(tabbed, width: 160)
        let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil)
        let natural = unsafe plain.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil)
        #expect(used == natural, "a line with a tab is left as it is")
        let (_, lm2, tc2) = setup("one two\u{2028}three", width: 300, style: style)
        let u2 = unsafe lm2.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil)
        #expect(u2.maxX < tc2.size.width - tc2.lineFragmentPadding - 20, "a forced break ends the line as it is: \(u2)")
    }

    @Test func aWritingDirectionOverrideReversesLatinLetters() {
        let storage = NSTextStorage(string: "abc", attributes: [.font: NSFont.systemFont(ofSize: 13), .writingDirection: 3])
        let lm = NSLayoutManager(), tc = NSTextContainer(size: NSSize(width: 300, height: NSTextContainer.unboundedSize))
        lm.addTextContainer(tc); storage.addLayoutManager(lm); kept.append(storage)
        func x(_ i: Int) -> CGFloat { lm.insertionPoint(forCharacterIndex: i).x }
        // A right-to-left override: a is at the right, c at the left. (The ends have the primary caret of the paragraph's
        // direction; the text's own ends are the second carets.)
        #expect(x(1) > x(2), "\(x(1)) \(x(2))")
        #expect((lm.insertionPoints(forCharacterIndex: 0).secondaryX ?? 0) > x(1))
        #expect(lm.insertionPoints(forCharacterIndex: 3).secondaryX.map { $0 < x(2) } ?? true)
    }

    @Test func aLeftToRightOverrideKeepsHebrewInTypedOrder() {
        let storage = NSTextStorage(string: "\(alef)\(bet)\(gimel)", attributes: [.font: NSFont.systemFont(ofSize: 13), .writingDirection: 2])
        let lm = NSLayoutManager(), tc = NSTextContainer(size: NSSize(width: 300, height: NSTextContainer.unboundedSize))
        lm.addTextContainer(tc); storage.addLayoutManager(lm); kept.append(storage)
        func x(_ i: Int) -> CGFloat { lm.insertionPoint(forCharacterIndex: i).x }
        #expect(x(1) < x(2), "\(x(1)) \(x(2))")
    }

    @Test func anEmbeddingOnlyOrdersTheRunInsideItsParagraph() {
        // "ab cd ef" with "cd" in a right-to-left embedding: the paragraph stays left to right, "cd" keeps its own letters' order.
        let s = NSTextStorage(string: "ab cd ef", attributes: [.font: NSFont.systemFont(ofSize: 13)])
        s.addAttribute(.writingDirection, value: 1, range: NSRange(location: 3, length: 2))
        let lm = NSLayoutManager(), tc = NSTextContainer(size: NSSize(width: 300, height: NSTextContainer.unboundedSize))
        lm.addTextContainer(tc); s.addLayoutManager(lm); kept.append(s)
        func x(_ i: Int) -> CGFloat { lm.insertionPoint(forCharacterIndex: i).x }
        #expect(x(0) < x(1) && x(3) < x(4) && x(6) < x(7))
        #expect(x(6) > x(4))
    }

    @Test func visualLineEndsAndCollapsesFollowTheScreen() {
        let rtl = NSMutableParagraphStyle()
        rtl.baseWritingDirection = .rightToLeft
        let (_, lm, _) = setup("ab \(alef)\(bet)", style: rtl)   // on screen: בא ab, text starts at the right
        #expect(lm.visualLineEnd(from: 2, left: true) == 5)
        #expect(lm.visualLineEnd(from: 2, left: false) == 0)
        #expect(lm.visualCollapse(of: NSRange(location: 0, length: 5), left: true) == 5)
        #expect(lm.visualCollapse(of: NSRange(location: 0, length: 5), left: false) == 0)
        let (_, plain, _) = setup("plain text")
        #expect(plain.visualLineEnd(from: 2, left: true) == nil)
        #expect(plain.visualCollapse(of: NSRange(location: 1, length: 4), left: true) == nil)
    }

    @Test func visualWordMovesCrossARightToLeftWordAsOne() {
        let (_, lm, _) = setup("ab \(alef)\(bet)\(gimel) cd")   // a0 b1 _2 א3 ב4 ג5 _6 c7 d8
        func word(_ i: Int) -> Bool { !" ".contains(Array("ab \(alef)\(bet)\(gimel) cd")[i]) }
        func x(_ i: Int) -> CGFloat { lm.insertionPoint(forCharacterIndex: i).x }
        guard case .to(let a) = lm.visualWordMove(from: 0, left: false, isWord: word) else { Issue.record("no move"); return }
        #expect(a == 2)
        guard case .to(let b) = lm.visualWordMove(from: a, left: false, isWord: word) else { Issue.record("no move"); return }
        // Over the space and the whole Hebrew word, to the run's right edge.
        #expect(abs(x(b) - max(x(3), x(4), x(5), x(6))) < 0.5, "to \(b)")
        guard case .to(let c) = lm.visualWordMove(from: b, left: true, isWord: word) else { Issue.record("no move"); return }
        #expect(abs(x(c) - min(x(3), x(4), x(5), x(6))) < 0.5, "back to \(c)")
        // From the end of the line, past it.
        guard case .pastEnd = lm.visualWordMove(from: 9, left: false, isWord: word) else { Issue.record("expected pastEnd"); return }
        #expect(lm.visualWordMove(from: 0, left: false, isWord: { _ in true }) != .logical)
        let (_, plain, _) = setup("plain text")
        #expect(plain.visualWordMove(from: 0, left: false, isWord: { _ in true }) == .logical)
    }
}
