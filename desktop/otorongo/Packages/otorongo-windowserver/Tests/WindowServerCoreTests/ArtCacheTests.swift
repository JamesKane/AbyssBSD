// SPDX-License-Identifier: BSD-2-Clause

import Testing
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import WindowServerCore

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
