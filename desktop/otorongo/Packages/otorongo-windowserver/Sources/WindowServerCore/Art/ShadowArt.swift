// SPDX-License-Identifier: BSD-2-Clause
//
// Window and menu shadows (PHASE2 P2.10). The compositor draws them from the
// window's geometry; each kind is blurred once per scale into a nine-slice,
// and a window of any size reuses it, so no frame ever blurs.
//
// The shadow is a blurred rectangle: the window, spread by `spread` at the
// sides and the foot, its top edge `dy − topSpread` below the window's,
// moved `dx`, `dy`, blurred with a Gaussian of σ, at `alpha` black. It is
// clipped at the window's top edge: nothing is drawn above it.
//
// The active window's shadow is fitted to three references over white,
// which agree to a level (refcheck/metrics-chrome.md "Window shadow",
// PHASE2 P2.12): `aboutgui`, `texteditor` and `menu-1`. Beside the window,
// 14 px from `#9f9f9f` to `#fdfdfd`; under it, 23 px from `#515151` to
// `#fefefe`; the corners and the top of the sides as a separable product of
// the two. σ 6.475, spread 0.5, 7.875 down, top edge 2 above that, 76 %
// black: every measured pixel within 5 levels (ADE's single-offset fit of
// Phase 2's first pass erred by 16 at the top of the sides).
//
// Unverified (REFERENCE-SCREENS §5 route, refcheck/window-shadow-inactive.md):
// the inactive shadow. No reference shows an inactive window's shadow on a
// plain background; Jaguar's is smaller and lighter, and the values here
// keep the active shape at a smaller σ and offset. The menu shadow follows
// METRICS.md "Menu shadow" (`#999999` just under the menu, to the right and
// below) and is unverified too.

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance

@_spi(Otorongo)
public enum ShadowArt {
    public enum Kind: Hashable, Sendable, CaseIterable {
        case activeWindow, inactiveWindow, menu

        /// σ, the spread at the sides and foot, the offset right and down,
        /// how far the top edge rises above the offset (all points), and the
        /// opacity.
        var spec: (sigma: CGFloat, spread: CGFloat, dx: CGFloat, dy: CGFloat, topSpread: CGFloat, alpha: CGFloat) {
            switch self {
            case .activeWindow: (6.475, 0.5, 0, 7.875, 2, 0.76)
            case .inactiveWindow: (4.5, 0, 0, 5, 1.5, 0.5)
            case .menu: (2, 0, 1, 2, 0, 0.48)
            }
        }

        /// How far the shadow reaches outside the window, in points. Nothing
        /// above it.
        public var outsets: (left: Int, right: Int, top: Int, bottom: Int) {
            let s = spec, reach = 3 * s.sigma + s.spread
            return (Int(max(0, reach - s.dx).rounded(.up)), Int((reach + s.dx).rounded(.up)), 0,
                    Int((reach + s.dy).rounded(.up)))
        }

        /// How far in from the window's edges the shadow still varies, in
        /// points: the nine-slice's corners reach this far inside.
        var inner: Int {
            let s = spec
            return Int((3 * s.sigma + max(abs(s.dx), s.dy, s.spread)).rounded(.up)) + 2
        }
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
        // The shadow's rectangle (y up): spread at the sides and the foot,
        // moved, its top edge `topSpread` above the moved window's.
        let caster = CGRect(x: window.minX - s.spread + s.dx, y: window.minY - s.spread - s.dy,
                            width: window.width + 2 * s.spread,
                            height: window.height + s.spread + s.topSpread)
        // `blur / 2` is σ in device pixels.
        c._drawBlurred(blur: 2 * s.sigma * scale, color: CGColor(gray: 0, alpha: s.alpha)) {
            c.setFillColor(gray: 0, alpha: 1)
            c.fill(caster)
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
