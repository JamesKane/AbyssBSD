// SPDX-License-Identifier: BSD-2-Clause
//
// Line break opportunities, after Unicode's UAX #14 (PHASE5 T1, P5.0g).
//
// A pragmatic subset, not the whole algorithm: it assigns each scalar to a
// class from its general category and a few explicit ranges, then applies the
// rules that decide ordinary prose, numbers, punctuation, quotes, hyphens,
// no-break characters and CJK text (LB4–LB13, LB14–LB19 and LB21–LB25, LB28,
// LB29, and LB31 for the rest). Left out, and recorded rather than guessed:
// Hangul syllable rules (LB26–27: jamo are treated as ideographs),
// complex-script dictionaries (Thai, Lao, Khmer, Burmese break only at
// spaces), regional-indicator pairing (LB30a), emoji modifiers (LB30b), and
// the East Asian width distinctions (LB30). The tables are Swift's own
// general categories, so there is no data file to ship or licence.
//
// The answer is a list of UTF-16 offsets, because that is what AppKit's
// ranges count in: a break *before* each offset, and whether it is mandatory
// (after a newline, and at the end of the text).

public struct LineBreakOpportunity: Equatable, Sendable {
    /// A break is allowed before the character at this UTF-16 offset.
    public var offset: Int
    public var mandatory: Bool
    public init(offset: Int, mandatory: Bool) { self.offset = offset; self.mandatory = mandatory }
}

public enum LineBreaker {
    enum Class { case bk, cr, lf, nl, sp, zw, zwj, wj, gl, cm, op, cl, cp, qu, ex, `is`, sy, hy, ba, bb, ns, id, nu, pr, po, al }

    static func classify(_ s: Unicode.Scalar) -> Class {
        switch s.value {
        case 0x0A: return .lf
        case 0x0D: return .cr
        case 0x0B, 0x0C, 0x2028, 0x2029: return .bk
        case 0x85: return .nl
        case 0x20, 0x1680, 0x2000...0x2006, 0x2008...0x200A, 0x205F, 0x3000: return .sp
        case 0x200B: return .zw
        case 0x200D: return .zwj
        case 0x2060, 0xFEFF: return .wj
        case 0xA0, 0x202F, 0x2007, 0x2011, 0x0F0C: return .gl
        case 0x09: return .ba
        case 0x2D: return .hy
        case 0x00AD, 0x2010, 0x2012, 0x2013, 0x058A, 0x1361, 0x17D8: return .ba
        case 0x22, 0x27, 0xAB, 0xBB: return .qu
        case 0x2C, 0x2E, 0x3A, 0x3B, 0x037E, 0x0589, 0x060C, 0x060D, 0x07F8: return .is
        case 0x21, 0x3F, 0x203C, 0x203D, 0x2047, 0x2048, 0x2049: return .ex
        case 0x2F: return .sy
        case 0x29, 0x5D: return .cp
        case 0x7D: return .cl
        case 0x24, 0x00A3, 0x00A5, 0x20AC, 0x20B9, 0x002B, 0x00B1, 0x2116: return .pr
        case 0x25, 0x00B0, 0x2030, 0x2031, 0x2032, 0x2033, 0x2103, 0x2109: return .po
        case 0x3005, 0x3041, 0x3043, 0x3045, 0x3047, 0x3049, 0x3063, 0x3083, 0x3085, 0x3087, 0x308E,
             0x30A1, 0x30A3, 0x30A5, 0x30A7, 0x30A9, 0x30C3, 0x30E3, 0x30E5, 0x30E7, 0x30EE, 0x30FC, 0x30FD, 0x30FE:
            return .ns
        case 0x3001, 0x3002, 0xFF0C, 0xFF0E, 0xFF01, 0xFF1F, 0xFF1A, 0xFF1B: return .cl
        case 0x3008, 0x300A, 0x300C, 0x300E, 0x3010, 0xFF08: return .op
        case 0x3009, 0x300B, 0x300D, 0x300F, 0x3011, 0xFF09: return .cl
        default: break
        }
        switch s.properties.generalCategory {
        case .nonspacingMark, .spacingMark, .enclosingMark: return .cm
        case .openPunctuation: return .op
        case .closePunctuation: return .cl
        case .initialPunctuation, .finalPunctuation: return .qu
        case .decimalNumber: return .nu
        case .currencySymbol: return .pr
        case .control, .format: return .cm
        default: break
        }
        switch s.value {
        case 0x2E80...0x303F, 0x3040...0x30FF, 0x3100...0x31FF, 0x3200...0x4DBF, 0x4E00...0x9FFF, 0xA000...0xA4CF,
             0xAC00...0xD7AF, 0x1100...0x11FF, 0xF900...0xFAFF, 0xFE30...0xFE4F, 0xFF00...0xFFEF, 0x1F300...0x1FAFF,
             0x20000...0x3FFFD:
            return .id
        default: return .al
        }
    }

    /// The break opportunities of `text`, in order, ending with the mandatory
    /// break at its end (an empty text has only that).
    public static func opportunities(in text: String) -> [LineBreakOpportunity] {
        var out: [LineBreakOpportunity] = []
        var offset = 0                       // UTF-16 offset of `cur`
        var prev: Class? = nil               // class of the previous scalar, as LB9 sees it (marks join their base)
        var prevNonSpace: Class? = nil       // class before any run of spaces (LB14–LB17)
        var afterSpace = false
        var pendingCR = false
        for s in text.unicodeScalars {
            var c = classify(s)
            let width = s.utf16.count
            if let p = prev {
                var allowed: Bool? = nil     // nil: decide by LB31 (allowed)
                var mandatory = false
                // LB4–LB6: after a hard break
                if p == .bk || p == .lf || p == .nl { mandatory = true; allowed = true }
                else if p == .cr { if c == .lf { allowed = false } else { mandatory = true; allowed = true } }
                // LB6: no break before hard breaks; LB7 spaces and ZW
                else if c == .bk || c == .cr || c == .lf || c == .nl { allowed = false }
                else if c == .sp || c == .zw { allowed = false }
                // LB8: after ZW (spaces between don't matter)
                else if prevNonSpace == .zw { allowed = true }
                // LB9: a combining mark joins the previous non-space (not after a space or hard break)
                else if c == .cm || c == .zwj { allowed = false; if !afterSpace { c = p } }
                // LB11: word joiner
                else if c == .wj || p == .wj { allowed = false }
                // LB12: after glue; LB12a before glue except after spaces and hyphens
                else if p == .gl { allowed = false }
                else if c == .gl && p != .sp && p != .ba && p != .hy { allowed = false }
                // LB13: no break before closing punctuation, exclamation, separators
                else if c == .cl || c == .cp || c == .ex || c == .is || c == .sy { allowed = false }
                // LB14: no break after an opening bracket, even across spaces
                else if prevNonSpace == .op { allowed = false }
                // LB15: quote then opening
                else if prevNonSpace == .qu && c == .op { allowed = false }
                // LB16: closing then non-starter, across spaces
                else if (prevNonSpace == .cl || prevNonSpace == .cp) && c == .ns { allowed = false }
                // LB18: a break after spaces
                else if p == .sp { allowed = true }
                // LB19: quotes
                else if c == .qu || p == .qu { allowed = false }
                // LB21: no break before hyphens, break-after, non-starters; none after break-before
                else if c == .ba || c == .hy || c == .ns || p == .bb { allowed = false }
                // LB22 omitted (leaders). LB23: letters and numbers
                else if (p == .al && c == .nu) || (p == .nu && c == .al) { allowed = false }
                // LB24: prefix/postfix with letters
                else if (p == .pr && (c == .al)) || (p == .al && c == .pr) || (p == .po && c == .al) || (p == .al && c == .po) { allowed = false }
                // LB25: numbers with prefixes, postfixes and separators
                else if (p == .pr && c == .nu) || (p == .po && c == .nu) || (p == .nu && (c == .po || c == .pr))
                            || (p == .hy && c == .nu) || (p == .nu && c == .nu) || (p == .is && c == .nu) { allowed = false }
                // LB28: letters stay together
                else if p == .al && c == .al { allowed = false }
                // LB29: separator then letter
                else if p == .is && c == .al { allowed = false }
                // LB21 again: after a hyphen a break is allowed unless a number follows (above)
                if (allowed ?? true) { out.append(LineBreakOpportunity(offset: offset, mandatory: mandatory)) }
            }
            pendingCR = (c == .cr)
            _ = pendingCR
            // Track state for the next scalar.
            if c == .sp { afterSpace = true } else {
                afterSpace = false
                prevNonSpace = (c == .bk || c == .cr || c == .lf || c == .nl) ? nil : c
            }
            if c != .cm || prev == nil { prev = c } else { /* a mark keeps its base's class */ }
            if c == .sp { prev = .sp }
            offset += width
        }
        out.append(LineBreakOpportunity(offset: offset, mandatory: true))
        return out
    }
}

extension String {
    /// UAX #14 break opportunities by UTF-16 offset (see `LineBreaker`).
    public func lineBreakOpportunities() -> [LineBreakOpportunity] { LineBreaker.opportunities(in: self) }
}
