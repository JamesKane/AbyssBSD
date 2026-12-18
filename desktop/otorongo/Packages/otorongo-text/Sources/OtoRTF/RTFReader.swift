// SPDX-License-Identifier: BSD-2-Clause
//
// An RTF reader, from the published RTF specification (1.9.1) and nothing
// else (PHASE5 §6). It works on bytes: a file is never turned into a
// `String` before it is understood. What it reads: the font and colour
// tables, character styles (font, size, bold, italic, underline, strike,
// colours, super and subscript), paragraph styles (alignment, indents,
// spacing, line height, tab stops), text in Windows-1252 or Mac Roman and
// `\uN`, and the usual symbols. Everything else (pictures, headers, fields,
// lists, tables, the style sheet) is skipped without an error, as is
// anything after `\*` that it does not know.

public enum RTFError: Error, Equatable { case notRTF }

public enum RTFReader {
    public static func read(_ bytes: [UInt8]) throws -> RTFDocument {
        guard Self.hasSignature(bytes) else { throw RTFError.notRTF }
        var p = Parser(bytes)
        p.run()
        return p.finish()
    }

    static func hasSignature(_ b: [UInt8]) -> Bool {
        // `{\rtf`, after any leading white space.
        var i = 0
        while i < b.count, b[i] == 0x20 || b[i] == 0x0A || b[i] == 0x0D || b[i] == 0x09 { i += 1 }
        let sig: [UInt8] = [0x7B, 0x5C, 0x72, 0x74, 0x66]
        return b.count >= i + sig.count && Array(b[i..<(i + sig.count)]) == sig
    }
}

private struct Parser {
    enum Destination { case body, fontTable, colorTable, skip }

    struct State {
        var destination = Destination.body
        var style = RTFCharacterStyle()
        var paragraph = RTFParagraphStyle()
        var unicodeSkip = 1
        var fontIndex = 0      // inside the font table: the entry being read
    }

    let b: [UInt8]
    var i = 0
    var state = State()
    var stack: [State] = []
    var codepage = RTFCodepage.windows1252
    var defaultFont = 0
    var fonts: [Int: String] = [:]
    var colors: [RTFColor?] = []
    var colorBuilder = (r: 0, g: 0, b: 0)
    var nameBuffer: [UInt8] = []
    var pendingTab = RTFTab.Kind.left
    var skipCount = 0          // units still to ignore after a `\u`

    var doc = RTFDocument()
    var paragraphStart = 0
    /// The paragraph settings in force when text was last written: the groups
    /// have closed by the time the file ends.
    var lastParagraph = RTFParagraphStyle()

    init(_ bytes: [UInt8]) { b = bytes }

    // MARK: Driving

    mutating func run() {
        while i < b.count {
            let c = b[i]
            switch c {
            case 0x7B: // {
                stack.append(state); i += 1
                // A group that begins `\*` is an unknown destination: skip it,
                // unless it is one we read.
                if i + 1 < b.count, b[i] == 0x5C, b[i + 1] == 0x2A { state.destination = .skip }
            case 0x7D: // }
                if state.destination == .fontTable || state.destination == .colorTable { flushTableEntry() }
                if let s = stack.popLast() { state = s }
                i += 1
            case 0x5C: control()
            case 0x0A, 0x0D: i += 1
            default:
                i += 1
                if c >= 0x80 { text(codepage.decode(c)) } else { text(UInt16(c)) }
            }
        }
    }

    mutating func finish() -> RTFDocument {
        if doc.text.count > paragraphStart { closeParagraph() }
        return doc
    }

    // MARK: Control words

    mutating func control() {
        i += 1
        guard i < b.count else { return }
        let c = b[i]
        if !isLetter(c) {
            i += 1
            switch c {
            case 0x27: // \'hh
                let v = hex2()
                if consumeSkip() { return }
                text(v >= 0x80 ? codepage.decode(v) : UInt16(v))
            case 0x5C, 0x7B, 0x7D: text(UInt16(c))
            case 0x0A, 0x0D: endParagraph()
            case 0x7E: text(0x00A0)
            case 0x5F: text(0x2011)
            case 0x2D: break   // optional hyphen
            case 0x2A: break   // \* is handled when the group opens
            default: break
            }
            return
        }
        let start = i
        while i < b.count, isLetter(b[i]) { i += 1 }
        let word = String(decoding: b[start..<i], as: UTF8.self)
        var param: Int?
        var negative = false
        if i < b.count, b[i] == 0x2D { negative = true; i += 1 }
        var digits = 0, value = 0
        while i < b.count, b[i] >= 0x30, b[i] <= 0x39 {
            value = min(value * 10 + Int(b[i] - 0x30), 1 << 30); i += 1; digits += 1
        }
        if digits > 0 { param = negative ? -value : value } else if negative { i -= 1 }
        if i < b.count, b[i] == 0x20 { i += 1 }   // the delimiter
        word_(word, param)
    }

    mutating func word_(_ w: String, _ n: Int?) {
        switch state.destination {
        case .skip: return
        case .fontTable:
            if w == "f" { flushTableEntry(); state.fontIndex = n ?? 0 }
            return
        case .colorTable:
            switch w {
            case "red": colorBuilder.r = n ?? 0
            case "green": colorBuilder.g = n ?? 0
            case "blue": colorBuilder.b = n ?? 0
            default: break
            }
            return
        case .body: break
        }
        switch w {
        // Destinations and header words.
        case "fonttbl": state.destination = .fontTable; nameBuffer = []
        case "colortbl": state.destination = .colorTable; colorBuilder = (0, 0, 0)
        case "stylesheet", "info", "pict", "header", "footer", "headerl", "headerr", "footerl", "footerr",
             "object", "fldinst", "listtable", "listoverridetable", "revtbl", "rsidtbl", "generator",
             "themedata", "colorschememapping", "datastore", "latentstyles", "xmlnstbl", "private":
            state.destination = .skip
        case "mac": codepage = .macRoman
        case "ansi", "pc", "pca": codepage = .windows1252
        case "ansicpg": codepage = (n == 10000) ? .macRoman : .windows1252
        case "deff": defaultFont = n ?? 0; applyFont(defaultFont)
        case "uc": state.unicodeSkip = max(0, n ?? 1)
        case "u":
            var v = n ?? 0x3F
            if v < 0 { v += 65536 }
            text(UInt16(truncatingIfNeeded: v))
            skipCount = state.unicodeSkip
        // Text.
        case "par": endParagraph()
        case "line": text(0x2028)
        case "tab": text(0x09)
        case "emdash": text(0x2014)
        case "endash": text(0x2013)
        case "emspace": text(0x2003)
        case "enspace": text(0x2002)
        case "bullet": text(0x2022)
        case "lquote": text(0x2018)
        case "rquote": text(0x2019)
        case "ldblquote": text(0x201C)
        case "rdblquote": text(0x201D)
        // Character style.
        case "plain":
            state.style = RTFCharacterStyle(); applyFont(defaultFont)
        case "f": applyFont(n ?? 0)
        case "fs": state.style.fontSize = Double(n ?? 24) / 2
        case "b": state.style.bold = (n ?? 1) != 0
        case "i": state.style.italic = (n ?? 1) != 0
        case "ul", "uld", "uldb", "ulw", "ulth", "uldash", "ulwave": state.style.underline = (n ?? 1) != 0
        case "ulnone": state.style.underline = false
        case "strike", "striked": state.style.strikethrough = (n ?? 1) != 0
        case "cf": state.style.foreground = color(n ?? 0)
        case "cb", "highlight": state.style.background = color(n ?? 0)
        case "super": state.style.baselineOffset = state.style.fontSize * 0.4
        case "sub": state.style.baselineOffset = -state.style.fontSize * 0.2
        case "nosupersub": state.style.baselineOffset = 0
        case "up": state.style.baselineOffset = Double(n ?? 6) / 2
        case "dn": state.style.baselineOffset = -Double(n ?? 6) / 2
        // Paragraph style.
        case "pard": state.paragraph = RTFParagraphStyle(); pendingTab = .left
        case "ltrpar": state.paragraph.direction = .leftToRight
        case "rtlpar": state.paragraph.direction = .rightToLeft
        case "pardirnatural": state.paragraph.direction = .natural
        case "ltrch": state.style.direction = .leftToRight
        case "rtlch": state.style.direction = .rightToLeft
        case "ql": state.paragraph.alignment = .left
        case "qr": state.paragraph.alignment = .right
        case "qc": state.paragraph.alignment = .center
        case "qj": state.paragraph.alignment = .justified
        case "li", "fi", "ri", "sb", "sa": setLength(w, Double(n ?? 0) / 20)
        case "sl":
            let v = n ?? 0
            if v > 0 { state.paragraph.minimumLineHeight = Double(v) / 20 }
            else if v < 0 { let h = Double(-v) / 20; state.paragraph.minimumLineHeight = h; state.paragraph.maximumLineHeight = h }
            else { state.paragraph.minimumLineHeight = 0; state.paragraph.maximumLineHeight = 0 }
        case "slmult":
            // Multiple mode: the `\sl` just read (240 twips is single) becomes a multiple.
            if (n ?? 0) != 0 {
                let h = state.paragraph.minimumLineHeight
                state.paragraph.lineHeightMultiple = h > 0 ? h / 12 : 0
                state.paragraph.minimumLineHeight = 0; state.paragraph.maximumLineHeight = 0
            }
        case "tqr": pendingTab = .right
        case "tqc": pendingTab = .center
        case "tqdec": pendingTab = .decimal
        case "tx":
            state.paragraph.tabs.append(RTFTab(position: Double(n ?? 0) / 20, kind: pendingTab)); pendingTab = .left
        default: break
        }
    }

    mutating func setLength(_ w: String, _ v: Double) {
        switch w {
        case "li": state.paragraph.leftIndent = v
        case "fi": state.paragraph.firstLineIndent = v
        case "ri": state.paragraph.rightIndent = v
        case "sb": state.paragraph.spaceBefore = v
        default: state.paragraph.spaceAfter = v
        }
    }

    // MARK: Tables

    mutating func applyFont(_ index: Int) {
        if let name = fonts[index] { state.style.fontName = name }
    }

    func color(_ index: Int) -> RTFColor? { index > 0 && index < colors.count ? colors[index] : nil }

    /// A `;` or a group's end finishes the table entry being read.
    mutating func flushTableEntry() {
        switch state.destination {
        case .fontTable:
            if !nameBuffer.isEmpty {
                fonts[state.fontIndex] = String(decoding: nameBuffer, as: UTF8.self)
                nameBuffer = []
            }
        default: break
        }
    }

    // MARK: Text

    mutating func text(_ unit: UInt16) {
        switch state.destination {
        case .skip: return
        case .fontTable:
            if unit == 0x3B { flushTableEntry() } else if unit < 0x80 { nameBuffer.append(UInt8(unit)) }
            return
        case .colorTable:
            if unit == 0x3B {
                // The first, empty entry is "automatic".
                if colors.isEmpty && colorBuilder == (0, 0, 0) && !sawColorValue { colors.append(nil) }
                else { colors.append(RTFColor(red: UInt8(clamping: colorBuilder.r), green: UInt8(clamping: colorBuilder.g), blue: UInt8(clamping: colorBuilder.b))) }
                colorBuilder = (0, 0, 0)
            }
            return
        case .body: break
        }
        if consumeSkip() { return }
        let at = doc.text.count
        lastParagraph = state.paragraph
        doc.text.append(unit)
        if let last = doc.runs.last, last.style == state.style, last.range.upperBound == at {
            doc.runs[doc.runs.count - 1].range = last.range.lowerBound..<(at + 1)
        } else {
            doc.runs.append(RTFRun(range: at..<(at + 1), style: state.style))
        }
    }

    var sawColorValue: Bool { colorBuilder != (0, 0, 0) }

    mutating func consumeSkip() -> Bool {
        if skipCount > 0 { skipCount -= 1; return true }
        return false
    }

    mutating func endParagraph() {
        guard state.destination == .body else { return }
        text(0x0A)
        closeParagraph()
    }

    mutating func closeParagraph() {
        let end = doc.text.count
        if end > paragraphStart {
            doc.paragraphs.append(RTFParagraph(range: paragraphStart..<end, style: lastParagraph))
            paragraphStart = end
        }
    }

    // MARK: Bytes

    func isLetter(_ c: UInt8) -> Bool { (c >= 0x61 && c <= 0x7A) || (c >= 0x41 && c <= 0x5A) }

    mutating func hex2() -> UInt8 {
        var v = 0
        for _ in 0..<2 {
            guard i < b.count else { break }
            let c = b[i]
            let d: Int
            switch c {
            case 0x30...0x39: d = Int(c) - 0x30
            case 0x61...0x66: d = Int(c) - 0x61 + 10
            case 0x41...0x46: d = Int(c) - 0x41 + 10
            default: return UInt8(v)
            }
            v = v * 16 + d; i += 1
        }
        return UInt8(v)
    }
}
