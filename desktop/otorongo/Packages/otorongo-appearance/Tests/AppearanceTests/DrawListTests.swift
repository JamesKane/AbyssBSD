// SPDX-License-Identifier: BSD-2-Clause
//
// The draw-list grammar's edges: each test is a bug the review found.

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) @testable import Appearance

private func parse(_ body: String) throws -> DrawList {
    try #require(try DrawListFile(parsing: "list p\n" + body + "\nend\n")["p"])
}

private func refused(_ body: String) -> Bool {
    (try? DrawListFile(parsing: "list p\n" + body + "\nend\n")) == nil
}

private func eval(_ o: Operand, w: CGFloat = 10, h: CGFloat = 4) -> CGFloat {
    Painter(theme: emptyTheme, fonts: FontSet(families: [:], fallback: []), cg: bitmapContext(1, 1),
            ctx: DrawContext(rect: CGRect(x: 0, y: 0, width: w, height: h), state: [], label: "",
                             placeholder: "", parameters: [:], colors: [:])).eval(o)
}

private let emptyTheme = Theme(name: "t", colors: [:], metrics: [:], parameters: [:], families: [:], fontSize: 13,
                               lists: DrawListFile(lists: [:]), fontDirectories: [])

@Suite struct DrawListGrammarTests {
    @Test func crlfLinesParse() throws {
        let f = try DrawListFile(parsing: "list a\r\n  rect 0 0 w h\r\n  fill #000000\r\nend\r\nlist b\r\nend\r\n")
        #expect(f.lists.keys.sorted() == ["a", "b"])
        #expect(f["a"]?.steps.count == 2)
    }

    @Test func spacesInsideParenthesesAreAllowed() throws {
        let l = try parse("  rect (w - 2)/2 0 min(w, h) h")
        guard case .shape(.rect(let x, _, let w, _, _, _)) = l.steps[0].op else { Issue.record("not a rect"); return }
        #expect(eval(x) == 4)
        #expect(eval(w) == 4)
    }

    @Test func parenthesesInQuotesAreText() throws {
        let l = try parse("  text \"(\" 4 4")
        guard case .text(let t) = l.steps[0].op else { Issue.record("not text"); return }
        #expect(t.content == .literal("("))
    }

    @Test func numbersArePlainDecimals() {
        #expect(refused("  rect 0 0 1e3 h"))
        #expect(refused("  rect 0 0 w inf"))
        #expect(refused("  text \"a\" 0 0 tracking=nan"))
        #expect(refused("  text \"a\" 0 0 tracking=1e2"))
        #expect(refused("  rect 0 0 w h\n  stroke #000000 1 dash=2,x"))
        #expect(refused("  rect 0 0 w h\n  fill #000000/1e-1"))
        #expect(refused("  rect 0 0 ½ h"))
        #expect(!refused("  rect -.5 0. .25 h"))
    }

    @Test func normalCanBeListedWithOtherStates() throws {
        let l = try parse("  when normal,hover rect 0 0 w h\n  unless normal rect 0 0 1 1")
        #expect(l.steps[0].runs(in: []))
        #expect(l.steps[0].runs(in: .hover))
        #expect(!l.steps[0].runs(in: .pressed))
        #expect(!l.steps[1].runs(in: []), "unless normal skips the normal state")
        #expect(l.steps[1].runs(in: .pressed))
    }

    @Test func anUnknownStateIsRefused() throws {
        #expect(refused("  when presed rect 0 0 w h"))
        #expect(throws: DrawState.UnknownName.self) { try DrawState(names: ["presed"]) }
        #expect(try DrawState(names: ["pressed", "on"]) == [.pressed, .on])
    }

    @Test func coloursNest() throws {
        let l = try parse("  rect 0 0 w h\n  fill mix(rgb(1, 0, 0), shift(#000000, 0.1), 0.5)\n  fill rgb(1, 0, 0)/0.5\n  fill mix(a, b, 0.5)/0.25")
        guard case .fill(.solid(.mix(.literal, .shift, 0.5))) = l.steps[1].op else { Issue.record("nested mix"); return }
        guard case .fill(.solid(.alpha(.literal(let c), 0.5))) = l.steps[2].op else { Issue.record("rgb()/a"); return }
        #expect(c == Color(1, 0, 0))
        guard case .fill(.solid(.alpha(.mix(.token("a"), .token("b"), 0.5), 0.25))) = l.steps[3].op else {
            Issue.record("mix()/a"); return
        }
    }

    @Test func themeColoursNest() {
        let c = Color.parse("mix(mix(#000000, #ffffff, 0.5), #ffffff, 0.5)", lookup: { _ in nil })
        #expect(c != nil)
        #expect(Color.parse("0.5 0.5 1e-1", lookup: { _ in nil }) == nil)
    }

    @Test func framesMustNest() {
        #expect(refused("  push\n  layer\n  pop\n  endlayer"))
        #expect(refused("  pop"))
        #expect(refused("  push"))
        #expect(refused("  layer"))
        #expect(refused("  when pressed push\n  pop"))
        #expect(refused("  unless on endlayer"))
        #expect(!refused("  push\n  layer\n  endlayer\n  pop"))
    }

    @Test func blendIsResolvedWhenParsed() throws {
        let l = try parse("  push\n  blend sourceatop\n  pop")
        guard case .blend(.sourceAtop)? = l.steps[1].group else { Issue.record("blend"); return }
        #expect(refused("  push\n  blend sourceatopp\n  pop"))
    }

    @Test func textWithNoFontsDrawsNothing() throws {
        let l = try parse("  text \"Hi\" 0 8")
        let c = bitmapContext(8, 8)
        Painter(theme: emptyTheme, fonts: FontSet(families: [:], fallback: []), cg: c,
                ctx: DrawContext(rect: CGRect(x: 0, y: 0, width: 8, height: 8), state: [], label: "",
                                 placeholder: "", parameters: [:], colors: [:])).run(l)
    }

    @Test func aPartsColourIsReadInItsOwnSpace() throws {
        // Linear 0.5 is sRGB-encoded 0.735, not 0.5; a gray is three equal channels.
        let linear = try #require(CGColorSpace(name: CGColorSpace.linearSRGB))
        let comps: [CGFloat] = [0.5, 0.5, 0.5, 1]
        let c = Color(try #require(CGColor(colorSpace: linear, components: comps)))
        #expect(abs(c.r - 0.7354) < 0.001)
        let g = Color(CGColor(gray: 0.25, alpha: 0.5))
        #expect(g.r == g.g && g.g == g.b && g.a == 0.5)
        #expect(Color(CGColor(red: 0.25, green: 0.5, blue: 0.75, alpha: 1)) == Color(0.25, 0.5, 0.75))
    }

    @Test func hotspotMetricsAreReferences() throws {
        let f = try DrawListFile(parsing: "list cursor.x hotspot @hx 0\nend\n")
        #expect(f["cursor.x"]!.references.contains(.metric("hx")))
    }
}
