// SPDX-License-Identifier: BSD-2-Clause
//
// The arithmetic of the effects (PHASE6 S4): no compositor, no clock. Time is
// a number the test hands in.

import Testing
@testable import WindowServerCore

@Suite struct EffectsMathTests {
    // MARK: Settings

    @Test func reduceEffectsSetsEveryDurationToZero() {
        var s = EffectSettings()
        #expect(s.minimise == 250_000_000 && s.sheet == 200_000_000 && s.menuFade == 150_000_000 && s.expose > 0)
        s.reduce = true
        #expect(s.minimise == 0 && s.sheet == 0 && s.menuFade == 0 && s.expose == 0)
    }

    @Test func theEnvironmentSetsTheFlagAndTheStyle() {
        #expect(!EffectSettings.fromEnvironment { _ in nil }.reduce)
        #expect(!EffectSettings.fromEnvironment { $0 == "OTO_REDUCE_EFFECTS" ? "0" : nil }.reduce)
        #expect(!EffectSettings.fromEnvironment { $0 == "OTO_REDUCE_EFFECTS" ? "" : nil }.reduce)
        #expect(EffectSettings.fromEnvironment { $0 == "OTO_REDUCE_EFFECTS" ? "1" : nil }.reduce)
        #expect(EffectSettings.fromEnvironment { $0 == "OTO_MINIMIZE_EFFECT" ? "genie" : nil }.style == .genie)
        #expect(EffectSettings.fromEnvironment { $0 == "OTO_MINIMIZE_EFFECT" ? "wobbly" : nil }.style == .scale)
    }

    @Test func keyNamesBecomeKeysymsAndUnknownOnesAreLeftOut() {
        #expect(Compositor.keysyms("F9") == [0xffc6])
        #expect(Compositor.keysyms("F9, F3") == [0xffc6, 0xffc0])
        #expect(Compositor.keysyms("NotAKey,F9") == [0xffc6])
    }

    // MARK: Tween

    @Test func aTweenRunsFromStartToEndAndEasesIn() {
        let t = Tween(from: 0, to: 1, start: 1000, duration: 100)
        #expect(t.value(at: 0) == 0 && t.value(at: 1000) == 0)
        #expect(t.value(at: 1050) == 0.5)
        #expect(t.value(at: 1100) == 1 && t.value(at: 9999) == 1)
        #expect(!t.finished(at: 1099) && t.finished(at: 1100))
        // Slow at the ends: a tenth of the way in is less than a tenth done.
        #expect(t.value(at: 1010) < 0.1)
        var last: Float = -1
        for at in stride(from: UInt64(1000), through: 1100, by: 5) {
            #expect(t.value(at: at) >= last)
            last = t.value(at: at)
        }
    }

    @Test func aZeroDurationIsTheEndAtOnce() {
        let t = Tween(from: 0, to: 1, start: 50, duration: 0)
        #expect(t.value(at: 0) == 1 && t.finished(at: 0))
    }

    @Test func turningATweenRoundDoesNotJump() {
        var t = Tween(from: 0, to: 1, start: 0, duration: 100)
        let at: UInt64 = 30
        let before = t.value(at: at)
        t.retarget(to: 0, now: at, duration: 100)
        #expect(t.value(at: at) == before)
        #expect(t.value(at: 130) == 0 && t.finished(at: 130))
        // And it comes back monotonically.
        var last = before
        for now in stride(from: UInt64(30), through: 130, by: 10) {
            #expect(t.value(at: now) <= last + 1e-6)
            last = t.value(at: now)
        }
    }

    // MARK: Scale

    private let home = Rect(x: 100, y: 100, width: 400, height: 300)
    private let tile = Rect(x: 600, y: 700, width: 48, height: 48)

    @Test func aScaleStartsAtHomeAndEndsInTheTile() {
        let start = Warp.scale(from: home, to: tile, t: 0)
        #expect(start.scaled(home) == WarpPiece(x: 100, y: 100, width: 400, height: 300, v0: 0, v1: 1))
        let end = Warp.scale(from: home, to: tile, t: 1)
        let p = end.scaled(home)
        #expect(p.x == 600 && p.y == 700 && p.width == 48 && p.height == 48)
    }

    @Test func aScaleKeepsPartsWhereTheyWereWithinTheWindow() {
        let w = Warp.scale(from: home, to: tile, t: 0.5)
        let whole = w.scaled(home)
        // The title bar (the top 23) stays on top, in the same proportion.
        let bar = w.scaled(Rect(x: 100, y: 100, width: 400, height: 23))
        #expect(bar.x == whole.x && bar.y == whole.y && bar.width == whole.width)
        #expect(bar.height < whole.height / 4)
        // Two parts that touch still touch.
        let lower = w.scaled(Rect(x: 100, y: 123, width: 400, height: 277))
        #expect(bar.y + bar.height == lower.y)
    }

    @Test func aScaledWindowIsGoneWhenItHasShrunkToNothing() {
        let w = Warp.scale(from: home, to: Rect(x: 600, y: 700, width: 0, height: 0), t: 1)
        #expect(!w.isVisible && w.piece(of: home, 0, of: 1) == nil)
    }

    // MARK: Genie

    @Test func aGenieAtHomeIsTheWindowInStrips() {
        let w = Warp.genie(from: home, to: tile, t: 0)
        let n = w.pieceCount(of: home)
        #expect(n == 37)
        var y = home.y
        var rows: Float = 0
        for k in 0..<n {
            let p = try! #require(w.piece(of: home, k, of: n))
            #expect(p.x == home.x && p.width == home.width)       // not squeezed yet
            #expect(p.y == y)                                    // each strip starts where the last ended
            y += p.height
            #expect(p.v0 >= rows - 1e-6)
            rows = p.v1
        }
        #expect(y == home.y + home.height)
        #expect(rows == 1)
    }

    @Test func aGenieSqueezesTheLeadingEdgeFirstAndPoursIntoTheTile() {
        let w = Warp.genie(from: home, to: tile, t: 0.5)
        let n = w.pieceCount(of: home)
        let top = try! #require(w.piece(of: home, 0, of: n))
        let bottom = try! #require(w.piece(of: home, n - 1, of: n))
        // The tile is below: the bottom edge leads, so it is the narrower.
        #expect(bottom.width < top.width && top.width < home.width)
        // Both are drawn towards the tile's side.
        #expect(bottom.x + bottom.width / 2 > home.x + home.width / 2)
        // The funnel is monotone: no strip is wider than the one above it.
        var width = Int32.max
        for k in 0..<n {
            if let p = w.piece(of: home, k, of: n) { #expect(p.width <= width); width = p.width }
        }
        // And it has moved down.
        #expect(top.y > home.y)
        #expect(bottom.y + bottom.height > home.y + home.height || bottom.y + bottom.height > home.y + 200)
    }

    @Test func aGenieIsGoneWhenItHasPouredInAndNoStripsOverlap() {
        let end = Warp.genie(from: home, to: tile, t: 1)
        #expect(!end.isVisible)
        for t in stride(from: Float(0), through: 0.95, by: 0.05) {
            let w = Warp.genie(from: home, to: tile, t: t)
            let n = w.pieceCount(of: home)
            var lastBottom = Int32.min
            for k in 0..<n {
                guard let p = w.piece(of: home, k, of: n) else { continue }
                #expect(p.y >= lastBottom, "strips overlap at t = \(t)")
                lastBottom = p.y + p.height
            }
        }
    }

    @Test func aGenieIntoATileAboveLeadsWithTheTopEdge() {
        let above = Rect(x: 600, y: 4, width: 48, height: 22)
        let w = Warp.genie(from: home, to: above, t: 0.5)
        let n = w.pieceCount(of: home)
        let top = try! #require(w.piece(of: home, 0, of: n))
        let bottom = try! #require(w.piece(of: home, n - 1, of: n))
        #expect(top.width < bottom.width)
    }

    @Test func aSmallPartIsOneStripAndABigOneHasAtMostFortyEight() {
        let w = Warp.genie(from: home, to: tile, t: 0.3)
        #expect(w.pieceCount(of: Rect(x: 0, y: 0, width: 10, height: 5)) == 1)
        #expect(w.pieceCount(of: Rect(x: 0, y: 0, width: 10, height: 4000)) == 48)
        #expect(Warp.scale(from: home, to: tile, t: 0.3).pieceCount(of: home) == 1)
    }

    // MARK: Slide

    @Test func aSheetSlidesDownOutOfItsParentsTitleBar() {
        let sheet = Rect(x: 200, y: 123, width: 300, height: 100)
        // Raised its whole height: nothing of it is below the clip yet.
        let up = Warp.slide(clipY: 123, dy: -100)
        #expect(up.piece(of: sheet, 0, of: 1) == nil)
        // A quarter out: the bottom quarter of the sheet shows, from its top... no: its lower part, at the clip.
        let quarter = Warp.slide(clipY: 123, dy: -75)
        let p = try! #require(quarter.piece(of: sheet, 0, of: 1))
        #expect(p.y == 123 && p.height == 25 && p.x == 200 && p.width == 300)
        #expect(abs(p.v0 - 0.75) < 1e-6 && p.v1 == 1)
        // At rest it is whole.
        let down = Warp.slide(clipY: 123, dy: 0)
        #expect(down.piece(of: sheet, 0, of: 1) == WarpPiece(x: 200, y: 123, width: 300, height: 100, v0: 0, v1: 1))
    }

    // MARK: Where the tile is

    @Test func theEstimatedTileIsAtTheDockOrTheBottomOfTheDisplay() {
        let display = Rect(x: 0, y: 0, width: 1024, height: 768)
        let dock = Rect(x: 0, y: 693, width: 1024, height: 75)
        let t = MinimiseTarget.estimate(dock: dock, display: display)
        #expect(t.width == 48 && t.x + 24 == 512 && t.y >= 693 && t.y + t.height <= 768)
        let none = MinimiseTarget.estimate(dock: nil, display: display)
        #expect(none.y + none.height == 768 && none.x + 24 == 512)
        let side = MinimiseTarget.estimate(dock: Rect(x: 0, y: 100, width: 75, height: 500), display: display)
        #expect(side.y + 24 == 350)
    }

    // MARK: Exposé's grid

    private func items(_ sizes: [(Int32, Int32)]) -> [ExposeLayout.Item] {
        sizes.enumerated().map { ExposeLayout.Item(id: UInt32($0.offset + 1), width: $0.element.0, height: $0.element.1) }
    }

    private func overlap(_ a: Rect, _ b: Rect) -> Bool {
        a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
    }

    @Test func noTwoSlotsOverlapAndEveryOneIsInsideTheArea() {
        let area = Rect(x: 0, y: 22, width: 1024, height: 650)
        for n in 1...13 {
            var sizes: [(Int32, Int32)] = []
            for i in 0..<n { sizes.append((Int32(300 + (i * 97) % 500), Int32(200 + (i * 53) % 400))) }
            let placed = ExposeLayout.arrange(items(sizes), in: area)
            #expect(placed.count == n)
            let all = Array(placed.values)
            for (i, a) in all.enumerated() {
                #expect(a.x >= area.x && a.y >= area.y && a.x + a.width <= area.x + area.width
                        && a.y + a.height <= area.y + area.height, "n = \(n)")
                for b in all[(i + 1)...] { #expect(!overlap(a, b), "n = \(n)") }
            }
        }
    }

    @Test func aWindowKeepsItsShapeAndIsNeverDrawnLargerThanItIs() {
        let area = Rect(x: 0, y: 0, width: 1000, height: 700)
        let sizes: [(Int32, Int32)] = [(800, 600), (200, 100), (640, 480), (90, 400)]
        let placed = ExposeLayout.arrange(items(sizes), in: area)
        for (i, s) in sizes.enumerated() {
            let r = try! #require(placed[UInt32(i + 1)])
            #expect(r.width <= s.0 && r.height <= s.1)
            let want = Double(s.0) / Double(s.1), got = Double(r.width) / Double(r.height)
            #expect(abs(want - got) / want < 0.03, "slot \(i + 1)")
        }
        // Small windows sit at their own size.
        #expect(placed[2]!.width == 200 && placed[2]!.height == 100)
    }

    @Test func aSlotShrinksWhenAnotherWindowOpensButStaysOnItsSide() {
        let area = Rect(x: 0, y: 0, width: 1000, height: 700)
        let three = ExposeLayout.arrange(items([(800, 600), (800, 600), (800, 600)]), in: area)
        let four = ExposeLayout.arrange(items([(800, 600), (800, 600), (800, 600), (800, 600)]), in: area)
        #expect(four[1]!.width <= three[1]!.width && four[3]!.width <= three[3]!.width)
        // Placed in the order given: the first is at the top left.
        #expect(four[1]!.x < four[2]!.x && four[1]!.y <= four[3]!.y)
    }

    @Test func oneWindowGetsTheMiddleAndNothingFitsNowhere() {
        let area = Rect(x: 0, y: 0, width: 1000, height: 700)
        let one = ExposeLayout.arrange(items([(400, 300)]), in: area)[1]!
        #expect(one.x + one.width / 2 == 500 && one.y + one.height / 2 == 350)
        #expect(ExposeLayout.arrange([], in: area).isEmpty)
        #expect(ExposeLayout.arrange(items([(400, 300)]), in: Rect(x: 0, y: 0, width: 40, height: 40)).isEmpty)
    }

    @Test func thePointerFindsTheTopmostSlot() {
        let slots: [(id: UInt32, rect: Rect)] = [(1, Rect(x: 0, y: 0, width: 100, height: 100)),
                                                 (2, Rect(x: 50, y: 50, width: 100, height: 100))]
        #expect(ExposeLayout.slot(at: 10, 10, in: slots) == 1)
        #expect(ExposeLayout.slot(at: 75, 75, in: slots) == 2)
        #expect(ExposeLayout.slot(at: 500, 5, in: slots) == nil)
        #expect(ExposeLayout.slot(at: 100, 100, in: slots) == 2)     // the far edge belongs to the next
    }
}
