// SPDX-License-Identifier: BSD-2-Clause
//
// Window and menu shadows (PHASE2 P2.10). The compositor draws them from the
// window's geometry; each kind is blurred once per scale into a nine-slice,
// and a window of any size reuses it, so no frame ever blurs.
//
// The active window's shadow is fitted to Themes/Aqua/METRICS.md ("Window
// shadow", menu-1): next to the sides `#9f9f9f` ramping to `#fdfdfd` in
// 14 px; under the foot `#515151` ramping to `#fefefe` in 23 px; none above.
// A Gaussian of σ 6.1 px, moved 7.8 px down, at 78 % black, gives all four
// figures within 6 levels (α 0.39 beside the window, 0.68 under it, below 2 % at 14 and
// 23 px). Nothing is drawn above the window's top edge.
//
// Unverified (REFERENCE-SCREENS §5 route until P2.12 finds references):
// the inactive shadow (smaller and lighter, as in Jaguar; no measurement
// yet) and the menu shadow (METRICS.md "Menu shadow" gives only `#999999`
// just under the menu, to the right and below).

@_spi(Otorongo) import CoreGraphics

@_spi(Otorongo)
public enum ShadowArt {
    public enum Kind: Hashable, Sendable, CaseIterable {
        case activeWindow, inactiveWindow, menu

        /// σ (points), offset right and down (points), and opacity.
        var spec: (sigma: CGFloat, dx: CGFloat, dy: CGFloat, alpha: CGFloat) {
            switch self {
            case .activeWindow: (6.1, 0, 7.8, 0.78)
            case .inactiveWindow: (4.5, 0, 5, 0.5)
            case .menu: (2, 1, 2, 0.48)
            }
        }

        /// How far the shadow reaches outside the window, in points. Nothing
        /// above it.
        public var outsets: (left: Int, right: Int, top: Int, bottom: Int) {
            let s = spec, reach = 3 * s.sigma
            return (Int(max(0, reach - s.dx).rounded(.up)), Int((reach + s.dx).rounded(.up)), 0,
                    Int((reach + s.dy).rounded(.up)))
        }

        /// How far in from the window's edges the shadow still varies, in
        /// points: the nine-slice's corners reach this far inside.
        var inner: Int { let s = spec; return Int((3 * s.sigma + max(abs(s.dx), abs(s.dy))).rounded(.up)) + 2 }
    }

    /// A shadow kind's nine-slice: the shadow of the smallest window whose
    /// middle row and column no longer vary, with the insets (device pixels)
    /// of the stretchable middle.
    public struct Slices: Sendable, Equatable {
        public let bitmap: ArtBitmap
        public let left: Int, right: Int, top: Int, bottom: Int
        public let scale: CGFloat
        public let kind: Kind
    }

    /// The shadow of a `width` × `height`-point window, drawn directly: the
    /// window's top-left is at (`outsets.left`, `outsets.top`) points in the
    /// result.
    public static func direct(_ kind: Kind, width: CGFloat, height: CGFloat, scale: CGFloat) -> ArtBitmap {
        let o = kind.outsets, s = kind.spec
        let cw = width + CGFloat(o.left + o.right), ch = height + CGFloat(o.top + o.bottom)
        let c = Art.canvas(Int((cw * scale).rounded()), Int((ch * scale).rounded()))
        c.scaleBy(x: scale, y: scale)
        let window = Art.flipped(CGRect(x: CGFloat(o.left), y: CGFloat(o.top), width: width, height: height), height: ch)
        // Nothing above the window's top edge (METRICS.md).
        c.clip(to: CGRect(x: 0, y: 0, width: cw, height: window.maxY))
        // `blur / 2` is σ in device pixels; the offset is user space, y up.
        c._drawBlurred(blur: 2 * s.sigma * scale, color: CGColor(gray: 0, alpha: s.alpha),
                       offset: CGSize(width: s.dx, height: -s.dy)) {
            c.setFillColor(gray: 0, alpha: 1)
            c.fill(window)
        }
        return Art.bitmap(of: c)
    }

    /// `kind`'s nine-slice at `scale`.
    public static func slices(_ kind: Kind, scale: CGFloat) -> Slices {
        let k = kind.inner, o = kind.outsets
        let core = CGFloat(2 * k + 1)
        let bitmap = direct(kind, width: core, height: core, scale: scale)
        let px = { (points: Int) in Int((CGFloat(points) * scale).rounded()) }
        return Slices(bitmap: bitmap, left: px(o.left + k), right: px(o.right + k),
                      top: px(o.top + k), bottom: px(o.bottom + k), scale: scale, kind: kind)
    }

    /// The smallest window the nine-slice can be stretched to, in points.
    public static func minimumSize(_ kind: Kind) -> CGFloat { CGFloat(2 * kind.inner) }

    /// The shadow of a `width` × `height`-point window, from `slices`: the
    /// corners copied, the middle row and column repeated. The compositor
    /// draws the nine pieces as textures instead; this is the same result in
    /// one bitmap, for tests and captures. Nil if the window is smaller than
    /// `minimumSize` (draw it `direct`ly).
    public static func assemble(_ sl: Slices, width: CGFloat, height: CGFloat) -> ArtBitmap? {
        guard width >= minimumSize(sl.kind), height >= minimumSize(sl.kind) else { return nil }
        let o = sl.kind.outsets
        let w = Int(((width + CGFloat(o.left + o.right)) * sl.scale).rounded())
        let h = Int(((height + CGFloat(o.top + o.bottom)) * sl.scale).rounded())
        let src = sl.bitmap
        let midX = src.width / 2, midY = src.height / 2
        // Source column for destination column x (and the same for rows).
        func from(_ d: Int, size: Int, srcSize: Int, lead: Int, trail: Int, mid: Int) -> Int {
            if d < lead { return d }
            if d >= size - trail { return srcSize - (size - d) }
            return mid
        }
        let cols = (0..<w).map { from($0, size: w, srcSize: src.width, lead: sl.left, trail: sl.right, mid: midX) }
        var out = [UInt8](repeating: 0, count: w * h * 4)
        for y in 0..<h {
            let sy = from(y, size: h, srcSize: src.height, lead: sl.top, trail: sl.bottom, mid: midY)
            let srow = sy * src.stride, drow = y * w * 4
            for x in 0..<w {
                let si = srow + cols[x] * 4, di = drow + x * 4
                out[di] = src.bytes[si]; out[di + 1] = src.bytes[si + 1]
                out[di + 2] = src.bytes[si + 2]; out[di + 3] = src.bytes[si + 3]
            }
        }
        return ArtBitmap(width: w, height: h, stride: w * 4, bytes: out)
    }
}
