// SPDX-License-Identifier: BSD-2-Clause
//
// The small pieces of syntax draw lists and theme colours share, read as
// UTF-8 bytes (never `Character`s: a CR LF pair is one grapheme, and
// Unicode digit classes would let `½` or `٣` through).

import Foundation

/// A plain decimal, as draw lists and theme colours write numbers:
/// `[-]digits[.digits]`, `[-]digits.` or `[-].digits`. No exponent, no
/// sign other than a leading minus, no `inf`, `nan` or hex floats, and
/// nothing too large to be finite.
enum PlainNumber {
    static func parse<C: Collection<UInt8>>(_ b: C) -> Double? {
        var it = b.makeIterator()
        var digits = 0, dots = 0, first = true
        while let c = it.next() {
            defer { first = false }
            if c >= 0x30 && c <= 0x39 { digits += 1; continue }
            if c == 0x2E { dots += 1; if dots > 1 { return nil }; continue }
            if c == 0x2D && first { continue }
            return nil
        }
        guard digits > 0 else { return nil }
        // The bytes are a plain decimal now; the standard library rounds it
        // correctly (and identically to before this check existed).
        guard let d = Double(String(decoding: b, as: UTF8.self)), d.isFinite else { return nil }
        return d
    }

    static func parse(_ s: String) -> Double? { parse(s.utf8) }
    static func parse(_ s: Substring) -> Double? { parse(s.utf8) }
}

enum Syntax {
    static func isSpace(_ c: UInt8) -> Bool { c == 0x20 || c == 0x09 }
    static func isDigit(_ c: UInt8) -> Bool { c >= 0x30 && c <= 0x39 }
    static func isLetter(_ c: UInt8) -> Bool { (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A) }

    static func trimmed(_ b: ArraySlice<UInt8>) -> ArraySlice<UInt8> {
        var s = b
        while let f = s.first, isSpace(f) { s.removeFirst() }
        while let l = s.last, isSpace(l) { s.removeLast() }
        return s
    }

    /// `name(a, b, …)` → its arguments, split on the commas at the top level
    /// (so `mix(rgb(1, 0, 0), white, 0.5)` has three) and trimmed. Nil unless
    /// the whole of `b` is one call of `name`.
    static func call(_ name: String, _ b: ArraySlice<UInt8>) -> [ArraySlice<UInt8>]? {
        let n = Array(name.utf8)
        guard b.count >= n.count + 2, b.starts(with: n), b[b.startIndex + n.count] == 0x28, b.last == 0x29 else { return nil }
        let inner = b[(b.startIndex + n.count + 1)..<(b.endIndex - 1)]
        // The opening paren must be the one the last byte closes.
        var depth = 0
        for c in inner {
            if c == 0x28 { depth += 1 } else if c == 0x29 { depth -= 1; if depth < 0 { return nil } }
        }
        guard depth == 0 else { return nil }
        return splitArguments(inner)
    }

    /// Split on commas outside parentheses, trimming each piece.
    static func splitArguments(_ b: ArraySlice<UInt8>) -> [ArraySlice<UInt8>] {
        var out: [ArraySlice<UInt8>] = []
        var depth = 0, start = b.startIndex
        for i in b.indices {
            switch b[i] {
            case 0x28: depth += 1
            case 0x29: depth -= 1
            case 0x2C where depth == 0: out.append(trimmed(b[start..<i])); start = i + 1
            default: break
            }
        }
        out.append(trimmed(b[start..<b.endIndex]))
        return out
    }

    /// The index of the last `/` outside parentheses, if any.
    static func topLevelSlash(_ b: ArraySlice<UInt8>) -> ArraySlice<UInt8>.Index? {
        var depth = 0, found: ArraySlice<UInt8>.Index?
        for i in b.indices {
            switch b[i] {
            case 0x28: depth += 1
            case 0x29: depth -= 1
            case 0x2F where depth == 0: found = i
            default: break
            }
        }
        return found
    }

    static func string(_ b: ArraySlice<UInt8>) -> String { String(decoding: b, as: UTF8.self) }
}
