// SPDX-License-Identifier: BSD-2-Clause
//
// refcheck's engine on tiny synthetic images (milliseconds each).

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics
@testable import RefCheckCore

/// 20×10 white with a black bar at x 5..<9 (full height).
private func bar(at x0: Int = 5, width: Int = 4, color: RGB = .black) -> Raster {
    Raster(width: 20, height: 10).fill(PixelRect(x: x0, y: 0, w: width, h: 10), color)
}

@Suite struct CompareTests {
    @Test func identicalImagesPass() throws {
        let r = try Compare.run(reference: bar(), render: bar(),
                                CompareRequest(scanLines: [ScanLine(.row, 5)], samples: [Sample(x: 6, y: 5)]))
        #expect(r.passed, "\(r.reasons)")
        #expect(r.edges[0].pairs.map { [$0.0, $0.1] } == [[5, 5], [9, 9]])
        #expect(r.differingFraction == 0)
    }

    /// One edge missing from a dense run is one missing edge, not a cascade
    /// of "moved" edges: same positions pair first (PHASE3 §12 review).
    @Test func aMissingEdgeInADenseRunIsReportedAlone() {
        let r = Compare.pair([1, 2, 3, 6, 7, 17], [2, 3, 6, 7], within: 1, line: ScanLine(.row, 9))
        #expect(r.missing == [1, 17])
        #expect(r.pairs.allSatisfy { $0.0 == $0.1 })
        #expect(r.extra.isEmpty)
    }

    @Test func aOnePixelShiftIsAGeometryDelta() throws {
        let r = try Compare.run(reference: bar(at: 5), render: bar(at: 6), CompareRequest(scanLines: [ScanLine(.row, 5)]))
        #expect(!r.passed)
        #expect(r.edges[0].maxDelta == 1)
        #expect(r.reasons.contains { $0.hasPrefix("geometry: row 5: edge moved") })
    }

    @Test func aColourChangeIsMeasuredInOKLab() throws {
        // +16 in red on mid-grey is about ΔE 2.4 (OKLab ×100): over the fill
        // bar (2.0), under the gradient bar (3.0).
        let ref = bar(color: RGB(0x80, 0x80, 0x80)), ren = bar(color: RGB(0x90, 0x80, 0x80))
        let r = try Compare.run(reference: ref, render: ren, CompareRequest(samples: [Sample(x: 6, y: 5)]))
        let d = r.samples[0].deltaE
        #expect(d > 2.2 && d < 2.6, "ΔE \(d)")
        #expect(r.reasons.contains { $0.hasPrefix("colour: (6,5) #808080 vs #908080") })
        let g = try Compare.run(reference: ref, render: ren, CompareRequest(samples: [Sample(x: 6, y: 5, gradient: true)]))
        #expect(g.passed)
        #expect(OKLab.deltaE(.white, .black) > 99 && OKLab.deltaE(.white, .black) < 101)
    }

    @Test func anExtraBlobIsFound() throws {
        let ren = bar().fill(PixelRect(x: 14, y: 2, w: 3, h: 3), .black)
        let r = try Compare.run(reference: bar(), render: ren, CompareRequest())
        #expect(r.regions == [Region(bounds: PixelRect(x: 14, y: 2, w: 3, h: 3), area: 9)])
        #expect(!r.passed)
        let speck = bar().fill(PixelRect(x: 14, y: 2, w: 1, h: 1), .black)
        #expect(try Compare.run(reference: bar(), render: speck, CompareRequest()).passed, "below the area threshold")
    }

    @Test func masksAreHonoured() throws {
        let ren = bar(at: 6).fill(PixelRect(x: 14, y: 2, w: 3, h: 3), .black)
        let req = CompareRequest(scanLines: [ScanLine(.row, 5)], samples: [Sample(x: 15, y: 3)],
                                 masks: [PixelRect(x: 3, y: 0, w: 17, h: 10)])
        let r = try Compare.run(reference: bar(at: 5), render: ren, req)
        #expect(r.passed, "\(r.reasons)")
    }

    @Test func samplesAndLinesOffTheImageFail() throws {
        let r = try Compare.run(reference: bar(), render: bar(),
                                CompareRequest(scanLines: [ScanLine(.row, 99)], samples: [Sample(x: -1, y: 0)]))
        #expect(!r.passed)
        #expect(r.reasons.count == 2, "\(r.reasons)")
    }

    @Test func pixelRectsAreStrict() {
        #expect(PixelRect("1,2,3,4") == PixelRect(x: 1, y: 2, w: 3, h: 4))
        #expect(PixelRect("1,2,x,3,4") == nil)
        #expect(PixelRect("1,2,3") == nil)
        #expect(integers("3,x") == nil)
    }

    @Test func hexRoundTrips() {
        #expect(RGB(hex: "#0a1B2c") == RGB(0x0a, 0x1b, 0x2c))
        #expect(RGB(0x0a, 0x1b, 0x2c).hex == "#0a1b2c")
        #expect(RGB(hex: "#0a1b2") == nil && RGB(hex: "#0a1b2g") == nil)
    }

    @Test func differentSizesAreRefused() {
        #expect(throws: RefCheckError.self) {
            try Compare.run(reference: Raster(width: 2, height: 2), render: Raster(width: 3, height: 2), CompareRequest())
        }
    }

    @Test func columnsWorkLikeRows() throws {
        let a = Raster(width: 10, height: 20).fill(PixelRect(x: 0, y: 5, w: 10, h: 4), .black)
        let b = Raster(width: 10, height: 20).fill(PixelRect(x: 0, y: 7, w: 10, h: 4), .black)
        let r = try Compare.run(reference: a, render: b, CompareRequest(scanLines: [ScanLine(.column, 3)]))
        #expect(r.edges[0].maxDelta == 2)
    }
}

@Suite struct ImageTests {
    @Test func pngRoundTripsAndCropsTopLeft() throws {
        let r = bar()
        let url = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("refcheck-\(getpid()).png")
        defer { try? FileManager.default.removeItem(at: url) }
        try r.writePNG(to: url)
        #expect(try Raster.load(png: url) == r)
        #expect(r.cropped(to: PixelRect(x: 5, y: 0, w: 1, h: 1))?[0, 0] == .black)
        #expect(r.cropped(to: PixelRect(x: 19, y: 0, w: 2, h: 1)) == nil)
    }

    @Test func picturesHaveTheExpectedShapes() {
        let s = Compare.sideBySide(bar(), bar(at: 6))
        #expect(s.width == 20 * 3 + 8 && s.height == 10)
        #expect(Compare.heatMap(bar(), bar())[6, 5] == .black)
        #expect(Compare.overlay(bar(), bar(at: 9))[5, 5] == RGB(127, 127, 127))
    }
}

/// A fake part renderer: fills the rect with a colour named by the part.
private struct FillParts: PartRendering {
    func draw(part: String, spec: PartSpec, size: String, in rect: CGRect, context: CGContext) throws {
        guard let c = RGB(hex: part) else { throw RefCheckError.usage("no colour \(part)") }
        context.setFillColor(red: CGFloat(c.r) / 255, green: CGFloat(c.g) / 255, blue: CGFloat(c.b) / 255, alpha: 1)
        context.fill(rect)
    }
    func partNames() -> [String] { [] }
}

private struct NoText: TextRendering {
    func draw(text: String, role: String, size: CGFloat, baseline: CGPoint, color: CGColor, context: CGContext) throws {
        context.setFillColor(color)
        context.fill(CGRect(x: baseline.x, y: baseline.y, width: 1, height: 1))   // one dot at the baseline
    }
}

@Suite struct RecipeTests {
    private let plist = """
    <?xml version="1.0" encoding="UTF-8"?>
    <plist version="1.0"><dict>
      <key>reference</key><string>test</string>
      <key>width</key><integer>20</integer><key>height</key><integer>10</integer>
      <key>items</key><array>
        <dict><key>part</key><string>#000000</string><key>state</key><array><string>default</string></array>
              <key>rect</key><array><integer>5</integer><integer>0</integer><integer>4</integer><integer>10</integer></array></dict>
        <dict><key>text</key><string>x</string><key>size</key><real>13</real>
              <key>baseline</key><array><integer>15</integer><integer>8</integer></array>
              <key>color</key><string>#ff0000</string></dict>
      </array>
      <key>rows</key><array><integer>5</integer></array>
      <key>samples</key><array><array><integer>6</integer><integer>5</integer></array></array>
      <key>masks</key><array><array><integer>14</integer><integer>6</integer><integer>3</integer><integer>3</integer></array></array>
    </dict></plist>
    """

    @Test func aRecipeParses() throws {
        let r = try SceneRecipe(plist: Data(plist.utf8))
        #expect(r.reference == "test" && r.width == 20 && r.items.count == 2)
        #expect(r.items[0] == .part(name: "#000000", state: PartSpec(states: ["default"]), size: "regular",
                                    rect: PixelRect(x: 5, y: 0, w: 4, h: 10)))
        #expect(r.request.scanLines == [ScanLine(.row, 5)] && r.request.masks.count == 1)
    }

    @Test func aRecipeRendersInImageCoordinates() throws {
        let r = try SceneRecipe(plist: Data(plist.utf8))
        let img = try r.render(width: 20, height: 10, reference: nil, parts: FillParts(), text: NoText())
        #expect(img[6, 0] == .black && img[6, 9] == .black && img[4, 5] == .white)
        // The text hook got baseline y = 8 from the top, i.e. y-up 2: the dot is in row 7 from the top.
        #expect(img[15, 7] == RGB(255, 0, 0))
        let result = try Compare.run(reference: bar(), render: img, r.request)
        #expect(result.passed, "\(result.reasons)")
    }

    @Test func badRecipesSaySo() {
        #expect(throws: RefCheckError.self) { try SceneRecipe(plist: Data("<plist><dict/></plist>".utf8)) }
        // A key of the wrong type is an error, never an empty list.
        for (from, to) in [("<key>rows</key><array><integer>5</integer></array>", "<key>rows</key><string>5</string>"),
                           ("<key>items</key><array>", "<key>items</key><dict/><key>x</key><array>"),
                           ("<array><integer>6</integer><integer>5</integer></array></array>",
                            "<array><integer>6</integer><integer>5</integer><string>grad</string></array></array>"),
                           ("<array><string>default</string></array>", "<array><string>r=x</string></array>")] {
            let bad = plist.replacingOccurrences(of: from, with: to)
            #expect(bad != plist)
            #expect(throws: RefCheckError.self, "\(to)") { try SceneRecipe(plist: Data(bad.utf8)) }
        }
    }

    @Test func aRecipeEqualsItselfOnlyWithTheSameAcceptances() throws {
        var a = try SceneRecipe(plist: Data(plist.utf8))
        let b = a
        #expect(a == b)
        a.request.accepted = [Acceptance(rect: PixelRect(x: 0, y: 0, w: 1, h: 1), record: "r", because: "x")]
        #expect(a != b)
    }

    private static let live = """
    <plist><dict>
      <key>reference</key><string>test</string>
      <key>background</key><string>#336699</string>
      <key>live</key><dict>
        <key>windows</key><array>
          <dict><key>frame</key><array><integer>14</integer><integer>0</integer><integer>200</integer><integer>150</integer></array>
                <key>color</key><string>#ff0000</string><key>title</key><string>Back, then</string></dict>
          <dict><key>frame</key><array><integer>40</integer><integer>30</integer><integer>120</integer><integer>80</integer></array>
                <key>title</key><string>Front</string></dict>
        </array>
        <key>active</key><integer>0</integer>
      </dict>
    </dict></plist>
    """

    /// A live screen (PHASE2 P2.12) parses into oto-livescene's arguments.
    @Test func aLiveRecipeBecomesLiveSceneArguments() throws {
        let r = try SceneRecipe(plist: Data(Self.live.utf8))
        let live = try #require(r.live)
        #expect(r.items.isEmpty && r.desktop == RGB(0x33, 0x66, 0x99))
        #expect(live.active == 0 && live.windows.count == 2 && live.windows[1].color == .white)
        #expect(live.arguments(width: 300, height: 200, desktop: r.desktop, out: "/x.png") == [
            "--width", "300", "--height", "200", "--desktop", "#336699", "--out", "/x.png",
            "--window", "14,0,200,150,#ff0000,Back, then", "--window", "40,30,120,80,#ffffff,Front",
            "--active", "0"])
    }

    @Test func badLiveRecipesSaySo() {
        let items = "<key>items</key><array><dict><key>part</key><string>x</string><key>rect</key><array>"
            + "<integer>0</integer><integer>0</integer><integer>1</integer><integer>1</integer></array></dict></array>"
        for (from, to) in [("<key>active</key><integer>0</integer>", "<key>active</key><integer>2</integer>"),
                           ("<integer>150</integer>", "<integer>20</integer>"),
                           ("<string>#ff0000</string>", "<string>red</string>"),
                           ("<key>live</key>", items + "<key>live</key>")] {
            let bad = Self.live.replacingOccurrences(of: from, with: to)
            #expect(bad != Self.live, "\(from)")
            #expect(throws: RefCheckError.self, "\(to)") { try SceneRecipe(plist: Data(bad.utf8)) }
        }
    }

    /// An AppKit app's windows (PHASE3 P3.10) and a crop.
    @Test func aLiveAppRecipeNamesTheAppAndACrop() throws {
        let app = "<key>app</key><dict><key>product</key><string>RefCheckApp</string>"
            + "<key>scene</key><string>aboutgui</string></dict><key>active</key>"
        let crop = "<key>crop</key><array><integer>1</integer><integer>2</integer><integer>3</integer>"
            + "<integer>4</integer></array><key>live</key>"
        let text = Self.live.replacingOccurrences(of: "<key>active</key>", with: app)
            .replacingOccurrences(of: "<key>live</key>", with: crop)
        let r = try SceneRecipe(plist: Data(text.utf8))
        let live = try #require(r.live)
        #expect(live.app == SceneRecipe.Live.App(product: "RefCheckApp", scene: "aboutgui"))
        #expect(r.crop == PixelRect(x: 1, y: 2, w: 3, h: 4))
        #expect(live.arguments(width: 300, height: 200, desktop: r.desktop, out: "/x.png", appPath: "/b/RefCheckApp")
            .suffix(4) == ["--app", "/b/RefCheckApp", "--scene", "aboutgui"])
        // A product is a name, never a path.
        let path = text.replacingOccurrences(of: "<string>RefCheckApp</string>", with: "<string>../x</string>")
        #expect(throws: RefCheckError.self) { try SceneRecipe(plist: Data(path.utf8)) }
    }

    @Test func partSpecsReadParameters() throws {
        let s = try PartSpec(["default", "label=OK", "r=7"])
        #expect(s == PartSpec(states: ["default"], label: "OK", parameters: ["r": 7]))
        #expect(throws: RefCheckError.self) { try PartSpec(["r=inf"]) }
    }
}

@Suite struct RecordTests {
    @Test func theRecordStatesTheVerdictAndNumbers() throws {
        let r = try Compare.run(reference: bar(at: 5), render: bar(at: 6),
                                CompareRequest(scanLines: [ScanLine(.row, 5)], samples: [Sample(x: 7, y: 5)]))
        let md = Record.markdown(RecordInfo(name: "t", reference: "power-1", crop: PixelRect(x: 1, y: 2, w: 3, h: 4),
                                            date: "2026-11-27", gitHash: "abc1234", deviations: ["font: substitute"]), r)
        #expect(md.contains("**FAIL**") && md.contains("`power-1`, crop 1,2,3,4") && md.contains("git `abc1234`"))
        #expect(md.contains("| row 5 | 5→6 9→10 |") && md.contains("- font: substitute"))
    }
}

@Test func reRecordingKeepsTheDeviations() {
    let old = "# x\n\n## Verdict\n\nFAIL\n\n## Deviations (deliberate)\n\n- font: substitute\n- corner 1 px\n"
    #expect(Record.deviationsSection(of: old) == "- font: substitute\n- corner 1 px")
    #expect(Record.deviationsSection(of: "## Deviations (deliberate)\n\nNone recorded.\n") == nil)
}

@Test func anAcceptedRegionTurnsItsDifferenceIntoAnAcceptedOneOnly() throws {
    var ref = Raster(width: 20, height: 10, fill: .white)
    var ren = Raster(width: 20, height: 10, fill: .white)
    for y in 2..<6 { for x in 2..<6 { ren[x, y] = RGB(0, 0, 0) } }       // inside the accepted rect
    for y in 2..<6 { for x in 14..<18 { ren[x, y] = RGB(0, 0, 0) } }     // outside it
    _ = ref
    var req = CompareRequest()
    req.accepted = [Acceptance(rect: PixelRect(x: 0, y: 0, w: 10, h: 10), record: "r", because: "known")]
    req.tolerances.regionMinArea = 1
    let r = try Compare.run(reference: ref, render: ren, req)
    #expect(r.acceptedReasons.count == 1)
    #expect(r.reasons.count == 1, "the blob outside the region still fails")
    #expect(!r.passed)
    ref = ren
    #expect(try Compare.run(reference: ref, render: ren, req).exact)
}
