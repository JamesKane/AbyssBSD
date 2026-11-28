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
// The hotspots are the theme's own (`list cursor.text hotspot w/2 h/2` in
// cursors.dl), read through `Appearance.hotspot(of:size:)`, so a theme that
// moves a hotspot moves it here too.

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
        // In points, top-left origin; a cursor list without one takes its
        // top-left corner, as a pointer's tip is by default.
        let h = Appearance.hotspot(of: shape.part, size: CGSize(width: size, height: size)) ?? .zero
        return Image(bitmap: Art.bitmap(of: c), hotspotX: Int((h.x * scale).rounded(.down)),
                     hotspotY: Int((h.y * scale).rounded(.down)))
    }
}
