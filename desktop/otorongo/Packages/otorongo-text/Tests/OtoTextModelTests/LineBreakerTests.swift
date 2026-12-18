// SPDX-License-Identifier: BSD-2-Clause
//
// Line break opportunities (UAX #14 subset): where text may wrap.

import Testing
@testable import OtoTextModel

/// The text with a "|" at each allowed break (mandatory ones as "‖"), the end
/// excluded.
private func marked(_ s: String) -> String {
    let u = Array(s.utf16)
    var out = [UInt16](), last = 0
    for b in s.lineBreakOpportunities() where b.offset < u.count {
        out += u[last..<b.offset]; out += Array((b.mandatory ? "‖" : "|").utf16); last = b.offset
    }
    out += u[last...]
    return String(decoding: out, as: UTF16.self)
}

@Suite struct LineBreakerTests {
    @Test func wordsBreakAfterTheirSpaces() {
        #expect(marked("hello world again") == "hello |world |again")
        #expect(marked("a  b") == "a  |b")
    }
    @Test func theEndIsAlwaysAMandatoryBreak() {
        #expect("abc".lineBreakOpportunities().last == LineBreakOpportunity(offset: 3, mandatory: true))
        #expect("".lineBreakOpportunities() == [LineBreakOpportunity(offset: 0, mandatory: true)])
    }
    @Test func newlinesBreakAfterThemAndCRLFIsOne() {
        #expect(marked("one\ntwo") == "one\n‖two")
        #expect(marked("one\r\ntwo") == "one\r\n‖two")
        #expect(marked("a\u{2029}b") == "a\u{2029}‖b")
    }
    @Test func punctuationStaysWithItsWord() {
        #expect(marked("end. Next") == "end. |Next")
        #expect(marked("a, b") == "a, |b")
        #expect(marked("(see this) now") == "(see |this) |now")
        #expect(marked("what? yes") == "what? |yes")
        #expect(marked("a.b.c") == "a.b.c")
    }
    @Test func hyphensAllowABreakAfterThem() {
        #expect(marked("well-known") == "well-|known")
        #expect(marked("a - b") == "a |- |b" || marked("a - b") == "a - |b")
    }
    @Test func noBreakCharactersHoldTheirNeighbours() {
        #expect(marked("a\u{A0}b c") == "a\u{A0}b |c")
        #expect(marked("a\u{2060}b") == "a\u{2060}b")
    }
    @Test func numbersAndCurrencyStayTogether() {
        #expect(marked("$100 or 50%") == "$100 |or |50%")
        #expect(marked("3.14 is pi") == "3.14 |is |pi")
        #expect(marked("1,000,000 now") == "1,000,000 |now")
    }
    @Test func quotesDontStartOrEndALine() {
        #expect(marked("say \"hi\" now") == "say |\"hi\" |now")
    }
    @Test func ideographsBreakBetweenCharacters() {
        #expect(marked("日本語") == "日|本|語")
        #expect(marked("日本、語") == "日|本、|語")
        #expect(marked("ab日本") == "ab|日|本")
    }
    @Test func combiningMarksStayWithTheirBase() {
        #expect(marked("e\u{301} f") == "e\u{301} |f")
        #expect(marked("日\u{3099}本") == "日\u{3099}|本")
    }
    @Test func surrogatePairsAreCountedInUTF16() {
        let s = "😀 x"
        #expect(s.lineBreakOpportunities().first?.offset == 3)
    }
    @Test func zeroWidthSpaceAllowsABreak() {
        #expect(marked("ab\u{200B}cd") == "ab\u{200B}|cd")
    }
}
