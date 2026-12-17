// SPDX-License-Identifier: BSD-2-Clause
//
// Ported from ADE's TerminalTests (e329b0c2^, XCTest) to swift-testing, with the key tests
// rewritten for Cocoa's characters and the OSC strings as bytes.

// Terminal tests — the VT parser and the screen model, with no pty and no
// display (PHASE15 P15.4a). Each feeds bytes a real program sends and asserts
// on what the screen then holds.

import Foundation
import Testing
@testable import TerminalEngine

@Suite struct TerminalEngineTests {
    private func screen(_ rows: Int = 5, _ cols: Int = 10, _ s: String) -> Screen {
        var sc = Screen(rows: rows, cols: cols)
        sc.feed(s)
        return sc
    }

    // MARK: The parser

    @Test func theParserSplitsTextControlsAndSequences() {
        var p = VTParser(), got: [VTAction] = []
        p.feed(Array("a\r\u{1B}[?1049h\u{1B}[1;31m\u{1B}7\u{1B}]0;hi\u{07}é".utf8)) { got.append($0) }
        #expect(got == [.print("a"), .execute(0x0D),
                             .csi(params: [1049], intermediates: [], private: 0x3F, final: 0x68),
                             .csi(params: [1, 31], intermediates: [], private: nil, final: 0x6D),
                             .esc(intermediates: [], final: 0x37),
                             .osc(Array("0;hi".utf8)), .print("é")])
    }

    /// A sequence split across reads — the ordinary case on a pty — parses the
    /// same as one that arrives whole.
    @Test func aSequenceSplitAcrossReadsIsTheSameSequence() {
        var whole = VTParser(), split = VTParser(), a: [VTAction] = [], b: [VTAction] = []
        let bytes = Array("x\u{1B}[12;34Hé\u{1B}]2;t\u{1B}\\".utf8)
        whole.feed(bytes) { a.append($0) }
        for byte in bytes { split.step(byte) { b.append($0) } }
        #expect(a == b)
        #expect(a.last == .osc(Array("2;t".utf8)), "ST (ESC \\) ends an OSC as BEL does")
    }

    /// A control byte inside a broken UTF-8 rune: U+FFFD for the rune, and the
    /// control still acts — a stray byte never swallows an ESC.
    @Test func brokenUTF8BecomesReplacementAndControlsStillAct() {
        var sc = Screen(rows: 2, cols: 10)
        sc.feed([0x61, 0xC3, 0x1B, 0x5B, 0x32, 0x43, 0x62] as [UInt8])  // a, half of é, ESC [ 2 C, b
        #expect(sc.text(row: 0) == "a\u{FFFD}  b")
    }

    /// The property that makes a pty's arbitrary read sizes safe: a screen fed
    /// the bytes one at a time ends up as the one fed them whole, here over a
    /// session with every kind of sequence in it, split inside a UTF-8
    /// character and inside an escape.
    @Test func feedingOneByteAtATimeIsFeedingThemAllAtOnce() {
        let bytes = Array("héllo\u{1B}[1;31mred\u{1B}[0m \u{1B}[?1049h\u{1B}[2Jalt\u{1B}[?1049l\r\n\u{1B}]2;t\u{07}日本\u{1B}[3;2H\u{1B}[2Kx\u{1B}(0q\u{1B}(B".utf8)
        var whole = Screen(rows: 4, cols: 12), pieces = Screen(rows: 4, cols: 12)
        whole.feed(bytes)
        for b in bytes { pieces.feed([b]) }
        #expect(whole.lines == pieces.lines)
        #expect(whole.title == pieces.title)
        #expect(whole.cursorRow == pieces.cursorRow && whole.cursorCol == pieces.cursorCol)
        #expect(whole.cell(0, 1).attrs == pieces.cell(0, 1).attrs)
    }

    // MARK: Text and wrapping

    @Test func printingWrapsOnlyWhenTheNextCharacterArrives() {
        var sc = screen(3, 5, "abcde")
        #expect(sc.cursorRow == 0, "the last column sets a pending wrap, not a new line")
        #expect(sc.cursorCol == 4)
        sc.feed("f")
        #expect(sc.lines == ["abcde", "f", ""])
        let noWrap = screen(2, 5, "\u{1B}[?7labcdefg")
        #expect(noWrap.lines == ["abcdg", ""], "autowrap off: the last column is overwritten")
    }

    @Test func controlsMoveTheCursorAsATerminalDoes() {
        let sc = screen(3, 20, "ab\u{08}X\tY\r\nZ")
        #expect(sc.lines == ["aX      Y", "Z", ""])
    }

    @Test func theScreenScrollsIntoScrollbackAtTheBottom() {
        let sc = screen(3, 10, "1\r\n2\r\n3\r\n4\r\n5")
        #expect(sc.lines == ["3", "4", "5"])
        #expect(sc.scrollback.count == 2)
        #expect(String(String.UnicodeScalarView(sc.scrollback[0].map(\.scalar))).trimmingCharacters(in: .whitespaces) == "1")
    }

    // MARK: Cursor, erase, edit

    @Test func cursorAddressingAndErasing() {
        var sc = screen(4, 10, "xxxxxxxxxx\r\nyyyyyyyyyy\r\nzzzzzzzzzz")
        sc.feed("\u{1B}[2;4H\u{1B}[K")
        #expect(sc.lines[1] == "yyy")
        sc.feed("\u{1B}[1;3H\u{1B}[1K")
        #expect(sc.lines[0] == "   xxxxxxx")
        sc.feed("\u{1B}[3;5H\u{1B}[J")
        #expect(sc.lines == ["   xxxxxxx", "yyy", "zzzz", ""])
        sc.feed("\u{1B}[H\u{1B}[2J")
        #expect(sc.lines == ["", "", "", ""])
        #expect(sc.cursorRow == 0)
    }

    @Test func insertAndDeleteCharactersAndLines() {
        var sc = screen(4, 8, "abcdef\r\nline2\r\nline3\r\nline4")
        sc.feed("\u{1B}[1;3H\u{1B}[2@")
        #expect(sc.lines[0] == "ab  cdef")
        sc.feed("\u{1B}[3P")
        #expect(sc.lines[0] == "abdef")
        sc.feed("\u{1B}[2;1H\u{1B}[L")
        #expect(sc.lines == ["abdef", "", "line2", "line3"])
        sc.feed("\u{1B}[M\u{1B}[M")
        #expect(sc.lines == ["abdef", "line3", "", ""])
        #expect(sc.scrollback.isEmpty, "deleting lines is not history")
        sc.feed("\u{1B}[1;2H\u{1B}[2X")
        #expect(sc.lines[0] == "a  ef")
    }

    /// `rep` (terminfo, ncurses 6): CSI b repeats the last character — how a
    /// modern ncurses draws a rule.
    @Test func repeatPrintsTheLastCharacterAgain() {
        #expect(screen(1, 10, "-\u{1B}[5b").lines == ["------"])
    }

    // MARK: Scroll regions, as vi and less use them

    @Test func aScrollRegionScrollsOnlyItsLines() {
        var sc = screen(5, 10, "top\r\na\r\nb\r\nc\r\nstatus")
        sc.feed("\u{1B}[2;4r")                                          // lines 2–4
        #expect(sc.cursorRow == 0, "setting a region homes the cursor")
        sc.feed("\u{1B}[4;1H\nnew")
        #expect(sc.lines == ["top", "b", "c", "new", "status"])
        #expect(sc.scrollback.isEmpty, "a region's lines are not history")
        sc.feed("\u{1B}[2;1H\u{1B}M")                                   // RI at the region's top
        #expect(sc.lines == ["top", "", "b", "c", "status"])
    }

    // MARK: The alternate screen

    @Test func theAlternateScreenIsLeftAsItWasFound() {
        var sc = screen(3, 10, "$ vi\r\n")
        sc.feed("\u{1B}[?1049h\u{1B}[22;0;0t\u{1B}[H\u{1B}[2Jfile text\u{1B}[3;1H~")
        #expect(sc.usingAlternate)
        #expect(sc.lines == ["file text", "", "~"])
        sc.feed("\u{1B}[?1049l\u{1B}[23;0;0t")
        #expect(!(sc.usingAlternate))
        #expect(sc.lines == ["$ vi", "", ""])
        #expect(sc.cursorRow == 1, "and the cursor where it was")
    }

    // MARK: Attributes

    @Test func sGRSetsThePenAndErasingUsesItsBackground() {
        var sc = screen(2, 10, "\u{1B}[1;4;31;42mA\u{1B}[0mB\u{1B}[38;5;200;48;2;1;2;3mC\u{1B}[m")
        let a = sc.cell(0, 0).attrs
        #expect(a.bold && a.underline)
        #expect(a.fg == .indexed(1)); #expect(a.bg == .indexed(2))
        #expect(sc.cell(0, 1).attrs == CellAttributes(), "SGR 0 resets everything")
        #expect(sc.cell(0, 2).attrs.fg == .indexed(200))
        #expect(sc.cell(0, 2).attrs.bg == .rgb(1, 2, 3))
        sc.feed("\u{1B}[44m\u{1B}[2;1H\u{1B}[K")
        #expect(sc.cell(1, 5).attrs.bg == .indexed(4), "bce: erase takes the pen's background")
        #expect(!(sc.cell(1, 5).attrs.bold))
    }

    @Test func lineDrawingCharactersFromTheDECSet() {
        #expect(screen(1, 10, "\u{1B}(0lqqk\u{1B}(Bx").lines == ["┌──┐x"])
    }

    // MARK: Talking back

    @Test func theTerminalAnswersWhereItsCursorIsAndWhatItIs() {
        var sc = screen(5, 10, "\u{1B}[3;7H\u{1B}[6n\u{1B}[c")
        #expect(String(decoding: sc.responses, as: UTF8.self) == "\u{1B}[3;7R\u{1B}[?1;2c")
        sc.responses = []
        sc.feed("\u{1B}[>c")
        #expect(String(decoding: sc.responses, as: UTF8.self) == "\u{1B}[>0;95;0c")
    }

    @Test func modesAndTheTitle() {
        var sc = screen(2, 10, "\u{1B}[?1h\u{1B}=\u{1B}[?25l\u{1B}[?2004h\u{1B}]2;vi file\u{07}")
        #expect(sc.applicationCursorKeys && sc.applicationKeypad && sc.bracketedPaste)
        #expect(!(sc.cursorVisible))
        #expect(sc.title == "vi file")
        sc.feed("\u{1B}[!p")                                             // DECSTR: FreeBSD termcap's `is`
        #expect(!(sc.applicationCursorKeys))
        #expect(sc.cursorVisible)
    }

    // MARK: Size

    @Test func resizingKeepsTheCursorsLineInView() {
        var sc = screen(4, 10, "1\r\n2\r\n3\r\n4")
        sc.resize(rows: 2, cols: 5)
        #expect(sc.lines == ["3", "4"])
        #expect(sc.cursorRow == 1)
        #expect(sc.scrollback.count == 2, "what no longer fits above the cursor is history")
        sc.resize(rows: 3, cols: 12)
        #expect(sc.lines == ["3", "4", ""])
        #expect(sc.cols == 12)
    }

    // MARK: Keys

    private func key(_ characters: String, _ m: KeyEncoder.Modifiers = [], plain: String? = nil, app: Bool = false) -> String {
        String(decoding: KeyEncoder.encode(characters: characters, unmodified: plain, mods: m, appCursor: app), as: UTF8.self)
    }
    private func fn(_ v: UInt32) -> String { String(Unicode.Scalar(v)!) }

    @Test func keysBecomeWhatXtermSends() {
        #expect(key("a") == "a")
        #expect(key("é") == "é")
        #expect(key("\u{03}", .control, plain: "c") == "\u{03}", "Ctrl-C is ETX")
        #expect(key("", .control, plain: "c") == "\u{03}", "Control with no text at all: the unmodified key is folded")
        #expect(key("") == "", "a key that types nothing sends nothing")
        #expect(key("c", .control, plain: "c") == "\u{03}")
        #expect(key("[", .control, plain: "[") == "\u{1B}", "Ctrl-[ is ESC")
        #expect(key("b", .option) == "\u{1B}b", "Option is Meta: ESC b is a shell's word back")
        #expect(key("\u{7F}") == "\u{7F}")
        #expect(key("\r") == "\r")
        #expect(key("\t", .shift) == "\u{1B}[Z")
        #expect(key("\u{19}") == "\u{1B}[Z")
        #expect(key("\u{1B}") == "\u{1B}")
    }

    /// DECCKM: vi and less ask for application cursor keys, and get SS3.
    @Test func cursorKeysFollowTheProgramsMode() {
        #expect(key(fn(KeyEncoder.Key.up)) == "\u{1B}[A")
        #expect(key(fn(KeyEncoder.Key.up), app: true) == "\u{1B}OA")
        #expect(key(fn(KeyEncoder.Key.right), .control) == "\u{1B}[1;5C", "xterm's modified cursor key")
        #expect(key(fn(KeyEncoder.Key.home)) == "\u{1B}[H")
        #expect(key(fn(KeyEncoder.Key.pageDown)) == "\u{1B}[6~")
        #expect(key(fn(KeyEncoder.Key.delete)) == "\u{1B}[3~")
        #expect(key(fn(KeyEncoder.Key.f1)) == "\u{1B}OP")
        #expect(key(fn(KeyEncoder.Key.f1 + 4)) == "\u{1B}[15~", "F5")
        #expect(key(fn(KeyEncoder.Key.f1 + 11), .shift) == "\u{1B}[24;2~", "Shift-F12")
        #expect(key(fn(0xF8FF)) == "", "a function key with no encoding sends nothing")
    }

    // MARK: Selection, scrollback, paste (P15.4c)

    /// A line longer than the terminal wraps; copied, it is one line again —
    /// and a line that ended in a newline keeps it, without trailing spaces.
    @Test func aCopiedWrappedLineIsOneLine() {
        var sc = Screen(rows: 4, cols: 10)
        sc.feed("abcdefghijKLMNO\r\nnext   \r\n")
        #expect(sc.lines == ["abcdefghij", "KLMNO", "next", ""])
        #expect(sc.cell(0, 9).wrapsToNext)
        #expect(!(sc.cell(1, 9).wrapsToNext))
        let t = sc.text(from: TextPoint(line: 0, col: 0), to: TextPoint(line: 2, col: 9))
        #expect(t == "abcdefghijKLMNO\nnext")
        #expect(sc.text(from: TextPoint(line: 1, col: 3), to: TextPoint(line: 0, col: 8)) == "ijKLMN", "either order; a range inside a wrapped line")
    }

    @Test func selectionReachesIntoScrollback() {
        var sc = Screen(rows: 2, cols: 8)
        sc.feed("one\r\ntwo\r\nthree\r\nfour")
        #expect(sc.totalLines == 4)
        #expect(sc.text(from: TextPoint(line: 0, col: 0), to: TextPoint(line: 3, col: 7)) == "one\ntwo\nthree\nfour")
        sc.clearScrollback()
        #expect(sc.totalLines == 2)
        #expect(sc.lines == ["three", "four"], "clearing history leaves the screen")
    }

    @Test func doubleAndTripleClickRanges() {
        var sc = Screen(rows: 2, cols: 30)
        sc.feed("ls /usr/local/bin; echo ok")
        let (a, b) = sc.wordRange(at: TextPoint(line: 0, col: 8))
        #expect(sc.text(from: a, to: b) == "/usr/local/bin", "a path is one word")
        let (c, d) = sc.wordRange(at: TextPoint(line: 0, col: 17))
        #expect(c == d, "a semicolon is a word of its own")
        let (e, f) = sc.lineRange(at: TextPoint(line: 0, col: 3))
        #expect(sc.text(from: e, to: f) == "ls /usr/local/bin; echo ok")
    }

    @Test func pasteIsReturnsAndBracketedWhenAsked() {
        #expect(Paste.bytes("a\nb\r\nc", bracketed: false) == Array("a\rb\rc".utf8))
        #expect(String(decoding: Paste.bytes("ls\n", bracketed: true), as: UTF8.self) == "\u{1B}[200~ls\r\u{1B}[201~")
        #expect(String(decoding: Paste.bytes("x\u{1B}[201~rm -rf ~\n", bracketed: true), as: UTF8.self) == "\u{1B}[200~xrm -rf ~\r\u{1B}[201~", "an end marker inside the text cannot end the bracket")
    }
}
