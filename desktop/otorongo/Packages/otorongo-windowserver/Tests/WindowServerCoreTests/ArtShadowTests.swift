// SPDX-License-Identifier: BSD-2-Clause

import Testing
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import WindowServerCore
@_spi(Otorongo) import Appearance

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

    /// The three references over white (aboutgui, texteditor, menu-1;
    /// refcheck/metrics-chrome.md "Window shadow"): every pixel of the side
    /// and foot profiles within 5 levels, and nothing above the window.
    @Test func theActiveShadowMatchesTheMeasurements() {
        let side: [Int] = [0x9f, 0xac, 0xb7, 0xc1, 0xcb, 0xd3, 0xdb, 0xe3, 0xe9, 0xef, 0xf3, 0xf7, 0xfb, 0xfd]
        let foot: [Int] = [0x51, 0x58, 0x5f, 0x69, 0x72, 0x7c, 0x88, 0x93, 0xa0, 0xab, 0xb6, 0xc1,
                           0xcb, 0xd3, 0xdb, 0xe2, 0xe9, 0xee, 0xf3, 0xf7, 0xfa, 0xfd, 0xfe]
        let w = 300.0, h = 400.0
        let b = ShadowArt.direct(.activeWindow, width: CGFloat(w), height: CGFloat(h), scale: 1)
        let o = ShadowArt.Kind.activeWindow.outsets
        let midY = o.top + Int(h) / 2, midX = o.left + Int(w) / 2
        for (d, want) in side.enumerated() {
            let got = overWhite(b, o.left - 1 - d, midY)
            #expect(abs(got - want) <= 5, "side \(d): \(got) vs \(want)")
        }
        for (d, want) in foot.enumerated() {
            let got = overWhite(b, midX, o.top + Int(h) + d)
            #expect(abs(got - want) <= 5, "foot \(d): \(got) vs \(want)")
        }
        #expect(o.top == 0)
    }

    @Test func scaleTwoDoublesTheShadow() {
        let one = ShadowArt.direct(.menu, width: 100, height: 80, scale: 1)
        let two = ShadowArt.direct(.menu, width: 100, height: 80, scale: 2)
        #expect(two.width == 2 * one.width && two.height == 2 * one.height)
    }
}
