// SPDX-License-Identifier: BSD-2-Clause
//
// An RTF writer, from the published specification. It writes 7-bit ASCII:
// Windows-1252 characters as `\'hh`, the rest as `\uN?`. Character styles are
// written as the changes from the style before; each paragraph starts with
// `\pard` and its own settings, so no paragraph depends on the last.

public enum RTFWriter {
    public static func write(_ doc: RTFDocument) -> [UInt8] {
        var w = Writer(doc)
        return w.run()
    }
}

private struct Writer {
    let doc: RTFDocument
    var out: [UInt8] = []
    var fonts: [String] = []
    var colors: [RTFColor] = []

    init(_ d: RTFDocument) { doc = d }

    mutating func run() -> [UInt8] {
        for r in doc.runs {
            if !fonts.contains(r.style.fontName) { fonts.append(r.style.fontName) }
            for c in [r.style.foreground, r.style.background] {
                if let c, !colors.contains(c) { colors.append(c) }
            }
        }
        if fonts.isEmpty { fonts = [RTFCharacterStyle().fontName] }

        put("{\\rtf1\\ansi\\ansicpg1252\\deff0\n{\\fonttbl")
        for (i, f) in fonts.enumerated() { put("\\f\(i)\\fnil \(Self.fontName(f));") }
        put("}\n{\\colortbl;")
        for c in colors { put("\\red\(c.red)\\green\(c.green)\\blue\(c.blue);") }
        put("}\n")

        var cur = RTFCharacterStyle()
        cur.fontName = fonts[0]
        var start = 0
        let n = doc.text.count
        while start < n {
            var end = start
            while end < n, doc.text[end] != 0x0A { end += 1 }
            let terminated = end < n
            paragraph(from: start, to: end, terminated: terminated, current: &cur)
            start = terminated ? end + 1 : end
        }
        put("}")
        return out
    }

    mutating func paragraph(from start: Int, to end: Int, terminated: Bool, current cur: inout RTFCharacterStyle) {
        let p = doc.paragraphs.first(where: { $0.range.contains(start) })?.style ?? RTFParagraphStyle()
        put("\\pard")
        switch p.direction {
        case .natural: break
        case .leftToRight: put("\\ltrpar")
        case .rightToLeft: put("\\rtlpar")
        }
        switch p.alignment {
        case .natural: break
        case .left: put("\\ql")
        case .right: put("\\qr")
        case .center: put("\\qc")
        case .justified: put("\\qj")
        }
        for t in p.tabs {
            switch t.kind { case .left: break; case .right: put("\\tqr"); case .center: put("\\tqc"); case .decimal: put("\\tqdec") }
            put("\\tx\(tw(t.position))")
        }
        if p.leftIndent != 0 { put("\\li\(tw(p.leftIndent))") }
        if p.firstLineIndent != 0 { put("\\fi\(tw(p.firstLineIndent))") }
        if p.rightIndent != 0 { put("\\ri\(tw(p.rightIndent))") }
        if p.spaceBefore != 0 { put("\\sb\(tw(p.spaceBefore))") }
        if p.spaceAfter != 0 { put("\\sa\(tw(p.spaceAfter))") }
        if p.lineHeightMultiple > 0 {
            put("\\sl\(Int((p.lineHeightMultiple * 240).rounded()))\\slmult1")
        } else if p.minimumLineHeight > 0 {
            if p.maximumLineHeight == p.minimumLineHeight { put("\\sl-\(tw(p.minimumLineHeight))\\slmult0") }
            else { put("\\sl\(tw(p.minimumLineHeight))\\slmult0") }
        }
        put(" ")

        var at = start
        while at < end {
            let r = doc.runs.first(where: { $0.range.contains(at) })
            let upper = min(r?.range.upperBound ?? end, end)
            change(to: r?.style ?? cur, from: &cur)
            for u in doc.text[at..<upper] { unit(u) }
            at = upper
        }
        if terminated {
            // The newline's own style, so the state at `\par` is the one the reader gives it back.
            if let r = doc.runs.first(where: { $0.range.contains(end) }) { change(to: r.style, from: &cur) }
            put("\\par\n")
        }
    }

    /// The control words that turn `cur` into `next`, then the delimiter space.
    mutating func change(to next: RTFCharacterStyle, from curOut: inout RTFCharacterStyle) {
        var s = ""
        // `\ltrch` and `\rtlch` cannot be turned off, only exchanged: going back to none starts from `\plain`.
        var cur = curOut
        if next.direction == .natural && cur.direction != .natural {
            s += "\\plain"
            cur = RTFCharacterStyle(); cur.fontName = fonts[0]
        }
        if next.direction != cur.direction { s += next.direction == .rightToLeft ? "\\rtlch" : "\\ltrch" }
        if next.fontName != cur.fontName { s += "\\f\(fonts.firstIndex(of: next.fontName) ?? 0)" }
        if next.fontSize != cur.fontSize { s += "\\fs\(Int((next.fontSize * 2).rounded()))" }
        if next.bold != cur.bold { s += next.bold ? "\\b" : "\\b0" }
        if next.italic != cur.italic { s += next.italic ? "\\i" : "\\i0" }
        if next.underline != cur.underline { s += next.underline ? "\\ul" : "\\ulnone" }
        if next.strikethrough != cur.strikethrough { s += next.strikethrough ? "\\strike" : "\\strike0" }
        if next.foreground != cur.foreground { s += "\\cf\(next.foreground.flatMap { colors.firstIndex(of: $0) }.map { $0 + 1 } ?? 0)" }
        if next.background != cur.background { s += "\\cb\(next.background.flatMap { colors.firstIndex(of: $0) }.map { $0 + 1 } ?? 0)" }
        if next.baselineOffset != cur.baselineOffset {
            let half = Int((abs(next.baselineOffset) * 2).rounded())
            s += next.baselineOffset >= 0 ? "\\up\(half)" : "\\dn\(half)"
        }
        curOut = next
        if !s.isEmpty { put(s + " ") }
    }

    mutating func unit(_ u: UInt16) {
        switch u {
        case 0x5C: put("\\\\")
        case 0x7B: put("\\{")
        case 0x7D: put("\\}")
        case 0x09: put("\\tab ")
        case 0x2028: put("\\line ")
        case 0x20..<0x7F: out.append(UInt8(u))
        case 0x00..<0x20, 0x7F: break
        default:
            if let b = RTFCodepage.windows1252Byte(for: u) {
                put("\\'" + hex(b))
            } else {
                put("\\u\(Int(Int16(bitPattern: u)))?")
            }
        }
    }

    mutating func put(_ s: String) { out.append(contentsOf: s.utf8) }
    func tw(_ points: Double) -> Int { Int((points * 20).rounded()) }
    func hex(_ b: UInt8) -> String {
        let d = Array("0123456789abcdef")
        return String([d[Int(b >> 4)], d[Int(b & 15)]])
    }
    /// A font name as the table's entry: `;`, `{`, `}` and `\` would end it.
    static func fontName(_ n: String) -> String {
        String(n.filter { $0 != ";" && $0 != "{" && $0 != "}" && $0 != "\\" && $0.isASCII })
    }
}
