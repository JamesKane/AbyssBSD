// SPDX-License-Identifier: BSD-2-Clause
//
// The text system's line layout (PHASE5 T1): one paragraph of attributed text
// in, lines of positioned pieces out. `NSLayoutManager` keeps the paragraphs
// and answers questions about them; nothing here knows about windows.
//
// What it does: splits the paragraph into segments at the places a line may
// break (UAX #14, `OtoTextModel.LineBreaker`), at attribute-run edges and
// around tabs and line separators; shapes each with its run's font; fills
// lines greedily, hanging trailing spaces past the edge; and, for a word
// wider than a line, breaks it between characters. Paragraph style supplies
// indents, alignment, line height and spacing, and tab stops.
//
// Positions are UTF-16 offsets (AppKit's ranges), relative to the paragraph
// inside the paragraph's records. Left out and recorded: bidirectional text
// (laid out left to right, as OtoText does), justification (lines are
// left-aligned), right, centre and decimal tab stops (they act as left ones),
// truncation (it clips), text on a path or around exclusion paths.

@_spi(Otorongo) internal import OtoText
internal import OtoTextModel

struct RunStyle {
    var font: NSFont
    var color: NSColor
    var background: NSColor?
    var underline: Int
    var underlineColor: NSColor?
    var strike: Int
    var strikeColor: NSColor?
    var kern: CGFloat
    var baselineOffset: CGFloat
    var isLink: Bool

    /// The style at `index`. Read key by key: the dictionary Foundation hands
    /// back turns an `NSDate`-based value (every AppKit value) into a plain
    /// `Date`, while `attribute(_:at:effectiveRange:)` returns the object.
    init(storage s: NSAttributedString, at index: Int, defaultFont: NSFont) {
        func get(_ k: NSAttributedString.Key) -> Any? { s.length > index ? unsafe s.attribute(k, at: index, effectiveRange: nil) : nil }
        func number(_ k: NSAttributedString.Key) -> Double { (get(k) as? Double) ?? (get(k) as? Int).map(Double.init) ?? (get(k) as? NSNumber)?.doubleValue ?? 0 }
        font = (get(.font) as? NSFont) ?? defaultFont
        color = (get(.foregroundColor) as? NSColor) ?? .textColor
        background = get(.backgroundColor) as? NSColor
        underline = Int(number(.underlineStyle))
        underlineColor = get(.underlineColor) as? NSColor
        strike = Int(number(.strikethroughStyle))
        strikeColor = get(.strikethroughColor) as? NSColor
        kern = CGFloat(number(.kern))
        baselineOffset = CGFloat(number(.baselineOffset))
        let hasForeground = get(.foregroundColor) != nil, hasUnderline = get(.underlineStyle) != nil
        isLink = get(.link) != nil
        if isLink {
            if !hasForeground { color = NSColor(calibratedRed: 0.05, green: 0.2, blue: 0.85, alpha: 1) }
            if !hasUnderline { underline = 1 }
        }
    }
}

struct Piece {
    enum Kind { case text, tab, newline }
    var kind: Kind
    /// Within the paragraph.
    var range: NSRange
    /// In the text container's coordinates (the left edge).
    var x: CGFloat
    var width: CGFloat
    var run: ShapedRun?
    var style: RunStyle
    /// UTF-16 offsets (from the piece's start) of the character boundaries,
    /// and the x of each from the piece's left edge. One more of each than
    /// there are characters.
    var boundaryOffsets: [Int]
    var boundaryX: [CGFloat]

    /// The x (from the piece's left edge) of the boundary at `offset` from its start.
    func x(atOffset offset: Int) -> CGFloat {
        guard let i = boundaryOffsets.lastIndex(where: { $0 <= offset }) else { return 0 }
        if boundaryOffsets[i] == offset || i + 1 >= boundaryOffsets.count { return boundaryX[i] }
        // Inside a character (a surrogate pair's middle): the start of it.
        return boundaryX[i]
    }
}

struct Line {
    /// Within the paragraph; covers hanging spaces and a final newline.
    var range: NSRange
    /// From the paragraph's content top.
    var y: CGFloat
    /// With the paragraph style's line spacing.
    var height: CGFloat
    var contentHeight: CGFloat
    /// From the line's top.
    var baseline: CGFloat
    var usedX: CGFloat
    var usedWidth: CGFloat
    var pieces: [Piece]
}

struct Paragraph {
    /// Absolute.
    var range: NSRange
    var lines: [Line]
    var contentHeight: CGFloat
    var spacingBefore: CGFloat
    var spacingAfter: CGFloat
    /// Absolute top of the block (before the spacing before); set by the manager.
    var y: CGFloat = 0
    var isFirst = false
    var before: CGFloat { isFirst ? 0 : spacingBefore }
    var height: CGFloat { before + contentHeight + spacingAfter }
    var contentTop: CGFloat { y + before }
}

struct LayoutInput {
    var storage: NSTextStorage
    var text: [UInt16]
    var containerWidth: CGFloat
    var padding: CGFloat
    var defaultFont: NSFont
    var lineBreakMode: NSLineBreakMode
}

enum TextLayoutEngine {
    static let defaultTabInterval: CGFloat = 28

    /// Where paragraphs end: after "\n", "\r\n", "\r", U+2029 and U+0085.
    static func paragraphRanges(in text: [UInt16]) -> [NSRange] {
        var out: [NSRange] = []
        var start = 0, i = 0
        while i < text.count {
            let c = text[i]
            if c == 0x0D, i + 1 < text.count, text[i + 1] == 0x0A { i += 2; out.append(NSRange(location: start, length: i - start)); start = i }
            else if c == 0x0A || c == 0x0D || c == 0x2029 || c == 0x85 { i += 1; out.append(NSRange(location: start, length: i - start)); start = i }
            else { i += 1 }
        }
        // The text after the last terminator (empty, when the text ends in one).
        out.append(NSRange(location: start, length: text.count - start))
        return out
    }

    private static func isSeparator(_ c: UInt16) -> Bool {
        c == 0x0A || c == 0x0B || c == 0x0C || c == 0x0D || c == 0x2028 || c == 0x2029 || c == 0x85
    }

    private struct Segment {
        var kind: Piece.Kind
        var range: NSRange         // paragraph-relative
        var style: RunStyle
        var text: String
        var width: CGFloat = 0
        var trimmedWidth: CGFloat = 0
        var run: ShapedRun?
        var forcesBreak = false    // a line separator inside the paragraph
    }

    private static func shape(_ text: String, _ style: RunStyle) -> ShapedRun {
        Shaper.shape(text, size: style.font.pointSize, fonts: style.font.chain).tracked(style.kern)
    }

    private static func trailingSpaceCount(_ s: String) -> Int {
        var n = 0
        for u in s.utf16.reversed() { if u == 0x20 || u == 0xA0 || u == 0x3000 || (0x2000...0x200A).contains(u) { n += 1 } else { break } }
        return n
    }

    /// Lay out the paragraph at `range` (absolute) of `input.text`.
    static func layout(paragraph range: NSRange, in input: LayoutInput) -> Paragraph {
        let storage = input.storage
        let base = range.location
        let utf = Array(input.text[range.location..<(range.location + range.length)])
        let text = String(decoding: utf, as: UTF16.self)
        let n = utf.count

        // The paragraph style (of its first character; of the last one for an empty tail).
        let styleAt = min(base, max(0, storage.length - 1))
        let pstyle = (storage.length > 0 ? unsafe storage.attribute(.paragraphStyle, at: styleAt, effectiveRange: nil) as? NSParagraphStyle : nil)
            ?? NSParagraphStyle.default
        var paragraph = Paragraph(range: range, lines: [], contentHeight: 0,
                                  spacingBefore: pstyle.paragraphSpacingBefore, spacingAfter: pstyle.paragraphSpacing)

        // Runs.
        var runs: [(NSRange, RunStyle)] = []
        var at = 0
        while at < n {
            var eff = NSRange()
            _ = unsafe storage.attributes(at: base + at, effectiveRange: &eff)
            let end = min(n, eff.location + eff.length - base)
            runs.append((NSRange(location: at, length: end - at), RunStyle(storage: storage, at: base + at, defaultFont: input.defaultFont)))
            at = max(end, at + 1)
        }
        // An empty paragraph takes the style at its position (the end of the text, or its newline).
        let emptyStyle: RunStyle = {
            let i = max(0, min(storage.length - 1, base - (n == 0 ? 1 : 0)))
            return RunStyle(storage: storage, at: i, defaultFont: input.defaultFont)
        }()

        // Cut points.
        var cuts = Set<Int>([0])
        for (r, _) in runs { cuts.insert(r.location) }
        if input.lineBreakMode != .byCharWrapping { for b in text.lineBreakOpportunities() where b.offset < n { cuts.insert(b.offset) } }
        for (i, c) in utf.enumerated() {
            if c == 0x09 { cuts.insert(i); cuts.insert(i + 1) }
            if isSeparator(c) { cuts.insert(i); cuts.insert(i + 1) }
        }
        let cutList = cuts.filter { $0 < n }.sorted()

        func style(at i: Int) -> RunStyle { runs.first { NSLocationInRange(i, $0.0) }?.1 ?? emptyStyle }

        var segments: [Segment] = []
        for (k, s) in cutList.enumerated() {
            let e = k + 1 < cutList.count ? cutList[k + 1] : n
            let sub = String(decoding: utf[s..<e], as: UTF16.self)
            let st = style(at: s)
            var seg = Segment(kind: .text, range: NSRange(location: s, length: e - s), style: st, text: sub)
            if utf[s] == 0x09 { seg.kind = .tab }
            else if isSeparator(utf[s]) { seg.kind = .newline; seg.forcesBreak = !(utf[s] == 0x0A || utf[s] == 0x0D || utf[s] == 0x2029 || utf[s] == 0x85) }
            if seg.kind == .text {
                let run = shape(sub, st)
                seg.run = run; seg.width = run.width
                let hang = trailingSpaceCount(sub)
                if hang > 0 && hang < sub.utf16.count {
                    seg.trimmedWidth = shape(String(sub.dropLast(hang)), st).width
                } else if hang > 0 { seg.trimmedWidth = 0 } else { seg.trimmedWidth = run.width }
            }
            segments.append(seg)
        }

        // Lines.
        let padding = input.padding
        let content = max(1, input.containerWidth - 2 * padding)
        let wraps = input.lineBreakMode == .byWordWrapping || input.lineBreakMode == .byCharWrapping
        let right = pstyle.tailIndent > 0 ? pstyle.tailIndent : content + pstyle.tailIndent
        let tabInterval = pstyle.defaultTabInterval > 0 ? pstyle.defaultTabInterval : defaultTabInterval
        func nextTab(after x: CGFloat) -> CGFloat {
            if let t = pstyle.tabStops.first(where: { $0.location > x + 0.01 }) { return t.location }
            return (floor(x / tabInterval + 0.0001) + 1) * tabInterval
        }

        struct Pending { var seg: Segment; var width: CGFloat; var range: NSRange; var run: ShapedRun?; var hang: CGFloat }
        var lineIndex = 0
        var items: [Pending] = []
        var x = pstyle.firstLineHeadIndent
        var lineStartX = x
        var y: CGFloat = 0

        func finish(_ final: Bool) {
            // Metrics.
            var asc: CGFloat = 0, desc: CGFloat = 0, lead: CGFloat = 0
            let styles = items.isEmpty ? [emptyStyle] : items.map { $0.seg.style }
            for s in styles {
                asc = max(asc, s.font.ascender + max(0, s.baselineOffset))
                desc = max(desc, -s.font.descender + max(0, -s.baselineOffset))
                lead = max(lead, s.font.leading)
            }
            var h = asc + desc + lead
            if pstyle.lineHeightMultiple > 0 { h *= pstyle.lineHeightMultiple }
            if pstyle.minimumLineHeight > 0 { h = max(h, pstyle.minimumLineHeight) }
            if pstyle.maximumLineHeight > 0 { h = min(h, pstyle.maximumLineHeight) }
            let baseline = h - desc - lead / 2
            // Used width, less spaces hanging off the end.
            var end = lineStartX
            for it in items { end += it.width }
            let hang = items.last(where: { $0.seg.kind != .newline })?.hang ?? 0
            let used = max(0, end - lineStartX - hang)
            let free = max(0, right - lineStartX - used)
            let shift: CGFloat
            switch pstyle.alignment {
            case .right: shift = free
            case .center: shift = free / 2
            default: shift = 0
            }
            var px = padding + shift + lineStartX
            var pieces: [Piece] = []
            for it in items {
                var piece = Piece(kind: it.seg.kind, range: it.range, x: px, width: it.width, run: it.run, style: it.seg.style,
                                  boundaryOffsets: [], boundaryX: [])
                (piece.boundaryOffsets, piece.boundaryX) = boundaries(of: it.seg.kind, text: String(decoding: utf[it.range.location..<(it.range.location + it.range.length)], as: UTF16.self),
                                                                       run: it.run, width: it.width)
                pieces.append(piece)
                px += it.width
            }
            let first = items.first?.range.location ?? (final ? n : 0)
            let last = items.last.map { NSMaxRange($0.range) } ?? first
            paragraph.lines.append(Line(range: NSRange(location: first, length: last - first), y: y, height: h + pstyle.lineSpacing,
                                        contentHeight: h, baseline: baseline, usedX: padding + shift + lineStartX,
                                        usedWidth: used, pieces: pieces))
            y += h + pstyle.lineSpacing
            lineIndex += 1
            items = []
            x = pstyle.headIndent
            lineStartX = x
        }

        func place(_ seg: Segment, width: CGFloat, range: NSRange, run: ShapedRun?) {
            let hang = seg.kind == .text ? max(0, seg.width - seg.trimmedWidth) : 0
            items.append(Pending(seg: seg, width: width, range: range, run: run, hang: seg.kind == .text && range == seg.range ? hang : 0))
            x += width
        }

        for seg in segments {
            switch seg.kind {
            case .newline:
                place(seg, width: 0, range: seg.range, run: nil)
                if seg.forcesBreak { finish(false) }
            case .tab:
                let w = max(0, nextTab(after: x) - x)
                place(seg, width: w, range: seg.range, run: nil)
            case .text:
                if wraps && !items.isEmpty && x + seg.trimmedWidth > right + 0.001 { finish(false) }
                if x + seg.trimmedWidth <= right + 0.001 || !wraps {
                    place(seg, width: seg.width, range: seg.range, run: seg.run)
                } else {
                    // Wider than a line: by characters.
                    var chars: [(String, Int)] = []
                    for ch in seg.text { chars.append((String(ch), ch.utf16.count)) }
                    var offset = seg.range.location
                    for (c, len) in chars {
                        let run = shape(c, seg.style)
                        if x + run.width > right + 0.001 && !items.isEmpty { finish(false) }
                        var piece = seg
                        piece.text = c
                        piece.range = NSRange(location: offset, length: len)
                        place(piece, width: run.width, range: piece.range, run: run)
                        offset += len
                    }
                }
            }
        }
        finish(true)
        paragraph.contentHeight = y
        return paragraph
    }

    /// Character boundaries and their x within a piece.
    private static func boundaries(of kind: Piece.Kind, text: String, run: ShapedRun?, width: CGFloat) -> ([Int], [CGFloat]) {
        let len = text.utf16.count
        guard kind == .text, let run, !run.glyphs.isEmpty else { return ([0, len], [0, width]) }
        // Clusters in order of their UTF-8 offset, with the x each starts at.
        struct Group { var start: Int; var x: CGFloat; var width: CGFloat }
        var groups: [Group] = []
        var penX: CGFloat = 0
        for g in run.glyphs {
            if let l = groups.last, l.start == g.cluster { groups[groups.count - 1].width += g.advance.width }
            else { groups.append(Group(start: g.cluster, x: penX, width: g.advance.width)) }
            penX += g.advance.width
        }
        let total = text.utf8.count
        func x(atUTF8 b: Int) -> CGFloat {
            if b >= total { return run.width }
            guard let gi = groups.lastIndex(where: { $0.start <= b }) else { return 0 }
            let g = groups[gi]
            let nextStart = gi + 1 < groups.count ? groups[gi + 1].start : total
            if g.start == b || nextStart <= g.start { return g.x }
            return g.x + g.width * CGFloat(b - g.start) / CGFloat(nextStart - g.start)
        }
        var offs = [0], xs: [CGFloat] = [0]
        var u16 = 0, u8 = 0
        for ch in text {
            u16 += ch.utf16.count; u8 += ch.utf8.count
            offs.append(u16); xs.append(x(atUTF8: u8))
        }
        return (offs, xs)
    }
}
