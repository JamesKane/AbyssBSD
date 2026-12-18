// SPDX-License-Identifier: BSD-2-Clause
//
// RTF as bytes: the fixtures are written out as bytes, as the file would be.

import Testing
@testable import OtoRTF

private func bytes(_ s: String) -> [UInt8] { Array(s.utf8) }

@Suite struct RTFReaderTests {
    // The shape of a file Jaguar's TextEdit writes (Cocoa's RTF writer).
    static let textEdit = bytes("""
    {\\rtf1\\ansi\\ansicpg1252\\cocoartf102
    {\\fonttbl\\f0\\fswiss\\fcharset77 Helvetica;\\f1\\fmodern\\fcharset77 Courier;}
    {\\colortbl;\\red255\\green255\\blue255;\\red255\\green0\\blue0;}
    \\margl1440\\margr1440\\vieww9000\\viewh8400\\viewkind0
    \\pard\\tx720\\tx1440\\ql\\qnatural

    \\f0\\fs24 \\cf0 Hello \\b bold\\b0  world\\
    \\pard\\qc\\f1\\i\\cf2 Second\\par
    }
    """)

    @Test func readsTextStylesAndParagraphs() throws {
        let d = try RTFReader.read(Self.textEdit)
        #expect(d.string == "Hello bold world\nSecond\n")
        #expect(d.paragraphs.count == 2)
        #expect(d.paragraphs[0].style.tabs == [RTFTab(position: 36), RTFTab(position: 72)])
        #expect(d.paragraphs[1].style.alignment == .center)
        let bold = d.runs.first { $0.style.bold }
        #expect(bold?.range == 6..<10)
        #expect(bold?.style.fontName == "Helvetica")
        #expect(bold?.style.fontSize == 12)
        let last = d.runs.last { $0.range.lowerBound == 17 }
        #expect(last?.style.fontName == "Courier")
        #expect(last?.style.italic == true)
        #expect(last?.style.foreground == RTFColor(red: 255, green: 0, blue: 0))
    }

    @Test func refusesWhatIsNotRTF() {
        #expect(throws: RTFError.notRTF) { try RTFReader.read(bytes("plain")) }
        #expect(throws: RTFError.notRTF) { try RTFReader.read([]) }
    }

    @Test func escapesAndEncodings() throws {
        // \'e9 is é in Windows-1252, \'8e is é in Mac Roman; \u8364 is the euro, its ? skipped.
        let w = try RTFReader.read(bytes("{\\rtf1\\ansi caf\\'e9 \\u8364? \\\\ \\{ \\} \\emdash\\~x}"))
        #expect(w.string == "caf\u{E9} \u{20AC} \\ { } \u{2014}\u{A0}x")
        let m = try RTFReader.read(bytes("{\\rtf1\\mac caf\\'8e \\'a5}"))
        #expect(m.string == "caf\u{E9} \u{2022}")
        let neg = try RTFReader.read(bytes("{\\rtf1 \\u-3913?}"))   // U+F0B7 as a signed 16-bit number
        #expect(neg.text == [0xF0B7])
        let raw = try RTFReader.read([0x7B, 0x5C, 0x72, 0x74, 0x66, 0x31, 0x20, 0x80, 0x7D])
        #expect(raw.text == [0x20AC])
    }

    @Test func skipsDestinationsItDoesNotKnow() throws {
        let d = try RTFReader.read(bytes("{\\rtf1{\\*\\generator Foo;}{\\info{\\title T}}{\\stylesheet{\\s1 x;}}{\\pict\\pngblip 89504e}A{\\*\\unknown B}C}"))
        #expect(d.string == "AC")
    }

    @Test func groupsScopeStyles() throws {
        let d = try RTFReader.read(bytes("{\\rtf1 a{\\b b}c\\b d\\plain e}"))
        #expect(d.runs.map(\.style.bold) == [false, true, false, true, false])
        #expect(d.runs.map(\.range) == [0..<1, 1..<2, 2..<3, 3..<4, 4..<5])
    }

    @Test func lengthsAreInPoints() throws {
        let d = try RTFReader.read(bytes("{\\rtf1\\pard\\li720\\fi-360\\ri100\\sb240\\sa120\\sl360\\slmult1\\qj x}"))
        let p = d.paragraphs[0].style
        #expect(p.leftIndent == 36 && p.firstLineIndent == -18 && p.rightIndent == 5)
        #expect(p.spaceBefore == 12 && p.spaceAfter == 6)
        #expect(p.lineHeightMultiple == 1.5 && p.alignment == .justified)
    }

    @Test func ignoresNesting_truncationAndJunk() throws {
        // An unclosed group and a stray close are survived, not a crash.
        #expect(try RTFReader.read(bytes("{\\rtf1 a{\\b b")).string == "ab")
        #expect(try RTFReader.read(bytes("{\\rtf1 a}}}b")).string == "ab")
        #expect(try RTFReader.read(bytes("{\\rtf1 \\fs99999999999999 x\\u")).string.hasPrefix("x"))
    }
}

@Suite struct RTFWriterTests {
    func style(_ edit: (inout RTFCharacterStyle) -> Void = { _ in }) -> RTFCharacterStyle {
        var s = RTFCharacterStyle(); edit(&s); return s
    }

    @Test func roundTrips() throws {
        var d = RTFDocument()
        d.text = Array("Héllo €{x}\\ \tw\u{2028}z\nSecond".utf16)
        let n = d.text.count
        d.runs = [
            RTFRun(range: 0..<3, style: style()),
            RTFRun(range: 3..<8, style: style { $0.bold = true; $0.fontName = "Courier"; $0.fontSize = 14; $0.foreground = RTFColor(red: 1, green: 2, blue: 3) }),
            RTFRun(range: 8..<n, style: style { $0.italic = true; $0.underline = true; $0.strikethrough = true; $0.background = RTFColor(red: 9, green: 8, blue: 7); $0.baselineOffset = -3 }),
        ]
        var p1 = RTFParagraphStyle()
        p1.alignment = .right; p1.leftIndent = 18; p1.firstLineIndent = -9; p1.spaceAfter = 6
        p1.tabs = [RTFTab(position: 36), RTFTab(position: 72, kind: .right)]
        var p2 = RTFParagraphStyle(); p2.lineHeightMultiple = 1.5
        let nl = d.text.firstIndex(of: 0x0A)! + 1
        d.paragraphs = [RTFParagraph(range: 0..<nl, style: p1), RTFParagraph(range: nl..<n, style: p2)]

        let bytes = RTFWriter.write(d)
        #expect(bytes.allSatisfy { $0 < 0x80 })
        let back = try RTFReader.read(bytes)
        #expect(back.text == d.text)
        #expect(back.runs == d.runs)
        #expect(back.paragraphs == d.paragraphs)
    }

    @Test func plainTextAndEmpty() throws {
        var d = RTFDocument()
        d.text = Array("one\ntwo\n\nfour".utf16)
        let back = try RTFReader.read(RTFWriter.write(d))
        #expect(back.text == d.text)
        #expect(try RTFReader.read(RTFWriter.write(RTFDocument())).text.isEmpty)
    }

    @Test func surrogatePairsAndSymbolsSurvive() throws {
        var d = RTFDocument()
        d.text = Array("a\u{1F600}b \u{2022} \u{FB01}".utf16)
        #expect(try RTFReader.read(RTFWriter.write(d)).text == d.text)
    }
}

@Suite struct RTFDirectionTests {
    private func read(_ s: String) throws -> RTFDocument { try RTFReader.read(Array(s.utf8)) }

    @Test func readsParagraphAndCharacterDirections() throws {
        let d = try read("{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Helvetica;}}\\pard\\rtlpar\\qr \\u1513?\\u1500?\\par\\pard\\ltrpar abc\\par\\pard plain\\par\\pard\\rtlpar\\ql x {\\rtlch y}\\par}")
        #expect(d.paragraphs.map(\.style.direction) == [.rightToLeft, .leftToRight, .natural, .rightToLeft])
        #expect(d.paragraphs.map(\.style.alignment) == [.right, .natural, .natural, .left])
        #expect(d.text.starts(with: [0x05E9, 0x05DC, 0x0A]))
        let y = d.text.firstIndex(of: 0x79)!
        #expect(d.runs.first(where: { $0.range.contains(y) })?.style.direction == .rightToLeft)
        #expect(d.runs.first(where: { $0.range.contains(y - 2) })?.style.direction == .natural)
    }

    @Test func writesTheControlWordsAndRoundTrips() throws {
        var d = RTFDocument()
        // Hebrew, Arabic with a Latin phrase, an empty RTL paragraph, a left-to-right one, a natural one.
        d.text = Array("\u{5E9}\u{5DC}\u{5D5}\u{5DD}\n\u{645}\u{631} abc \u{62D}\n\nplain\nfree".utf16)
        let n = d.text.count
        func par(_ text: String, _ dir: RTFDirection, _ al: RTFAlignment = .natural) {
            let start = d.paragraphs.last?.range.upperBound ?? 0
            var p = RTFParagraphStyle(); p.direction = dir; p.alignment = al
            d.paragraphs.append(RTFParagraph(range: start..<(start + text.utf16.count), style: p))
        }
        par("\u{5E9}\u{5DC}\u{5D5}\u{5DD}\n", .rightToLeft)
        par("\u{645}\u{631} abc \u{62D}\n", .rightToLeft, .left)
        par("\n", .rightToLeft, .right)
        par("plain\n", .leftToRight)
        par("free", .natural)
        var ltr = RTFCharacterStyle(); ltr.direction = .leftToRight
        let plain = RTFCharacterStyle()
        var rtl = RTFCharacterStyle(); rtl.direction = .rightToLeft
        d.runs = [RTFRun(range: 0..<5, style: rtl), RTFRun(range: 5..<8, style: plain), RTFRun(range: 8..<13, style: ltr),
                  RTFRun(range: 13..<n, style: plain)]
        let bytes = RTFWriter.write(d)
        #expect(bytes.allSatisfy { $0 < 0x80 })
        let text = String(decoding: bytes, as: UTF8.self)
        #expect(text.contains("\\pard\\rtlpar \\rtlch ") && text.contains("\\pard\\ltrpar ") && text.contains("\\pard\\rtlpar\\ql "))
        #expect(text.contains("\\u1513?"))
        let back = try RTFReader.read(bytes)
        #expect(back.text == d.text)
        #expect(back.paragraphs == d.paragraphs)
        #expect(back.runs == d.runs)
    }
}
