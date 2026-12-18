// SPDX-License-Identifier: BSD-2-Clause
//
// The Graphite variant (PHASE6 P6.0c). These tests never change `Appearance.variant`, which is
// process-wide and would reach the golden tests running beside them: they draw in the `graphite`
// state, which is what the variant adds to a part.

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance

@Suite struct GraphiteTests {
    @Test func preferenceValuesChooseTheVariant() {
        #expect(ColorVariant(preference: 6 as Int?) == .graphite)
        #expect(ColorVariant(preference: 1 as Int?) == .blue)
        #expect(ColorVariant(preference: nil as Int?) == .blue)
        #expect(ColorVariant(storedPreference: NSNumber(value: 6)) == .graphite)
        #expect(ColorVariant(storedPreference: "Graphite") == .graphite)
        #expect(ColorVariant(storedPreference: nil) == .blue)
        #expect(ColorVariant.graphite.preferenceValue == 6 && ColorVariant.blue.preferenceValue == 1)
    }

    private func average(_ part: String, _ state: DrawState, _ w: Int, _ h: Int) throws -> (r: Double, g: Double, b: Double) {
        let c = bitmapContext(w, h)
        try Appearance.drawPart(part, state: PartState(state), in: CGRect(x: 0, y: 0, width: w, height: h), context: c)
        let img = try #require(c.makeImage())
        var s = (r: 0.0, g: 0.0, b: 0.0)
        for y in 0..<h { for x in 0..<w { let p = img.pixel(x: x, y: y); s.r += Double(p.r); s.g += Double(p.g); s.b += Double(p.b) } }
        return s
    }

    @Test func graphiteTakesTheBlueOutOfAPart() throws {
        let blue = try average("menu.highlight", [], 40, 19)
        let grey = try average("menu.highlight", .graphite, 40, 19)
        #expect(blue.b - blue.r > 3 * (grey.b - grey.r), "Blue's cast: \(blue); Graphite's: \(grey)")
        #expect(grey.b >= grey.r)   // a cool grey, not a warm one
    }

    @Test func graphiteKeepsTheLightnessOfTheGel() throws {
        let blue = try average("button.default", .default, 94, 23), grey = try average("button.default", [.default, .graphite], 94, 23)
        let lb = blue.r + blue.g + blue.b, lg = grey.r + grey.g + grey.b
        #expect(abs(lb - lg) / lb < 0.15)
    }

    @Test func greenAndRedStayInTheStateToo() throws {
        let c = bitmapContext(15, 15)
        try Appearance.drawPart("gadget.close", state: PartState([.active, .graphite]), in: CGRect(x: 0, y: 0, width: 15, height: 15), context: c)
        let p = try #require(c.makeImage()).pixel(x: 7, y: 7)
        #expect(p.r > p.b + 30, "the close light is still red")
    }
}

/// Highlight Color (General): only the selection colours follow it. Pure: the process-wide `highlight` is left alone.
@Suite struct HighlightColorTests {
    @Test func blueIsTheThemesOwnAndTheOthersAreTints() {
        #expect(HighlightColor.selection(0) == nil)
        #expect(HighlightColor.selection(99) == nil)
        #expect(HighlightColor.count == 7)
        let green = HighlightColor.selection(3)
        #expect(green != nil)
        #expect(green?.components?[1] ?? 0 > green?.components?[0] ?? 1)
    }
}
