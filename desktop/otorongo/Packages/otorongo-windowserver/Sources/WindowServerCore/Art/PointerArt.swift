// SPDX-License-Identifier: BSD-2-Clause
//
// The pointer (PHASE2 P2.11): the Aqua theme's `cursor.*` lists
// (icons/cursors.dl, named as cursor-shape-v1 names them), drawn in a
// 24-point square at the output's scale.
//
// Unverified: no Guidebook Gallery reference shows a pointer large enough to
// measure, so every pointer takes the REFERENCE-SCREENS §5 route
// (Themes/Aqua/PARTS.md, "Icons and cursors").
//
// The hotspots are cursors.dl's, as fractions of the square. Appearance
// parses them (`list cursor.text hotspot w/2 h/2`) but doesn't expose them
// to other packages yet; `PointerArtTests` checks this table against the
// theme file, so the two can't drift apart silently.

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance

@_spi(Otorongo)
public enum PointerArt {
    /// The pointers the WindowServer itself shows, by cursor-shape-v1 name.
    public enum Shape: String, Hashable, Sendable, CaseIterable {
        case `default`, text, pointer, wait, progress, move, crosshair
        case notAllowed = "not-allowed"
        case ewResize = "ew-resize", nsResize = "ns-resize"
        case nwseResize = "nwse-resize", neswResize = "nesw-resize"

        public var part: String { "cursor.\(rawValue)" }

        /// The hotspot as a fraction of the square, from cursors.dl.
        public var hotspot: (x: CGFloat, y: CGFloat) {
            switch self {
            case .default, .progress: (5.0 / 24, 3.0 / 24)
            case .pointer: (9.8 / 24, 2.5 / 24)
            default: (0.5, 0.5)
            }
        }
    }

    /// A pointer's side, in points (the theme's lists work in a 24 grid).
    public static let size: CGFloat = 24

    public struct Image: Sendable, Equatable {
        public let bitmap: ArtBitmap
        /// The hotspot in device pixels, from the top-left.
        public let hotspotX: Int, hotspotY: Int
    }

    public static func image(_ shape: Shape, scale: CGFloat) throws(UnknownPart) -> Image {
        let px = Int((size * scale).rounded())
        let c = Art.canvas(px, px)
        c.scaleBy(x: scale, y: scale)
        try Appearance.drawPart(shape.part, in: CGRect(x: 0, y: 0, width: size, height: size), context: c)
        let h = shape.hotspot
        return Image(bitmap: Art.bitmap(of: c), hotspotX: Int((h.x * size * scale).rounded(.down)),
                     hotspotY: Int((h.y * size * scale).rounded(.down)))
    }
}
