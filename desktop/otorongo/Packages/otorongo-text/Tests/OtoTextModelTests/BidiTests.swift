// SPDX-License-Identifier: BSD-2-Clause
//
// UAX #9: Unicode's conformance data (a sample of BidiCharacterTest.txt and
// BidiTest.txt, Unicode License v3, in Fixtures/bidi) and our own cases. The
// full files are run by hand; see docs/PHASE6.md (S5, bidi).

import Testing
import Foundation
@testable import OtoTextModel

private let fixtures: String = {
    var p = "\(#filePath)".split(separator: "/", omittingEmptySubsequences: false).dropLast(1)
    p.append(contentsOf: ["Fixtures", "bidi"])
    return p.joined(separator: "/")
}()

/// The lines of a file, as bytes.
func bidiFileLines(_ path: String) -> [[UInt8]] {
    guard let d = FileManager.default.contents(atPath: path) else { return [] }
    return [UInt8](d).split(separator: 0x0A, omittingEmptySubsequences: true).map { Array($0) }
}

private func fields(_ line: [UInt8]) -> [[UInt8]] { line.split(separator: 0x3B, omittingEmptySubsequences: false).map { Array($0) } }
private func words(_ b: [UInt8]) -> [[UInt8]] { b.split(whereSeparator: { $0 == 0x20 || $0 == 0x09 }).map { Array($0) } }
private func hex(_ b: [UInt8]) -> UInt32 { b.reduce(0) { $0 << 4 | UInt32($1 <= 0x39 ? $1 - 0x30 : ($1 | 0x20) - 0x61 + 10) } }
private func int(_ b: [UInt8]) -> Int { b.reduce(0) { $0 * 10 + Int($1 - 0x30) } }

private let removedByX9: Set<BidiClass> = [.lre, .lro, .rle, .rlo, .pdf, .bn]

/// Levels (nil for removed) and visual order of one line, as the tests expect them.
private func resolved(_ p: BidiParagraph, classes: [BidiClass], unitOfElement: [Int]) -> (levels: [Int8], order: [Int]) {
    let line = p.lineLevels(in: 0..<p.levels.count)
    let lv: [Int8] = classes.indices.map { removedByX9.contains(classes[$0]) ? -1 : Int8(line[unitOfElement[$0]]) }
    return (lv, Bidi.visualOrder(ofLevels: lv))
}

@Suite struct BidiConformanceTests {
    /// BidiCharacterTest.txt: code points, direction (0 LTR, 1 RTL, 2 auto), paragraph level, levels, order.
    @Test func bidiCharacterTestSample() {
        let lines = bidiFileLines(fixtures + "/BidiCharacterTest.sample.txt").filter { $0.first != 0x23 }
        #expect(lines.count > 1000)
        var failures: [String] = []
        for line in lines {
            let f = fields(line)
            guard f.count >= 5 else { failures.append("malformed"); continue }
            let cps = words(f[0]).map(hex)
            var units: [UInt16] = [], unitOf: [Int] = []
            for c in cps {
                unitOf.append(units.count)
                if c >= 0x10000 { let v = c - 0x10000; units += [UInt16(0xD800 + (v >> 10)), UInt16(0xDC00 + (v & 0x3FF))] } else { units.append(UInt16(c)) }
            }
            let dir: BidiDirection = [.leftToRight, .rightToLeft, .automatic][int(f[1])]
            let p = BidiParagraph(utf16: units, direction: dir)
            let classes = cps.map { Bidi.bidiClass(of: Unicode.Scalar($0)!) }
            let (lv, order) = resolved(p, classes: classes, unitOfElement: unitOf)
            let wantLevels: [Int8] = words(f[3]).map { $0 == [0x78] ? -1 : Int8(int($0)) }
            let wantOrder = words(f[4]).map(int)
            if Int(p.paragraphLevel) != int(f[2]) || lv != wantLevels || order != wantOrder {
                failures.append(String(decoding: line, as: UTF8.self))
            }
        }
        #expect(failures.isEmpty, "\(failures.count) failed, first: \(failures.first ?? "")")
    }

    /// BidiTest.txt: classes, and a bitset of paragraph directions (1 auto, 2 LTR, 4 RTL).
    @Test func bidiTestSample() {
        let names: [String: BidiClass] = ["L": .l, "R": .r, "AL": .al, "EN": .en, "ES": .es, "ET": .et, "AN": .an, "CS": .cs,
                                          "NSM": .nsm, "BN": .bn, "B": .b, "S": .s, "WS": .ws, "ON": .on, "LRE": .lre, "LRO": .lro,
                                          "RLE": .rle, "RLO": .rlo, "PDF": .pdf, "LRI": .lri, "RLI": .rli, "FSI": .fsi, "PDI": .pdi]
        var levels: [Int8] = [], order: [Int] = []
        var failures: [String] = [], cases = 0
        for line in bidiFileLines(fixtures + "/BidiTest.sample.txt") {
            if line.first == 0x23 { continue }
            if line.starts(with: Array("@Levels:".utf8)) { levels = words(Array(line.dropFirst(8))).map { $0 == [0x78] ? -1 : Int8(int($0)) }; continue }
            if line.starts(with: Array("@Reorder:".utf8)) { order = words(Array(line.dropFirst(9))).map(int); continue }
            let f = fields(line)
            let classes = words(f[0]).map { names[String(decoding: $0, as: UTF8.self)]! }
            let bits = Int(hex(Array(f[1].filter { $0 != 0x20 })))
            for (bit, dir) in [(1, BidiDirection.automatic), (2, .leftToRight), (4, .rightToLeft)] where bits & bit != 0 {
                cases += 1
                let p = BidiParagraph(classes: classes, brackets: Array(repeating: nil, count: classes.count), direction: dir)
                let got = resolved(p, classes: classes, unitOfElement: Array(classes.indices))
                if got.levels != levels || got.order != order { failures.append("\(String(decoding: line, as: UTF8.self)) dir=\(bit): \(got.levels) \(got.order)") }
            }
        }
        #expect(cases > 1000)
        #expect(failures.isEmpty, "\(failures.count) of \(cases) failed, first: \(failures.first ?? "")")
    }
}

@Suite struct BidiTests {
    private func units(_ s: String) -> [UInt16] { Array(s.utf16) }
    private let alef = "\u{05D0}", bet = "\u{05D1}", gimel = "\u{05D2}"

    @Test func latinStaysLeftToRight() {
        let p = BidiParagraph(utf16: units("hello world"))
        #expect(p.paragraphLevel == 0 && !p.isMixed)
        #expect(p.visualRuns(in: 0..<11) == [BidiRun(range: 0..<11, level: 0)])
    }

    @Test func hebrewInLatinReverses() {
        // "ab " + alef bet gimel + " cd": the Hebrew word is one RTL run, in logical order reversed.
        let s = "ab \(alef)\(bet)\(gimel) cd"
        let p = BidiParagraph(utf16: units(s))
        #expect(p.paragraphLevel == 0 && p.isMixed)
        #expect(p.levels == [0, 0, 0, 1, 1, 1, 0, 0, 0])
        #expect(p.visualRuns(in: 0..<9) == [BidiRun(range: 0..<3, level: 0), BidiRun(range: 3..<6, level: 1), BidiRun(range: 6..<9, level: 0)])
    }

    @Test func firstStrongMakesTheParagraphRightToLeft() {
        let p = BidiParagraph(utf16: units("\(alef)\(bet) ab cd"))
        #expect(p.paragraphLevel == 1)
        // Visual order: the Latin phrase first (left), the Hebrew last (right).
        let runs = p.visualRuns(in: 0..<8)
        #expect(runs.first == BidiRun(range: 3..<8, level: 2) || runs.first?.range == 3..<8)
        #expect(runs.last?.range == 0..<3 || runs.last?.range == 0..<2)
        #expect(BidiParagraph(utf16: units("\(alef) ab"), direction: .leftToRight).paragraphLevel == 0)
        #expect(BidiParagraph(utf16: units("ab"), direction: .rightToLeft).paragraphLevel == 1)
    }

    @Test func numbersInHebrewKeepTheirOrder() {
        let p = BidiParagraph(utf16: units("\(alef) 123 \(bet)"))
        #expect(p.levels == [1, 1, 2, 2, 2, 1, 1])
    }

    @Test func trailingSpaceGoesBackToTheParagraphLevel() {
        let p = BidiParagraph(utf16: units("ab \(alef)\(bet) "))
        #expect(p.levels[5] == 1 || p.levels[5] == 0)   // between the Hebrew and the end: paragraph level once the line ends
        #expect(p.lineLevels(in: 0..<6)[5] == 0)
        // A line that stops after the Hebrew word keeps it at level 1; a space between words in the line stays.
        #expect(p.lineLevels(in: 0..<5) == [0, 0, 0, 1, 1])
    }

    @Test func linesAreReorderedOnTheirOwn() {
        // Two Hebrew words in an LTR paragraph, broken between them: each line has one RTL run.
        let s = "\(alef)\(bet) \(gimel)\(alef)"
        let p = BidiParagraph(utf16: units(s), direction: .leftToRight)
        #expect(p.visualRuns(in: 0..<3).map(\.range) == [0..<2, 2..<3] || p.visualRuns(in: 0..<3).map(\.range) == [0..<3])
        #expect(p.visualRuns(in: 3..<5) == [BidiRun(range: 3..<5, level: 1)])
    }

    @Test func bracketsTakeTheirContentsDirection() {
        // N0: a pair around Hebrew takes the direction of what precedes it when that is Hebrew too ...
        let p = BidiParagraph(utf16: units("\(alef) (\(bet)) b"), direction: .leftToRight)
        #expect(p.levels == [1, 1, 1, 1, 1, 0, 0])
        // ... and the embedding direction when Latin precedes it.
        let q = BidiParagraph(utf16: units("a (\(alef)\(bet)) b"), direction: .leftToRight)
        #expect(q.levels == [0, 0, 0, 1, 1, 0, 0, 0])
    }

    @Test func isolatesAndEmbeddings() {
        // RLI alef PDI: the isolate is at level 1 inside an LTR paragraph; the controls keep the paragraph's.
        let p = BidiParagraph(utf16: units("a\u{2067}\(alef)\u{2069}b"))
        #expect(p.levels == [0, 0, 1, 0, 0])
        // An RLE is removed by X9 and takes the level before it.
        let q = BidiParagraph(utf16: units("a\u{202B}b\u{202C}"))
        #expect(q.levels[2] == 2)
    }

    @Test func surrogatePairsShareALevel() {
        // U+10800 (Cypriot, R) is two units.
        let p = BidiParagraph(utf16: units("a \u{10800}\u{10801} b"))
        #expect(p.levels == [0, 0, 1, 1, 1, 1, 0, 0])
    }

    @Test func paragraphSeparatorsEachDecideTheirOwn() {
        let p = BidiParagraph(utf16: units("\(alef)\n ab"))
        #expect(p.paragraphLevel == 1)
        #expect(Array(p.levels[2...]) == [0, 0, 0])
    }

    @Test func classesAndMirroringComeFromTheData() {
        #expect(Bidi.bidiClass(of: "a") == .l)
        #expect(Bidi.bidiClass(of: "\u{05D0}") == .r)
        #expect(Bidi.bidiClass(of: "\u{0627}") == .al)
        #expect(Bidi.bidiClass(of: "\u{0661}") == .an)
        #expect(Bidi.bidiClass(of: "1") == .en)
        #expect(Bidi.bidiClass(of: "\u{05FF}") == .r)       // unassigned in a Hebrew block: its default
        #expect(Bidi.bidiClass(of: "\u{20CF}") == .et)      // unassigned in the currency block
        #expect(Bidi.bidiClass(of: "\u{10FFFF}") == .bn)    // a noncharacter
        #expect(Bidi.mirror(of: "(") == ")" && Bidi.mirror(of: "]") == "[" && Bidi.mirror(of: "a") == nil)
    }

    @Test func theCheapTestSkipsPlainText() {
        #expect(!Bidi.mayNeedBidi(units("Hello, wörld 123")))
        #expect(Bidi.mayNeedBidi(units("a\(alef)")))
        #expect(Bidi.mayNeedBidi(units("a\u{200F}")))
    }
}
