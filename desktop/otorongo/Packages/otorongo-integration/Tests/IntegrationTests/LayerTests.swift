// SPDX-License-Identifier: BSD-2-Clause
//
// AppKit windows as layer surfaces on the shell's connection, and menus
// hanging from them (PHASE4 S2.2): what the menu bar is made of.

import Testing

@Suite(.serialized) struct LayerTests {
    private func strip() throws -> Session? {
        if let why = Binaries.missing {
            print("IntegrationTests skipped: \(why)")
            return nil
        }
        return try Session(Binaries.windowServer!, Binaries.app!, appEnvironment: ["OTO_IT_LAYER": "1"],
                           privileged: true, shellApp: true)
    }

    /// The strip spans the display at its top, and a press on it opens a
    /// popup below it in which a click chooses.
    @Test func aLayerWindowSpansTheTopAndItsMenuChooses() throws {
        guard let s = try strip() else { return }
        #expect(s.line("layer ", within: 0.9) == "layer 1024 22", "app said: \(s.appLines)")
        try s.pointer(["m 70 10", "p", "r"])
        let l = try #require(s.line("menu at "), "no menu: \(s.appLines)")
        let p = l.split(separator: " ").compactMap { Int($0) }
        #expect(p == [40, 22], "below the anchor, in the strip's coordinates: \(l)")
        // Beta is the second row: padding 4, rows 19 points high.
        try s.pointer(["m \(40 + 30) \(22 + 4 + 19 + 9)", "p", "r"])
        #expect(s.line("chose ") == "chose Beta", "app said: \(s.appLines)")
    }

    /// With a menu open the strip still hears the pointer, under the popup's
    /// grab, and a second popup can open and grab with no new press: what
    /// sliding along the menu bar's titles needs.
    @Test func slidingToASecondTitleOpensItsMenu() throws {
        guard let s = try strip() else { return }
        _ = try #require(s.line("layer ", within: 0.9), "app said: \(s.appLines)")
        try s.pointer(["m 70 10", "p", "r"])
        _ = try #require(s.line("menu at 40 "), "no menu: \(s.appLines)")
        try s.pointer(["m 150 10", "m 230 10", "m 232 10"])
        _ = try #require(s.line("menu at 200 "), "no second menu: \(s.appLines)")
        // Delta is its first row.
        try s.pointer(["m 230 \(22 + 4 + 9)", "p", "r"])
        #expect(s.line("chose Delta") != nil, "app said: \(s.appLines)")
    }

    /// Jaguar's other way to use a menu: press on the title, drag into the
    /// menu, release on an item. It doesn't work yet (PHASE4 §11, open).
    @Test(.disabled("the release never reaches the client: PHASE4 §11"))
    func pressDragAndReleaseChooses() throws {
        guard let s = try strip() else { return }
        _ = try #require(s.line("layer ", within: 0.9), "app said: \(s.appLines)")
        try s.pointer(["m 70 10", "p"])
        _ = try #require(s.line("menu at "), "no menu: \(s.appLines)")
        try s.pointer(["m 70 \(22 + 4 + 19 + 9)", "m 72 \(22 + 4 + 19 + 9)", "r"])
        #expect(s.line("chose ") == "chose Beta", "app said: \(s.appLines)")
    }

    @Test func theStripIsDrawnAtTheTopOfTheScreen() throws {
        guard let s = try strip() else { return }
        _ = try #require(s.line("layer ", within: 0.9), "app said: \(s.appLines)")
        let cap = try s.capture()
        for x in [2, 512, 1021] {
            let p = cap.pixel(x, 11)
            #expect(p.g > 240 && p.r < 20 && p.b < 20, "the strip at x \(x): \(p)")
        }
        let below = cap.pixel(512, 40)
        #expect(!(below.g > 240 && below.r < 20), "nothing of it below: \(below)")
    }
}
