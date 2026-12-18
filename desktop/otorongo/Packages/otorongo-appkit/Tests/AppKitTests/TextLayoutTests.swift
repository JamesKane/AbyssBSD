// SPDX-License-Identifier: BSD-2-Clause
//
// NSLayoutManager: lines, wrapping, positions, hit testing and incremental
// layout. The fonts are the theme's, so absolute widths are not asserted:
// each test compares with something measured in the same test.

import Testing
@testable @_spi(Otorongo) import AppKit

/// A layout manager keeps its storage only weakly, so a test's storages are held here.
@MainActor private var kept: [NSTextStorage] = []

@MainActor
private func setup(_ text: String, width: CGFloat = 200, font: NSFont = .systemFont(ofSize: 13),
                   attributes: [NSAttributedString.Key: Any] = [:]) -> (NSTextStorage, NSLayoutManager, NSTextContainer) {
    var a = attributes
    if a[.font] == nil { a[.font] = font }
    let storage = NSTextStorage(string: text, attributes: a)
    let lm = NSLayoutManager()
    let tc = NSTextContainer(size: NSSize(width: width, height: NSTextContainer.unboundedSize))
    lm.addTextContainer(tc)
    storage.addLayoutManager(lm)
    kept.append(storage)
    return (storage, lm, tc)
}

@MainActor private func lineRanges(_ lm: NSLayoutManager) -> [NSRange] {
    var out: [NSRange] = []
    var i = 0
    let n = lm.numberOfGlyphs
    while i < n {
        var r = NSRange()
        _ = unsafe lm.lineFragmentRect(forGlyphAt: i, effectiveRange: &r)
        out.append(r)
        i = max(NSMaxRange(r), i + 1)
    }
    return out
}

@MainActor @Suite struct TextLayoutTests {
    @Test func oneShortLineIsOneFragmentAsWideAsItsText() {
        let (_, lm, tc) = setup("Hello")
        let f = NSFont.systemFont(ofSize: 13)
        let w = TextLine("Hello", font: f).width
        var r = NSRange()
        let rect = unsafe lm.lineFragmentRect(forGlyphAt: 0, effectiveRange: &r)
        #expect(r == NSRange(location: 0, length: 5))
        let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil)
        #expect(abs(used.width - w) < 0.5, "used \(used.width), shaped \(w)")
        #expect(used.minX == tc.lineFragmentPadding)
        #expect(rect.height >= f.ascender - f.descender && rect.height < 2 * f.pointSize + 4)
        #expect(rect.width == 200)
    }

    @Test func aLongTextWrapsAtSpacesAndCoversEveryCharacter() {
        let text = "The quick brown fox jumps over the lazy dog and keeps running far away"
        let (_, lm, tc) = setup(text, width: 120)
        let lines = lineRanges(lm)
        #expect(lines.count > 2)
        #expect(lines.first?.location == 0)
        for (a, b) in zip(lines, lines.dropFirst()) { #expect(NSMaxRange(a) == b.location, "no gaps or overlaps") }
        #expect(NSMaxRange(lines.last!) == text.utf16.count)
        let ns = text as NSString
        for l in lines.dropLast() {
            #expect(ns.character(at: NSMaxRange(l) - 1) == 0x20, "a line ends after its space: \(ns.substring(with: l))")
        }
        for l in lines {
            let used = unsafe lm.lineFragmentUsedRect(forGlyphAt: l.location, effectiveRange: nil)
            #expect(used.maxX <= 120 - tc.lineFragmentPadding + 0.5, "line \(l) used up to \(used.maxX)")
        }
    }

    @Test func aWordWiderThanTheLineBreaksBetweenCharacters() {
        let (_, lm, _) = setup("Supercalifragilisticexpialidocious", width: 80)
        let lines = lineRanges(lm)
        #expect(lines.count >= 3)
        #expect(lines.reduce(0) { $0 + $1.length } == 34)
    }

    @Test func newlinesStartParagraphsAndATrailingOneMakesAnExtraLine() {
        let (_, lm, tc) = setup("one\ntwo\n")
        let lines = lineRanges(lm)
        #expect(lines == [NSRange(location: 0, length: 4), NSRange(location: 4, length: 4)])
        let extra = lm.extraLineFragmentRect
        let second = unsafe lm.lineFragmentRect(forGlyphAt: 4, effectiveRange: nil)
        #expect(extra != .zero && abs(extra.minY - second.maxY) < 0.01)
        #expect(lm.extraLineFragmentTextContainer === tc)
        #expect(lm.usedRect(for: tc).height >= extra.maxY - 0.01)
    }

    @Test func anEmptyTextHasAnExtraLineTheHeightOfTheFont() {
        let (_, lm, _) = setup("")
        #expect(lm.extraLineFragmentRect.height > 10)
        #expect(lm.numberOfGlyphs == 0)
    }

    @Test func insertionPointsAdvanceWithTheIndexAndMatchShapedWidths() {
        let text = "Hello there"
        let (_, lm, tc) = setup(text)
        let f = NSFont.systemFont(ofSize: 13)
        var last: CGFloat = -1
        for i in 0...text.utf16.count {
            let x = lm.insertionPoint(forCharacterIndex: i).x
            #expect(x > last || i == 0, "x grows: \(i) \(x)")
            last = x
        }
        let x5 = lm.insertionPoint(forCharacterIndex: 5).x - tc.lineFragmentPadding
        #expect(abs(x5 - TextLine("Hello", font: f).width) < 0.5)
    }

    @Test func clickingFindsTheNearestBoundary() {
        let (_, lm, tc) = setup("Hello there")
        let line = lm.insertionPoint(forCharacterIndex: 0).line
        for i in [0, 3, 7, 11] {
            let x = lm.insertionPoint(forCharacterIndex: i).x
            #expect(lm.glyphIndex(for: NSPoint(x: x + 0.3, y: line.midY), in: tc) == i)
            #expect(lm.glyphIndex(for: NSPoint(x: x - 0.3, y: line.midY), in: tc) == i)
        }
        #expect(lm.glyphIndex(for: NSPoint(x: 1000, y: line.midY), in: tc) == 11, "past the end of the text")
        #expect(lm.glyphIndex(for: NSPoint(x: -5, y: line.midY), in: tc) == 0)
        #expect(lm.glyphIndex(for: NSPoint(x: 10, y: 5000), in: tc) >= 0, "below the text is the last line")
    }

    @Test func aClickPastALineEndingInNewlineStaysBeforeTheNewline() {
        let (_, lm, tc) = setup("ab\ncd")
        let line = lm.insertionPoint(forCharacterIndex: 0).line
        #expect(lm.glyphIndex(for: NSPoint(x: 150, y: line.midY), in: tc) == 2)
    }

    @Test func aClickPastAWrappedLineStaysOnIt() {
        let (_, lm, tc) = setup("aaaa bbbb cccc dddd eeee ffff", width: 70)
        let first = lineRanges(lm)[0]
        let line = lm.insertionPoint(forCharacterIndex: 0).line
        let i = lm.glyphIndex(for: NSPoint(x: 69, y: line.midY), in: tc)
        #expect(i < NSMaxRange(first) && i >= first.location, "stays on its line: \(i) in \(first)")
    }

    @Test func alignmentMovesALine() {
        func usedX(_ a: NSTextAlignment) -> CGFloat {
            let p = NSMutableParagraphStyle(); p.alignment = a
            let (_, lm, _) = setup("Hi", width: 200, attributes: [.paragraphStyle: p])
            return unsafe lm.lineFragmentUsedRect(forGlyphAt: 0, effectiveRange: nil).minX
        }
        let l = usedX(.left), c = usedX(.center), r = usedX(.right)
        #expect(l < c && c < r)
        #expect(abs((c - l) * 2 - (r - l)) < 1)
    }

    @Test func indentsAndTabsMoveText() {
        let p = NSMutableParagraphStyle(); p.firstLineHeadIndent = 20; p.headIndent = 10
        let (_, lm, _) = setup("aaaa bbbb cccc dddd eeee ffff", width: 90, attributes: [.paragraphStyle: p])
        let lines = lineRanges(lm)
        let first = unsafe lm.lineFragmentUsedRect(forGlyphAt: lines[0].location, effectiveRange: nil).minX
        let second = unsafe lm.lineFragmentUsedRect(forGlyphAt: lines[1].location, effectiveRange: nil).minX
        #expect(abs(first - second - 10) < 0.01, "first line indented 10 more: \(first) \(second)")

        let (_, lm2, tc) = setup("a\tb")
        let xb = lm2.insertionPoint(forCharacterIndex: 2).x - tc.lineFragmentPadding
        #expect(abs(xb - 28) < 0.01, "a tab goes to the next 28-point stop: \(xb)")
    }

    @Test func lineHeightFollowsTheTallestFontOnTheLine() {
        let (s, lm, _) = setup("small BIG small")
        let small = unsafe lm.lineFragmentRect(forGlyphAt: 0, effectiveRange: nil).height
        s.addAttribute(.font, value: NSFont.systemFont(ofSize: 30), range: NSRange(location: 6, length: 3))
        let big = unsafe lm.lineFragmentRect(forGlyphAt: 0, effectiveRange: nil).height
        #expect(big > small + 10, "\(small) → \(big)")
        // and a bold run is wider than the same text plain
        let plain = lm.insertionPoint(forCharacterIndex: 5).x
        s.addAttribute(.font, value: NSFont.boldSystemFont(ofSize: 13), range: NSRange(location: 0, length: 5))
        #expect(lm.insertionPoint(forCharacterIndex: 5).x > plain)
    }

    @Test func aSelectionAcrossTwoLinesGivesTwoRects() {
        let (_, lm, tc) = setup("aaaa bbbb cccc dddd eeee ffff", width: 70)
        let lines = lineRanges(lm)
        var rects: [NSRect] = []
        lm.enumerateEnclosingRects(forGlyphRange: NSRange(location: 2, length: lines[1].location + 3 - 2)) { rects.append($0) }
        #expect(rects.count == 2)
        #expect(rects[0].minY < rects[1].minY)
        #expect(lm.boundingRect(forGlyphRange: NSRange(location: 0, length: 5), in: tc).width > 10)
    }

    @Test func upAndDownKeepTheirColumn() {
        let (_, lm, _) = setup("aaaa bbbb cccc dddd eeee ffff", width: 70)
        let x = lm.insertionPoint(forCharacterIndex: 2).x
        let down = lm.characterIndex(from: 2, lines: 1, x: x)
        #expect(down != nil && down! > lineRanges(lm)[0].length - 1)
        #expect(lm.characterIndex(from: down!, lines: -1, x: x) == 2)
        #expect(lm.characterIndex(from: 0, lines: -1, x: 0) == nil, "nothing above the first line")
    }

    // MARK: Incremental layout equals a fresh one

    private func snapshot(_ lm: NSLayoutManager) -> [String] {
        (0...lm.numberOfGlyphs).map { i in
            let p = lm.insertionPoint(forCharacterIndex: i)
            return "\(i): x=\(String(format: "%.2f", p.x)) y=\(String(format: "%.2f", p.line.minY)) h=\(String(format: "%.2f", p.line.height))"
        }
    }

    @Test func editsGiveTheSameLayoutAsLayingTheResultOutFresh() {
        let (s, lm, tc) = setup("first paragraph here\nsecond one is a good deal longer than the first\n\nfourth", width: 110)
        _ = lm.usedRect(for: tc)
        let edits: [(NSRange, String)] = [
            (NSRange(location: 3, length: 0), "XYZ"),
            (NSRange(location: 25, length: 6), ""),
            (NSRange(location: 20, length: 1), "\n\n"),           // makes a paragraph
            (NSRange(location: 22, length: 1), ""),               // joins paragraphs
            (NSRange(location: s.length, length: 0), " end\n"),   // at the very end, with a final newline
            (NSRange(location: 0, length: 0), "\n"),              // at the very start
            (NSRange(location: 10, length: 40), "short"),
        ]
        for (want, t) in edits {
            let loc = min(want.location, s.length)
            let r = NSRange(location: loc, length: min(want.length, s.length - loc))
            s.replaceCharacters(in: r, with: t)
            let (s2, lm2, tc2) = setup(s.string, width: 110)
            _ = lm2.usedRect(for: tc2); _ = s2
            #expect(snapshot(lm) == snapshot(lm2), "after replacing \(r) with \(t.debugDescription)")
        }
        // an attribute-only change
        s.addAttribute(.font, value: NSFont.systemFont(ofSize: 24), range: NSRange(location: 2, length: 4))
        let (s3, lm3, tc3) = setup(s.string, width: 110)
        s3.addAttribute(.font, value: NSFont.systemFont(ofSize: 24), range: NSRange(location: 2, length: 4))
        _ = lm3.usedRect(for: tc3)
        #expect(snapshot(lm) == snapshot(lm3))
    }

    @Test func aChangeOfWidthRelaysTheText() {
        let (_, lm, tc) = setup("aaaa bbbb cccc dddd eeee ffff", width: 400)
        #expect(lineRanges(lm).count == 1)
        tc.size = NSSize(width: 70, height: NSTextContainer.unboundedSize)
        #expect(lineRanges(lm).count > 2)
    }

    @Test func aBigDocumentLaysOutAndEditsQuickly() {
        let text = String(repeating: "A line of text that is long enough to wrap in a narrow container.\n", count: 800)
        let t0 = ContinuousClock.now
        let (s, lm, tc) = setup(text, width: 200)
        _ = lm.usedRect(for: tc)
        let t1 = ContinuousClock.now
        for i in 0..<20 { s.replaceCharacters(in: NSRange(location: 100 + i, length: 0), with: "x"); _ = lm.usedRect(for: tc) }
        let t2 = ContinuousClock.now
        #expect(t1 - t0 < .milliseconds(900), "initial layout \(t1 - t0)")
        #expect((t2 - t1) / 20 < .milliseconds(30), "an edit takes \((t2 - t1) / 20)")
    }
}
