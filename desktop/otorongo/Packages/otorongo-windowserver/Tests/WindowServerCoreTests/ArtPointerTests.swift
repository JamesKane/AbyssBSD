// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import WindowServerCore

/// `list cursor.<name> hotspot <x> <y>` headers of the theme's cursors.dl,
/// read as bytes, with the expressions evaluated for a 24-point square
/// (`w/2`, `w*N/24`).
private func themeHotspots() throws -> [String: (Double, Double)] {
    let dir = try #require(Appearance.bundledTheme())
    let bytes = [UInt8](try Data(contentsOf: dir.appendingPathComponent("icons/cursors.dl")))
    func value(_ w: ArraySlice<UInt8>) -> Double? {
        let s = String(decoding: w, as: UTF8.self)
        if s == "w/2" || s == "h/2" { return 12 }
        guard s.hasPrefix("w*"), s.hasSuffix("/24") else { return nil }
        return Double(s.dropFirst(2).dropLast(3))
    }
    var out: [String: (Double, Double)] = [:]
    for line in bytes.split(separator: 0x0A) {
        let words = line.split(separator: 0x20)
        guard words.count == 5, words[0].elementsEqual("list".utf8), words[2].elementsEqual("hotspot".utf8),
              let x = value(words[3]), let y = value(words[4]) else { continue }
        out[String(decoding: words[1], as: UTF8.self)] = (x, y)
    }
    return out
}

@Suite struct ArtPointerTests {
    @Test func everyShapeIsInTheThemeWithTheSameHotspot() throws {
        let theme = try themeHotspots()
        for shape in PointerArt.Shape.allCases {
            let h = try #require(theme[shape.part], "\(shape.part) is not in cursors.dl")
            #expect(abs(shape.hotspot.x * 24 - h.0) < 1e-9 && abs(shape.hotspot.y * 24 - h.1) < 1e-9, "\(shape)")
        }
    }

    @Test(arguments: PointerArt.Shape.allCases)
    func everyShapeDraws(_ shape: PointerArt.Shape) throws {
        let img = try PointerArt.image(shape, scale: 1)
        #expect(img.bitmap.width == 24 && img.bitmap.height == 24)
        #expect(img.bitmap.bytes.enumerated().contains { $0.offset % 4 == 3 && $0.element > 200 })
    }

    @Test func scaleTwoDoublesThePointerAndItsHotspot() throws {
        let one = try PointerArt.image(.default, scale: 1), two = try PointerArt.image(.default, scale: 2)
        #expect(two.bitmap.width == 48 && two.hotspotX == 2 * one.hotspotX && two.hotspotY == 2 * one.hotspotY)
        #expect(one.hotspotX == 5 && one.hotspotY == 3)
    }
}
