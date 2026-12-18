// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import SVGImport

private func svg(_ body: String, defs: String = "") -> String {
    """
    <?xml version="1.0"?>
    <svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
         xmlns:sodipodi="x" xmlns:inkscape="y" viewBox="0 0 48 48">
      <sodipodi:namedview id="base"/><metadata><rdf:RDF/></metadata>
      <defs>\(defs)</defs>
      \(body)
    </svg>
    """
}

private func list(_ body: String, defs: String = "", options: SVGImport.Options = .init()) throws -> String {
    try SVGImport.convert(named: "t", svg: svg(body, defs: defs), options: options).list
}

@Suite struct SVGImportTests {
    @Test func editorDataIsSkipped() throws {
        let l = try list("<rect width=\"48\" height=\"48\" fill=\"#ff0000\"/>")
        #expect(l.hasPrefix("list t\n  path w*0 h*0 w*1 h*0 w*1 h*1 w*0 h*1 close\n  fill rgba(1, 0, 0, 1)"))
    }

    @Test func gradientsInheritStopsThroughHref() throws {
        let defs = """
        <linearGradient id="base"><stop offset="0" stop-color="#000000"/><stop offset="1" stop-color="#ffffff"/></linearGradient>
        <linearGradient id="g" xlink:href="#base" x1="0" y1="0" x2="48" y2="0" gradientUnits="userSpaceOnUse"/>
        """
        let l = try list("<rect width=\"48\" height=\"48\" fill=\"url(#g)\"/>", defs: defs)
        #expect(l.contains("fill linear w*0 h*0 w*1 h*0 stops 0 rgba(0, 0, 0, 1) 1 rgba(1, 1, 1, 1)"))
    }

    @Test func gradientTransformMovesTheEndPoints() throws {
        let defs = """
        <linearGradient id="g" x1="0" y1="0" x2="24" y2="0" gradientUnits="userSpaceOnUse" gradientTransform="translate(24,12)">
          <stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient>
        """
        let l = try list("<rect width=\"48\" height=\"48\" fill=\"url(#g)\"/>", defs: defs)
        #expect(l.contains("fill linear w*0.5 h*0.25 w*1 h*0.25"))
    }

    @Test func evenOddFillsAreMarked() throws {
        let l = try list("<path d=\"M0 0 H48 V48 H0 Z M12 12 H36 V36 H12 Z\" style=\"fill:#000;fill-rule:evenodd\"/>")
        #expect(l.contains("fill rgba(0, 0, 0, 1) evenodd"))
    }

    @Test func groupOpacityMultipliesIn() throws {
        let l = try list("<g opacity=\"0.5\"><rect width=\"48\" height=\"48\" fill=\"#fff\" fill-opacity=\"0.5\"/></g>")
        #expect(l.contains("fill rgba(1, 1, 1, 0.25)"))
    }

    @Test func clipMaskAndTextAreRefusedByName() {
        #expect(throws: SVGImportError.self) { try list("<rect width=\"4\" height=\"4\" clip-path=\"url(#c)\"/>") }
        #expect(throws: SVGImportError.self) { try list("<rect width=\"4\" height=\"4\" mask=\"url(#m)\"/>") }
        #expect(throws: SVGImportError.self) { try list("<text>hi</text>") }
        #expect(throws: SVGImportError.self) { try list("<rect width=\"4\" height=\"4\" fill=\"url(#nope)\"/>") }
    }

    @Test func filtersAreRefusedUnlessSkipped() throws {
        let body = "<path d=\"M0 0 H4 V4 Z\" style=\"filter:url(#blur)\"/><rect width=\"4\" height=\"4\"/>"
        #expect(throws: SVGImportError.self) { try list(body) }
        let r = try SVGImport.convert(named: "t", svg: svg(body), options: .init(filters: .skip))
        #expect(r.warnings.count == 1)
        #expect(r.list.components(separatedBy: "\n  fill").count == 2, "only the rect is left")
    }

    @Test func roundJoinsAndCapsInheritSeparately() throws {
        let l = try list("<g stroke-linejoin=\"round\"><path d=\"M0 0 L4 4\" stroke=\"#000\" fill=\"none\" stroke-linejoin=\"miter\"/></g>")
        #expect(!l.contains("round"))
        let r = try list("<g stroke-linecap=\"round\"><path d=\"M0 0 L4 4\" stroke=\"#000\" fill=\"none\"/></g>")
        #expect(r.contains(" round"))
    }

    @Test func theAquaPassWrapsTheBodyInOneLayer() throws {
        let l = try list("<rect width=\"48\" height=\"48\" fill=\"#00f\"/><circle cx=\"24\" cy=\"24\" r=\"4\" fill=\"#fff\"/>",
                         options: .init(aqua: true))
        let lines = l.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }
        #expect(lines[1].hasPrefix("layer shadow rgba(0, 0, 0,"))
        #expect(lines.last(where: { $0 != "end" }) == "endlayer")
        #expect(lines.contains("blend sourceatop"))
        #expect(!lines.contains { $0.hasPrefix("and ") }, "no silhouette copy of the paths")
        #expect(l.components(separatedBy: "path ").count == 3, "each source path once")
    }
}

@Suite struct SVGGridTests {
    @Test func aGridWritesIntegersUnderAScale() throws {
        let r = try SVGImport.convert(named: "t", svg: """
            <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><rect x="12" width="24" height="48" fill="#ff0000" fill-opacity="0.5"/></svg>
            """, options: .init(grid: 1000))
        #expect(r.list.contains("  push\n  scale w/1000 h/1000\n  path 250 0 750 0 750 1000 250 1000 close\n  fill #ff0000/0.5\n  pop"))
    }
}

/// Each test is a bug the review found.
@Suite struct SVGStrictnessTests {
    @Test func numbersAfterZAreAnErrorNotALoop() throws {
        #expect(throws: SVGImportError.self) { try list("<path d=\"M0 0 L5 5 L5 0 Z 1 1\"/>") }
        #expect(throws: SVGImportError.self) { try list("<path d=\"M0 0 L5 5Z#\"/>") }
        _ = try list("<path d=\"M0 0 L5 5 L5 0 Z M1 1 L2 2 Z\"/>")
    }

    @Test func aNumberThatIsNotFiniteIsRefused() {
        #expect(throws: SVGImportError.self) { try list("<path d=\"M0 0 L1e999 5\"/>") }
        #expect(throws: SVGImportError.self) { try list("<polygon points=\"0,0 1e999,0 1,1\"/>") }
        // Finite, but overflowing once transformed.
        #expect(throws: SVGImportError.self) {
            try list("<g transform=\"scale(1e300)\"><path d=\"M0 0 L1e300 5 L4 4\"/></g>")
        }
    }

    @Test func pathDataMayHoldCRLFAndUpperCaseExponents() throws {
        let l = try list("<path d=\"M0 0\r\nL4.8E1 0\r\nL48 48 Z\"/>")
        #expect(l.contains("path w*0 h*0 w*1 h*0 w*1 h*1 close"))
    }

    @Test func entitiesAreUnescapedOnce() {
        #expect(XMLReader.unescape(Array("a&amp;lt;b&quot;".utf8)[...]) == "a&lt;b\"")
        #expect(XMLReader.unescape(Array("plain".utf8)[...]) == "plain")
    }

    @Test func lengthsInRelativeUnitsAreRefusedAbsoluteOnesConverted() throws {
        #expect(throws: SVGImportError.self) { try list("<rect width=\"2em\" height=\"4\"/>") }
        #expect(throws: SVGImportError.self) { try list("<rect width=\"50%\" height=\"4\"/>") }
        let l = try list("<path d=\"M0 0 L48 0\" stroke=\"#000\" fill=\"none\" stroke-width=\"36pt\"/>")
        #expect(l.contains("stroke rgba(0, 0, 0, 1) w*1"), "36 pt is 48 px, the whole width")
    }

    @Test func badValuesAreRefusedNotDefaulted() throws {
        func stops(_ offset: String, _ color: String) -> String {
            "<linearGradient id=\"g\"><stop offset=\"\(offset)\" stop-color=\"\(color)\"/><stop offset=\"1\" stop-color=\"#fff\"/></linearGradient>"
        }
        let body = "<rect width=\"48\" height=\"48\" fill=\"url(#g)\"/>"
        #expect(throws: SVGImportError.self) { try list(body, defs: stops("x", "#000")) }
        #expect(throws: SVGImportError.self) { try list(body, defs: stops("0", "#zzz")) }
        #expect(throws: SVGImportError.self) { try list("<rect width=\"4\" height=\"4\" fill-opacity=\"half\"/>") }
        #expect(throws: SVGImportError.self) { try list("<polygon points=\"0,0 4,x 4,4\"/>") }
        _ = try list(body, defs: stops("50%", "#000"))
    }

    @Test func rgbIsStrictAndClamped() throws {
        #expect(throws: SVGImportError.self) { try list("<rect width=\"48\" height=\"48\" fill=\"rgb(1,x,3)\"/>") }
        let l = try list("<rect width=\"48\" height=\"48\" fill=\"rgb(300,0,-5)\"/>")
        #expect(l.contains("fill rgba(1, 0, 0, 1)"))
    }

    @Test func numberListsTakeEveryForm() throws {
        #expect(try numbers("1,2 3-4 .5.5 1E2 -1e-1") == [1, 2, 3, -4, 0.5, 0.5, 100, -0.1])
        #expect(throws: SVGImportError.self) { try numbers("1 two 3") }
    }
}
