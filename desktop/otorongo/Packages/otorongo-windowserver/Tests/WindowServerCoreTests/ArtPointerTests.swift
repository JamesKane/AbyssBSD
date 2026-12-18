// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
import CoreGraphics
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import WindowServerCore

@Suite struct ArtPointerTests {
    /// Every shape is in the theme with a hotspot, and the image puts it
    /// where the theme says, at two scales.
    @Test(arguments: PointerArt.Shape.allCases)
    func theHotspotIsTheThemes(_ shape: PointerArt.Shape) throws {
        let h = try #require(Appearance.hotspot(of: shape.part, size: CGSize(width: 24, height: 24)),
                             "\(shape.part) has no hotspot in the theme")
        for scale in [1.0, 2.0] as [CGFloat] {
            let img = try PointerArt.image(shape, scale: scale)
            #expect(img.hotspotX == Int((h.x * scale).rounded(.down)), "\(shape) at \(scale)")
            #expect(img.hotspotY == Int((h.y * scale).rounded(.down)), "\(shape) at \(scale)")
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
