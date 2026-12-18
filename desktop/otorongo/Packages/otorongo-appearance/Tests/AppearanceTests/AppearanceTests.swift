// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) @testable import Appearance

private func context(_ w: Int, _ h: Int) -> CGContext { bitmapContext(w, h) }

/// Pixels with any alpha, read straight from the context's memory (BGRA).
private func ink(_ c: CGContext) -> Int {
    c.flush()
    let p = c.data!.assumingMemoryBound(to: UInt8.self)
    var n = 0
    for y in 0..<c.height { for x in 0..<c.width where p[y * c.bytesPerRow + x * 4 + 3] > 0 { n += 1 } }
    return n
}

@Suite struct ThemeTests {
    @Test func theBundledThemeLoadsAndChecks() throws {
        let t = try Theme.load(from: try #require(Appearance.bundledTheme()))
        #expect(t.name == "Aqua")
        #expect(t.partNames.count > 50)
        #expect(t.lists["installer"] == nil, "the installer is not Otorongo's")
        #expect(t.lists["toast"] == nil, "Jaguar had no toasts")
    }

    private func themeDir(plist: String, part: String) throws -> URL {
        let d = FileManager.default.temporaryDirectory.appendingPathComponent("oto-theme-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: d.appendingPathComponent("parts"), withIntermediateDirectories: true)
        try plist.write(to: d.appendingPathComponent("Theme.plist"), atomically: true, encoding: .utf8)
        try part.write(to: d.appendingPathComponent("parts/p.dl"), atomically: true, encoding: .utf8)
        return d
    }

    private let plist = """
    <?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
    <key>name</key><string>T</string>
    <key>colors</key><dict><key>ink</key><string>#000000</string><key>half</key><string>mix(ink, #ffffff, 0.5)</string></dict>
    <key>metrics</key><dict><key>gap</key><real>2</real></dict>
    </dict></plist>
    """

    @Test func aListNamingAMissingTokenIsRefused() throws {
        let d = try themeDir(plist: plist, part: "list p\n  rect 0 0 w h\n  fill nosuchcolour\nend\n")
        #expect(throws: ThemeError.self) { try Theme.load(from: d) }
    }

    @Test func anUnknownThemeKeyIsRefused() throws {
        let bad = plist.replacingOccurrences(of: "<key>name</key>", with: "<key>script</key><string>x</string><key>name</key>")
        let d = try themeDir(plist: bad, part: "list p\n  rect 0 0 w h\n  fill ink\nend\n")
        #expect(throws: ThemeError.self) { try Theme.load(from: d) }
    }

    @Test func floorRoundsDownInAList() throws {
        // A 1-px rect at floor(w/3) = 3 in a 10-px-wide part: column 3 inked, 4 not.
        let d = try themeDir(plist: plist, part: "list p\n  rect floor(w/3) 0 1 h\n  fill ink\nend\n")
        let t = try Theme.load(from: d)
        let c = context(10, 2)
        // The painter directly: no global theme swap that parallel tests could see.
        Painter(theme: t, fonts: FontSet(families: [:], fallback: []), cg: c,
                ctx: DrawContext(rect: CGRect(x: 0, y: 0, width: 10, height: 2), state: [], label: "",
                                 placeholder: "", parameters: [:], colors: [:])).run(t.lists["p"]!)
        let img = c.makeImage()!
        #expect(img.pixel(x: 3, y: 0).a == 255 && img.pixel(x: 4, y: 0).a == 0)
    }

    @Test func anErrorNamesTheTokenFileTheValueCameFrom() throws {
        let d = try themeDir(plist: plist, part: "list p\n  rect 0 0 w h\n  fill ink\nend\n")
        try FileManager.default.createDirectory(at: d.appendingPathComponent("tokens"), withIntermediateDirectories: true)
        try """
        <?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
        <key>colors</key><dict><key>bad</key><string>#12345</string></dict></dict></plist>
        """.write(to: d.appendingPathComponent("tokens/x.plist"), atomically: true, encoding: .utf8)
        do throws(ThemeError) { _ = try Theme.load(from: d); Issue.record("loaded") }
        catch { #expect(error.message.hasPrefix("tokens/x.plist: colour bad"), "\(error)") }
    }

    @Test func badValuesAreRefusedNotDefaulted() throws {
        for (key, value) in [("name", "<integer>3</integer>"), ("fontSize", "<string>big</string>"),
                             ("fonts", "<dict><key>interface</key><integer>1</integer></dict>")] {
            let bad = plist.replacingOccurrences(of: "<key>name</key><string>T</string>", with: "<key>\(key)</key>\(value)")
            let d = try themeDir(plist: bad, part: "list p\n  rect 0 0 w h\n  fill ink\nend\n")
            #expect(throws: ThemeError.self, "\(key)") { try Theme.load(from: d) }
        }
    }

    @Test func aCRLFDrawListLoads() throws {
        let d = try themeDir(plist: plist, part: "list p\r\n  rect 0 0 w h\r\n  fill ink\r\nend\r\n")
        #expect(try Theme.load(from: d).lists["p"] != nil)
    }

    @Test func aGoodThemeLoadsWithMixedColours() throws {
        let d = try themeDir(plist: plist, part: "list p\n  rect @gap 0 w h\n  fill half\nend\n")
        let t = try Theme.load(from: d)
        let c = try #require(t.color("half")?.components)
        #expect(c[0] > 0.3 && c[0] < 0.7)
    }
}

@Suite struct PartTests {
    /// A cursor's hotspot comes from its list's header, evaluated at the
    /// size asked for (cursors.dl: `cursor.default hotspot w*5/24 w*3/24`,
    /// `cursor.text hotspot w/2 w/2`).
    @Test func cursorHotspotsComeFromTheirLists() {
        #expect(Appearance.hotspot(of: "cursor.default", size: CGSize(width: 24, height: 24)) == CGPoint(x: 5, y: 3))
        #expect(Appearance.hotspot(of: "cursor.default", size: CGSize(width: 48, height: 48)) == CGPoint(x: 10, y: 6))
        #expect(Appearance.hotspot(of: "cursor.text", size: CGSize(width: 24, height: 24)) == CGPoint(x: 12, y: 12))
        #expect(Appearance.hotspot(of: "gadget.close", size: CGSize(width: 15, height: 15)) == nil)   // no hotspot
        #expect(Appearance.hotspot(of: "no.such.part", size: CGSize(width: 24, height: 24)) == nil)
    }

    /// The lights' extra states draw what their list comment says: hover
    /// and pressed add a symbol on the drop's centre pixel, pressed darkens
    /// the gel, and the plain state is untouched by either.
    @Test func lightsShowTheirSymbolsOnHoverAndPress() throws {
        func centre(_ part: String, _ states: [String]) throws -> (r: UInt8, g: UInt8, b: UInt8, a: UInt8) {
            let c = context(15, 15)
            try Appearance.drawPart(part, state: PartState(try DrawState(names: states)),
                                    in: CGRect(x: 0, y: 0, width: 15, height: 15), context: c)
            return c.makeImage()!.pixel(x: 7, y: 7)
        }
        for part in ["gadget.close", "gadget.minimize", "gadget.zoom"] {
            let plain = try centre(part, ["active"]), hover = try centre(part, ["active", "hover"])
            let pressed = try centre(part, ["active", "pressed"])
            func luma(_ p: (r: UInt8, g: UInt8, b: UInt8, a: UInt8)) -> Int { Int(p.r) + Int(p.g) + Int(p.b) }
            #expect(luma(hover) < luma(plain) - 60, "\(part): the symbol darkens the centre")
            #expect(luma(pressed) <= luma(hover), "\(part): pressed is no lighter than hover")
        }
    }

    @Test func everyPartDraws() throws {
        // A small canvas: blurs (icon shadows) cost in proportion to it.
        let c = context(64, 28)
        var blank: [String] = []
        for name in Appearance.partNames() {
            c.clear(CGRect(x: 0, y: 0, width: 64, height: 28))
            try Appearance.drawPart(name, state: PartState(label: "Label", parameters: ["r": 10, "value": 0.5],
                                                           colors: ["color": CGColor.black, "base": CGColor.black]), in: CGRect(x: 2, y: 2, width: 60, height: 24), context: c)
            if ink(c) == 0 { blank.append(name) }
        }
        // A few lists are meant to draw nothing in their normal state (a
        // highlight, a focus ring); everything else must leave ink.
        // Lists that draw nothing in their normal state: highlights, a dim, a
        // check that is off, and text-only parts (the clock shows a time).
        // menu.frame and menu.separator are empty on purpose: Jaguar's menus
        // have no frame line, and a separator is plain paper (refcheck/
        // parts-chrome.md). window.inactive likewise: an inactive title bar
        // is the active profile at 75 % opacity, drawn by the caller.
        let allowed: Set = ["menu.check", "menu.submenu", "menubar.clock", "sheet.dim", "segmented.segment", "window.shape",
                            "menu.frame", "menu.separator", "window.inactive"]
        #expect(Set(blank).subtracting(allowed).isEmpty, "blank parts: \(blank.sorted())")
    }

    @Test func aPartDrawsInsideItsRect() throws {
        let c = context(60, 40)
        try Appearance.drawPart("button", state: PartState(label: "OK"), in: CGRect(x: 10, y: 10, width: 40, height: 20), context: c)
        let img = c.makeImage()!
        #expect(img.pixel(x: 30, y: 20).a == 255, "inside the button")
        #expect(img.pixel(x: 2, y: 2).a == 0, "outside it")
    }

    @Test func anUnknownPartThrows() {
        #expect(throws: UnknownPart.self) {
            try Appearance.drawPart("no.such.part", in: .zero, context: context(1, 1))
        }
    }
}
