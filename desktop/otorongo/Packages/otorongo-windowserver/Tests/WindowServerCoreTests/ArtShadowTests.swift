// SPDX-License-Identifier: BSD-2-Clause

import Testing
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import WindowServerCore

/// The largest difference, in levels, between two equal-sized bitmaps.
private func worst(_ a: ArtBitmap, _ b: ArtBitmap) -> Int {
    precondition(a.width == b.width && a.height == b.height)
    var m = 0
    for y in 0..<a.height {
        for x in 0..<a.width {
            let p = a.pixel(x, y), q = b.pixel(x, y)
            m = max(m, abs(Int(p.b) - Int(q.b)), abs(Int(p.g) - Int(q.g)), abs(Int(p.r) - Int(q.r)), abs(Int(p.a) - Int(q.a)))
        }
    }
    return m
}

/// A shadow pixel's grey over white (premultiplied black: 255 − alpha).
private func overWhite(_ b: ArtBitmap, _ x: Int, _ y: Int) -> Int { 255 - Int(b.pixel(x, y).a) }

@Suite struct ArtShadowTests {
    @Test(arguments: [(ShadowArt.Kind.activeWindow, 70.0, 64.0, 1.0), (.activeWindow, 333, 77, 1),
                      (.inactiveWindow, 200, 120, 1), (.menu, 150, 300, 1), (.activeWindow, 90, 64, 2)])
    func theNineSliceIsTheDirectBlur(_ kind: ShadowArt.Kind, _ w: Double, _ h: Double, _ scale: Double) throws {
        let sl = ShadowArt.slices(kind, scale: CGFloat(scale))
        let assembled = try #require(ShadowArt.assemble(sl, width: CGFloat(w), height: CGFloat(h)))
        let direct = ShadowArt.direct(kind, width: CGFloat(w), height: CGFloat(h), scale: CGFloat(scale))
        let d = worst(assembled, direct)
        #expect(d <= 1, "worst \(d)")
    }

    @Test func tooSmallForTheNineSlice() {
        #expect(ShadowArt.assemble(ShadowArt.slices(.activeWindow, scale: 1), width: 10, height: 10) == nil)
    }

    /// METRICS.md ("Window shadow", menu-1): `#9f9f9f` beside the window,
    /// `#515151` under it, nearly white 14 px out at the sides and 23 px
    /// below, nothing above.
    @Test func theActiveShadowMatchesTheMeasurements() {
        let w = 300.0, h = 400.0
        let b = ShadowArt.direct(.activeWindow, width: CGFloat(w), height: CGFloat(h), scale: 1)
        let o = ShadowArt.Kind.activeWindow.outsets
        let midY = o.top + Int(h) / 2, midX = o.left + Int(w) / 2
        let beside = overWhite(b, o.left - 1, midY), under = overWhite(b, midX, o.top + Int(h))
        #expect(abs(beside - 0x9f) <= 6, "beside \(beside)")
        #expect(abs(under - 0x51) <= 6, "under \(under)")
        #expect(overWhite(b, o.left - 14, midY) >= 0xfa)
        #expect(overWhite(b, midX, o.top + Int(h) + 22) >= 0xfa)
        #expect(o.top == 0)
    }

    @Test func scaleTwoDoublesTheShadow() {
        let one = ShadowArt.direct(.menu, width: 100, height: 80, scale: 1)
        let two = ShadowArt.direct(.menu, width: 100, height: 80, scale: 2)
        #expect(two.width == 2 * one.width && two.height == 2 * one.height)
    }
}
