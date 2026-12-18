// SPDX-License-Identifier: BSD-2-Clause
//
// The Unicode Bidirectional Algorithm (UAX #9), written from the public
// specification (https://www.unicode.org/reports/tr9/) and checked against
// Unicode's own BidiTest.txt and BidiCharacterTest.txt. No other
// implementation was read. The property data is generated from the Unicode
// Character Database (BidiData.swift).
//
// What is here: paragraph level (P2, P3), explicit levels and isolates
// (X1–X10), weak types (W1–W7), paired brackets (N0), neutrals (N1, N2),
// implicit levels (I1, I2), the line rules L1 and L2, and the mirroring
// lookup of L4. Characters removed by X9 (embedding controls and BN) are
// given the level of the character before them in the public API, as the
// specification's section on retaining them suggests; the conformance core
// reports them as -1.
//
// Not here: L3 (combining marks after reversal; shaping handles those) and
// rendering of mirrored glyphs (HarfBuzz mirrors in right-to-left runs, so a
// caller must not substitute them as well).
//
// The answers are per UTF-16 unit, because that is what AppKit's ranges
// count in; the two halves of a surrogate pair share a value.

public enum BidiClass: UInt8, Sendable {
    // The order is BidiData's; do not change one without the other.
    case l, r, al, en, es, et, an, cs, nsm, bn, b, s, ws, on, lre, lro, rle, rlo, pdf, lri, rli, fsi, pdi
}

public enum BidiDirection: Sendable, Equatable {
    case leftToRight, rightToLeft
    /// P2 and P3: the first strong character decides; left to right if none.
    case automatic
}

/// A maximal part of a line at one level, in visual order from left to right.
public struct BidiRun: Equatable, Sendable {
    /// UTF-16 offsets within the text the paragraph was made from.
    public var range: Range<Int>
    public var level: UInt8
    public var isRightToLeft: Bool { level & 1 == 1 }
    public init(range: Range<Int>, level: UInt8) { self.range = range; self.level = level }
}

public enum Bidi {
    public static func bidiClass(of scalar: Unicode.Scalar) -> BidiClass {
        let runs = BidiData.classRuns, v = scalar.value
        var lo = 0, hi = runs.count - 1
        while lo < hi {
            let mid = (lo + hi + 1) / 2
            if runs[mid] >> 8 <= v { lo = mid } else { hi = mid - 1 }
        }
        return BidiClass(rawValue: UInt8(truncatingIfNeeded: runs[lo])) ?? .l
    }

    /// The scalar whose glyph mirrors `scalar`'s (L4), if it has one.
    public static func mirror(of scalar: Unicode.Scalar) -> Unicode.Scalar? {
        let t = BidiData.mirrors, v = scalar.value
        var lo = 0, hi = t.count / 2 - 1
        while lo <= hi {
            let mid = (lo + hi) / 2, k = t[mid * 2]
            if k == v { return Unicode.Scalar(t[mid * 2 + 1]) }
            if k < v { lo = mid + 1 } else { hi = mid - 1 }
        }
        return nil
    }

    /// Bracket identity for N0: the open or close key, which is the closing
    /// bracket's code point with U+2329/232A taken as U+3008/3009 (their
    /// canonical equivalents).
    static func bracket(of v: UInt32) -> BracketInfo? {
        let t = BidiData.brackets
        var lo = 0, hi = t.count / 3 - 1
        while lo <= hi {
            let mid = (lo + hi) / 2, k = t[mid * 3]
            if k == v {
                let open = t[mid * 3 + 2] == 1
                return BracketInfo(key: canonicalBracket(open ? t[mid * 3 + 1] : v), isOpen: open)
            }
            if k < v { lo = mid + 1 } else { hi = mid - 1 }
        }
        return nil
    }
    private static func canonicalBracket(_ v: UInt32) -> UInt32 {
        v == 0x2329 ? 0x3008 : v == 0x232A ? 0x3009 : v
    }

    /// Whether `text` could resolve to anything but level 0 in a left-to-right
    /// paragraph: any right-to-left or Arabic letter or number, or a bidi
    /// control. A cheap test on the code units, for skipping the algorithm.
    public static func mayNeedBidi(_ text: [UInt16]) -> Bool {
        for u in text {
            switch u {
            case 0x0590...0x08FF, 0x200E...0x200F, 0x202A...0x202E, 0x2066...0x2069, 0xD800...0xDFFF, 0xFB1D...0xFDFF, 0xFE70...0xFEFF:
                return true
            default: continue
            }
        }
        return false
    }

    /// L2 over levels where `nil`-like -1 marks removed characters: the
    /// indices of the kept characters in visual order, left to right.
    public static func visualOrder(ofLevels levels: [Int8]) -> [Int] {
        var idx = levels.indices.filter { levels[$0] >= 0 }
        let lv = idx.map { levels[$0] }
        reorder(&idx, levels: lv)
        return idx
    }

    /// Reverses, from the highest level down to the lowest odd one, each
    /// contiguous sequence at that level or higher (L2).
    static func reorder<T>(_ items: inout [T], levels: [Int8]) {
        guard let hi = levels.max(), let lowestOdd = levels.filter({ $0 & 1 == 1 }).min() else { return }
        var level = hi
        while level >= lowestOdd {
            var i = 0
            while i < items.count {
                if levels[i] >= level {
                    var j = i
                    while j < items.count, levels[j] >= level { j += 1 }
                    items[i..<j].reverse()
                    i = j
                } else { i += 1 }
            }
            level -= 1
        }
    }
}

struct BracketInfo { var key: UInt32; var isOpen: Bool }

/// One paragraph resolved: its levels, and the per-line rules on request.
public struct BidiParagraph: Sendable {
    /// Of the first paragraph (text with a paragraph separator in the middle
    /// is resolved as several, each by its own rule).
    public let paragraphLevel: UInt8
    /// One per UTF-16 unit, before the line rules.
    public let levels: [UInt8]
    private let kinds: [BidiClass]
    private let paragraphLevels: [UInt8]

    public var isRightToLeft: Bool { paragraphLevel & 1 == 1 }
    /// Whether anything is at a level other than the paragraph's, or the
    /// paragraph is right to left: whether layout has any reordering to do.
    public var isMixed: Bool { isRightToLeft || levels.contains { $0 != paragraphLevel } }

    /// From classes alone, one element a unit: what BidiTest.txt supplies.
    init(classes: [BidiClass], brackets: [BracketInfo?], direction: BidiDirection) {
        let r = Self.resolve(classes: classes, brackets: brackets, direction: direction)
        paragraphLevel = r.first; levels = r.levels; kinds = classes; paragraphLevels = r.paras
    }

    /// Paragraph by paragraph (a separator ends one): the levels, with the
    /// removed characters given the level before them, and each element's
    /// paragraph level.
    private static func resolve(classes: [BidiClass], brackets: [BracketInfo?], direction: BidiDirection)
        -> (first: UInt8, levels: [UInt8], paras: [UInt8]) {
        var levels = [UInt8](repeating: 0, count: classes.count), paras = levels
        var first: UInt8?
        var from = 0
        while from < classes.count {
            var to = from
            while to < classes.count { let c = classes[to]; to += 1; if c == .b { break } }
            let r = BidiCore.resolve(classes: Array(classes[from..<to]), brackets: Array(brackets[from..<to]), direction: direction)
            if first == nil { first = r.paragraphLevel }
            var prev = r.paragraphLevel
            for k in from..<to {
                let l = r.levels[k - from]
                levels[k] = l >= 0 ? UInt8(l) : prev
                prev = levels[k]
                paras[k] = r.paragraphLevel
            }
            from = to
        }
        if classes.isEmpty { first = BidiCore.resolve(classes: [], brackets: [], direction: direction).paragraphLevel }
        return (first ?? 0, levels, paras)
    }

    public init(utf16 text: [UInt16], direction: BidiDirection = .automatic) {
        // Scalars, remembering where each starts.
        var scalars: [UInt32] = [], starts: [Int] = []
        var i = 0
        while i < text.count {
            starts.append(i)
            let u = text[i]
            if (0xD800..<0xDC00).contains(u), i + 1 < text.count, (0xDC00..<0xE000).contains(text[i + 1]) {
                scalars.append(0x10000 + (UInt32(u - 0xD800) << 10) + UInt32(text[i + 1] - 0xDC00)); i += 2
            } else { scalars.append(UInt32(u)); i += 1 }
        }
        let classes: [BidiClass] = scalars.map { Unicode.Scalar($0).map(Bidi.bidiClass(of:)) ?? .l }
        let brackets: [BracketInfo?] = scalars.enumerated().map { classes[$0.offset] == .on ? Bidi.bracket(of: $0.element) : nil }
        let r = Self.resolve(classes: classes, brackets: brackets, direction: direction)
        var lv = [UInt8](repeating: 0, count: text.count), ks = [BidiClass](repeating: .l, count: text.count), ps = lv
        for (k, s) in starts.enumerated() {
            let e = k + 1 < starts.count ? starts[k + 1] : text.count
            for u in s..<e { lv[u] = r.levels[k]; ks[u] = classes[k]; ps[u] = r.paras[k] }
        }
        paragraphLevel = r.first
        levels = lv; kinds = ks; paragraphLevels = ps
    }

    /// The levels of `range` as a line of its own (L1): separators, and
    /// white space and isolate controls before them or at the line's end, go
    /// back to the paragraph's level. Removed characters count as white space
    /// for this.
    public func lineLevels(in range: Range<Int>) -> [UInt8] {
        var out = Array(levels[range])
        var trailing = true
        var i = range.upperBound - 1
        while i >= range.lowerBound {
            switch kinds[i] {
            case .b, .s:
                out[i - range.lowerBound] = paragraphLevels[i]; trailing = true
            case .ws, .fsi, .lri, .rli, .pdi, .lre, .rle, .lro, .rlo, .pdf, .bn:
                if trailing { out[i - range.lowerBound] = paragraphLevels[i] }
            default: trailing = false
            }
            i -= 1
        }
        return out
    }

    /// The runs of `range` as one line, left to right on the screen (L1, L2).
    public func visualRuns(in range: Range<Int>) -> [BidiRun] {
        guard !range.isEmpty else { return [] }
        let lv = lineLevels(in: range)
        var runs: [BidiRun] = []
        var start = 0
        for k in 1...lv.count where k == lv.count || lv[k] != lv[start] {
            runs.append(BidiRun(range: (range.lowerBound + start)..<(range.lowerBound + k), level: lv[start]))
            start = k
        }
        var rs = runs
        Bidi.reorder(&rs, levels: runs.map { Int8($0.level) })
        return rs
    }
}

/// The algorithm proper, on classes. BidiTest.txt gives classes, so this is
/// what the conformance tests drive.
enum BidiCore {
    struct Result { var paragraphLevel: UInt8; var levels: [Int8] }

    private struct Status { var level: UInt8; var override: BidiClass?; var isolate: Bool }
    private static let maxDepth: UInt8 = 125

    static func resolve(classes orig: [BidiClass], brackets: [BracketInfo?], direction: BidiDirection) -> Result {
        let n = orig.count
        // BD9: matching isolate initiators and PDIs.
        var matchingPDI = [Int](repeating: -1, count: n), matchingInitiator = matchingPDI
        var open: [Int] = []
        for i in 0..<n {
            switch orig[i] {
            case .lri, .rli, .fsi: open.append(i)
            case .pdi: if let j = open.popLast() { matchingPDI[j] = i; matchingInitiator[i] = j }
            default: break
            }
        }
        // P2, P3: the first strong character, skipping isolates.
        func firstStrong(_ from: Int, _ to: Int) -> UInt8? {
            var i = from
            while i < to {
                switch orig[i] {
                case .l: return 0
                case .r, .al: return 1
                case .lri, .rli, .fsi: if matchingPDI[i] < 0 { return nil }; i = matchingPDI[i]
                default: break
                }
                i += 1
            }
            return nil
        }
        let para: UInt8 = switch direction {
        case .leftToRight: 0
        case .rightToLeft: 1
        case .automatic: firstStrong(0, n) ?? 0
        }

        // X1–X8.
        var cls = orig
        var xlevel = [Int8](repeating: 0, count: n)
        var stack = [Status(level: para, override: nil, isolate: false)]
        var overflowIsolate = 0, overflowEmbedding = 0, validIsolate = 0
        for i in 0..<n {
            let c = orig[i]
            switch c {
            case .rle, .lre, .rlo, .lro:
                xlevel[i] = -1
                let rtl = c == .rle || c == .rlo
                let next: UInt8 = rtl ? (stack[stack.count - 1].level + 1) | 1 : (stack[stack.count - 1].level + 2) & ~1
                if next <= maxDepth && overflowIsolate == 0 && overflowEmbedding == 0 {
                    stack.append(Status(level: next, override: c == .rlo ? .r : c == .lro ? .l : nil, isolate: false))
                } else if overflowIsolate == 0 { overflowEmbedding += 1 }
            case .rli, .lri, .fsi:
                let top = stack[stack.count - 1]
                xlevel[i] = Int8(top.level)
                if let o = top.override { cls[i] = o }
                var rtl = c == .rli
                if c == .fsi { rtl = firstStrong(i + 1, matchingPDI[i] >= 0 ? matchingPDI[i] : n) == 1 }
                let next: UInt8 = rtl ? (top.level + 1) | 1 : (top.level + 2) & ~1
                if next <= maxDepth && overflowIsolate == 0 && overflowEmbedding == 0 {
                    validIsolate += 1
                    stack.append(Status(level: next, override: nil, isolate: true))
                } else { overflowIsolate += 1 }
            case .pdi:
                if overflowIsolate > 0 { overflowIsolate -= 1 }
                else if validIsolate > 0 {
                    overflowEmbedding = 0
                    while !stack[stack.count - 1].isolate { stack.removeLast() }
                    stack.removeLast()
                    validIsolate -= 1
                }
                let top = stack[stack.count - 1]
                xlevel[i] = Int8(top.level)
                if let o = top.override { cls[i] = o }
            case .pdf:
                xlevel[i] = -1
                if overflowIsolate > 0 {}
                else if overflowEmbedding > 0 { overflowEmbedding -= 1 }
                else if !stack[stack.count - 1].isolate && stack.count >= 2 { stack.removeLast() }
            case .b:
                xlevel[i] = Int8(para)
                stack.removeSubrange(1...)
                overflowIsolate = 0; overflowEmbedding = 0; validIsolate = 0
            case .bn:
                xlevel[i] = -1
            default:
                let top = stack[stack.count - 1]
                xlevel[i] = Int8(top.level)
                if let o = top.override { cls[i] = o }
            }
        }

        // X9, X10: level runs of what is kept, joined into isolating run sequences.
        let kept = (0..<n).filter { xlevel[$0] >= 0 }
        var runs: [[Int]] = []
        for i in kept {
            if let last = runs.last?.last, xlevel[last] == xlevel[i] { runs[runs.count - 1].append(i) }
            else { runs.append([i]) }
        }
        var runOf = [Int](repeating: -1, count: n)
        for (r, run) in runs.enumerated() { for i in run { runOf[i] = r } }
        var continuation = [Bool](repeating: false, count: runs.count)
        var nextRun = [Int](repeating: -1, count: runs.count)
        for (r, run) in runs.enumerated() {
            guard let last = run.last else { continue }
            switch orig[last] {
            case .lri, .rli, .fsi:
                let p = matchingPDI[last]
                if p >= 0, runOf[p] >= 0, runs[runOf[p]].first == p { nextRun[r] = runOf[p]; continuation[runOf[p]] = true }
            default: break
            }
        }
        var position = [Int](repeating: 0, count: n)
        for (k, i) in kept.enumerated() { position[i] = k }
        var out = xlevel
        for r in runs.indices where !continuation[r] {
            var seq: [Int] = []
            var cur = r
            while cur >= 0 { seq += runs[cur]; cur = nextRun[cur] }
            let level = UInt8(xlevel[seq[0]])
            let before = position[seq[0]] > 0 ? UInt8(xlevel[kept[position[seq[0]] - 1]]) : para
            let lastIdx = seq[seq.count - 1]
            var after = para
            switch orig[lastIdx] {
            case .lri, .rli, .fsi: break
            default: if position[lastIdx] + 1 < kept.count { after = UInt8(xlevel[kept[position[lastIdx] + 1]]) }
            }
            let sos: BidiClass = max(level, before) & 1 == 1 ? .r : .l
            let eos: BidiClass = max(level, after) & 1 == 1 ? .r : .l
            resolveSequence(seq, level: level, sos: sos, eos: eos, original: orig, classes: &cls, brackets: brackets, levels: &out)
        }
        return Result(paragraphLevel: para, levels: out)
    }

    private static func isIsolateControl(_ c: BidiClass) -> Bool { c == .lri || c == .rli || c == .fsi || c == .pdi }

    /// W1–W7, N0–N2, I1–I2 on one isolating run sequence.
    private static func resolveSequence(_ seq: [Int], level: UInt8, sos: BidiClass, eos: BidiClass,
                                        original: [BidiClass], classes: inout [BidiClass],
                                        brackets: [BracketInfo?], levels: inout [Int8]) {
        let m = seq.count
        var t = seq.map { classes[$0] }

        // W1
        for k in 0..<m where t[k] == .nsm { t[k] = k == 0 ? sos : (isIsolateControl(t[k - 1]) ? .on : t[k - 1]) }
        // W2, W3
        var strong = sos
        for k in 0..<m {
            switch t[k] {
            case .l, .r, .al: strong = t[k]
            case .en: if strong == .al { t[k] = .an }
            default: break
            }
        }
        for k in 0..<m where t[k] == .al { t[k] = .r }
        // W4
        if m >= 3 {
            for k in 1..<(m - 1) {
                if t[k] == .es, t[k - 1] == .en, t[k + 1] == .en { t[k] = .en }
                else if t[k] == .cs {
                    if t[k - 1] == .en, t[k + 1] == .en { t[k] = .en }
                    else if t[k - 1] == .an, t[k + 1] == .an { t[k] = .an }
                }
            }
        }
        // W5
        var k = 0
        while k < m {
            if t[k] == .et {
                var e = k
                while e < m, t[e] == .et { e += 1 }
                if (k > 0 && t[k - 1] == .en) || (e < m && t[e] == .en) { for j in k..<e { t[j] = .en } }
                k = e
            } else { k += 1 }
        }
        // W6
        for k in 0..<m where t[k] == .es || t[k] == .et || t[k] == .cs { t[k] = .on }
        // W7
        strong = sos
        for k in 0..<m {
            if t[k] == .l || t[k] == .r { strong = t[k] }
            else if t[k] == .en, strong == .l { t[k] = .l }
        }

        // N0 (BD16)
        let embedding: BidiClass = level & 1 == 1 ? .r : .l
        var pairs: [(Int, Int)] = []
        var pending: [(key: UInt32, at: Int)] = []
        scan: for k in 0..<m {
            guard t[k] == .on, let b = brackets[seq[k]] else { continue }
            if b.isOpen {
                if pending.count == 63 { break scan }
                pending.append((b.key, k))
            } else if let j = pending.lastIndex(where: { $0.key == b.key }) {
                pairs.append((pending[j].at, k))
                pending.removeSubrange(j...)
            }
        }
        pairs.sort { $0.0 < $1.0 }
        func direction(_ c: BidiClass) -> BidiClass? {
            switch c { case .l: .l; case .r, .en, .an: .r; default: nil }
        }
        for (o, c) in pairs {
            var foundEmbedding = false, foundOpposite = false
            for k in (o + 1)..<c {
                guard let d = direction(t[k]) else { continue }
                if d == embedding { foundEmbedding = true; break } else { foundOpposite = true }
            }
            var set: BidiClass?
            if foundEmbedding { set = embedding }
            else if foundOpposite {
                var context = sos
                var k = o - 1
                while k >= 0 { if let d = direction(t[k]) { context = d; break }; k -= 1 }
                set = context != embedding ? context : embedding
            }
            guard let d = set else { continue }
            t[o] = d; t[c] = d
            for b in [o, c] {
                var k = b + 1
                while k < m, original[seq[k]] == .nsm { t[k] = d; k += 1 }
            }
        }

        // N1, N2
        func isNeutral(_ c: BidiClass) -> Bool { c == .b || c == .s || c == .ws || c == .on || isIsolateControl(c) }
        k = 0
        while k < m {
            guard isNeutral(t[k]) else { k += 1; continue }
            var e = k
            while e < m, isNeutral(t[e]) { e += 1 }
            let lead = k == 0 ? sos : direction(t[k - 1]) ?? embedding
            let trail = e == m ? eos : direction(t[e]) ?? embedding
            let d = lead == trail ? lead : embedding
            for j in k..<e { t[j] = d }
            k = e
        }

        // I1, I2
        for k in 0..<m {
            var l = Int(level)
            if level & 1 == 0 {
                if t[k] == .r { l += 1 } else if t[k] == .an || t[k] == .en { l += 2 }
            } else if t[k] == .l || t[k] == .en || t[k] == .an { l += 1 }
            levels[seq[k]] = Int8(l)
        }
    }
}
