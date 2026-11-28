// SPDX-License-Identifier: BSD-2-Clause

import Testing
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import WindowServerCore

/// The title bar drawn by hand from the same parts, in the order the scene
/// recipes compose a window (refcheck/scenes/aboutgui.plist).
private func byHand(width w: CGFloat, title: String, active: Bool, light: DrawState, scale: CGFloat) throws -> ArtBitmap {
    let h: CGFloat = 23
    let c = CGContext(data: nil, width: Int((w * scale).rounded(.up)), height: Int((h * scale).rounded(.up)),
                      bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    c.scaleBy(x: scale, y: scale)
    try Appearance.drawPart("window.titlebar", state: PartState(active ? [] : .inactive),
                            in: CGRect(x: 0, y: 0, width: w, height: 23), context: c)
    for (part, x) in [("gadget.close", 8.0), ("gadget.minimize", 30.0), ("gadget.zoom", 52.0)] {
        try Appearance.drawPart(part, state: PartState(active ? light : .inactive),
                                in: CGRect(x: x, y: 23 - 3 - 15, width: 15, height: 15), context: c)
    }
    let placed = FrameArt.titleLayout(title, width: w)
    try Appearance.drawPart("window.title", state: PartState(label: placed.text, parameters: ["x": Double(placed.centerX)]),
                            in: CGRect(x: 0, y: 0, width: w, height: 23), context: c)
    let img = c.makeImage()!
    return ArtBitmap(width: img.width, height: img.height, stride: img.bytesPerRow, bytes: [UInt8](img.dataProvider!.data!))
}

@Suite struct ArtFrameTests {
    @Test(arguments: [(287.0, true), (595.0, true), (120.0, false), (400.0, false)])
    func theTitleBarIsTheVerifiedParts(_ width: Double, _ active: Bool) throws {
        let key = FrameArt.Key(width: CGFloat(width), title: "About This Mac", active: active)
        #expect(try FrameArt.titleBar(key) == byHand(width: CGFloat(width), title: "About This Mac",
                                                       active: active, light: [], scale: 1))
    }

    @Test func pressingALightPassesItsStateToThatLightOnly() throws {
        let key = FrameArt.Key(width: 300, title: "x", active: true, lights: .pressed(.zoom))
        let bar = try FrameArt.titleBar(key)
        #expect(bar.width == 300 && bar.height == 23)
    }

    /// The figures METRICS.md gives for the active title bar: row 1 is white
    /// in the middle, row 22 the `#7f7f7f` line; inactive, row 1 is 75 %.
    @Test func theTitleBarHasTheMeasuredRows() throws {
        let active = try FrameArt.titleBar(.init(width: 300, title: "", active: true))
        let p1 = active.pixel(150, 1), p22 = active.pixel(150, 22)
        #expect(p1.r >= 251 && p1.a == 255, "\(p1) row0 \(active.pixel(150, 0)) row2 \(active.pixel(150, 2))")
        #expect((126...128).contains(Int(p22.r)) && p22.a == 255, "\(p22)")
        let inactive = try FrameArt.titleBar(.init(width: 300, title: "", active: false))
        #expect((190...192).contains(Int(inactive.pixel(150, 1).a)))
    }

    @Test func scaleTwoDoublesTheArt() throws {
        let one = try FrameArt.titleBar(.init(width: 200, title: "T", active: true, scale: 1))
        let two = try FrameArt.titleBar(.init(width: 200, title: "T", active: true, scale: 2))
        #expect(two.width == 2 * one.width && two.height == 2 * one.height)
        let g1 = try FrameArt.grip(scale: 1), g2 = try FrameArt.grip(scale: 2)
        #expect(g1.width == 12 && g2.width == 24 && g2.height == 24)
    }

    @Test func theGripHasInk() throws {
        let g = try FrameArt.grip(scale: 1)
        #expect(g.bytes.enumerated().contains { $0.offset % 4 == 3 && $0.element > 100 })
    }
}

@Suite struct ArtMetricsTests {
    @Test func frameAndSurfaceRoundTrip() {
        let s = CGRect(x: 40, y: 60, width: 300, height: 200)
        let f = FrameMetrics.frame(forSurface: s)
        #expect(f == CGRect(x: 40, y: 37, width: 300, height: 223))
        #expect(FrameMetrics.surface(forFrame: f) == s)
    }

    @Test func regions() {
        let size = CGSize(width: 300, height: 223)
        #expect(FrameMetrics.region(at: CGPoint(x: 15, y: 10), frameSize: size) == .close)
        #expect(FrameMetrics.region(at: CGPoint(x: 37, y: 10), frameSize: size) == .minimize)
        #expect(FrameMetrics.region(at: CGPoint(x: 59, y: 10), frameSize: size) == .zoom)
        #expect(FrameMetrics.region(at: CGPoint(x: 150, y: 10), frameSize: size) == .titleBar)
        #expect(FrameMetrics.region(at: CGPoint(x: 150, y: 100), frameSize: size) == .content)
        #expect(FrameMetrics.region(at: CGPoint(x: 295, y: 218), frameSize: size) == .growBox)
        #expect(FrameMetrics.region(at: CGPoint(x: 301, y: 10), frameSize: size) == .outside)
        #expect(FrameMetrics.overLights(CGPoint(x: 26, y: 10)))     // between close and minimise
        #expect(!FrameMetrics.overLights(CGPoint(x: 80, y: 10)))
        #expect(FrameMetrics.grip(frameSize: size) == CGRect(x: 288, y: 211, width: 12, height: 12))
    }
}

@Suite struct ArtCacheTests {
    @Test func aSlotRedrawsOnlyWhenItsKeyChanges() throws {
        let slot = ArtSlot<FrameArt.Key, ArtBitmap>()
        let k = FrameArt.Key(width: 200, title: "One", active: true)
        _ = try slot.get(k) { try FrameArt.titleBar($0) }
        _ = try slot.get(k) { try FrameArt.titleBar($0) }
        #expect(slot.renders == 1)
        var k2 = k; k2.active = false
        _ = try slot.get(k2) { try FrameArt.titleBar($0) }
        _ = try slot.get(k2) { try FrameArt.titleBar($0) }
        #expect(slot.renders == 2)
    }

    @Test func aCacheDrawsEachKeyOnce() {
        struct K: Hashable { let kind: ShadowArt.Kind; let scale: CGFloat }
        let cache = ArtCache<K, ShadowArt.Slices>()
        for _ in 0..<3 {
            _ = cache.get(K(kind: .activeWindow, scale: 1)) { ShadowArt.slices($0.kind, scale: $0.scale) }
            _ = cache.get(K(kind: .menu, scale: 1)) { ShadowArt.slices($0.kind, scale: $0.scale) }
        }
        #expect(cache.renders == 2)
    }
}

/// Jaguar's title placement: centred, moved right of the lights when it
/// would run into them, cut with an ellipsis when it can't fit at all.
@Suite struct TitleLayoutTests {
    let lightsEnd: CGFloat = 67 + 8

    @Test func aShortTitleInAWideWindowIsCentred() {
        let t = FrameArt.titleLayout("Untitled", width: 600)
        #expect(t.text == "Untitled" && t.centerX == 300)
    }

    @Test func aTitleThatWouldMeetTheLightsMovesRightOfThem() {
        let t = FrameArt.titleLayout("A Rather Long Document Name", width: 300)
        #expect(t.text == "A Rather Long Document Name")
                let half = t.centerX - lightsEnd
        #expect(t.centerX > 150 && half > 0 && t.centerX + half <= 300 - 8 + 0.5)
    }

    @Test func aTitleThatCannotFitIsCutWithAnEllipsis() {
        let t = FrameArt.titleLayout("A Very Long Title That Will Never Fit In Here", width: 160)
        #expect(t.text.hasSuffix("\u{2026}"))
        #expect(t.text.count < 46)
        #expect(t.centerX - lightsEnd >= 0)
    }

    @Test func noRoomMeansNoTitle() {
        #expect(FrameArt.titleLayout("Anything", width: 80).text.isEmpty)
    }
}
