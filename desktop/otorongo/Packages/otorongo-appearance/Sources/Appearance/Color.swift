// SPDX-License-Identifier: BSD-2-Clause
//
// Theme colours: sRGB-encoded components and alpha, with OKLCH mixing.
// The colour helpers are from ADE (e329b0c2^, aquadraw Theme.swift and
// ThemeLoader.swift), relicensed BSD-2-Clause by the owner. The arithmetic
// itself (the sRGB curve, OKLab, hex) is CoreGraphics' ColorMath.

import Foundation
@_spi(Otorongo) import CoreGraphics

struct Color: Sendable, Equatable, CustomStringConvertible {
    var r, g, b, a: Double
    init(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) { self.r = r; self.g = g; self.b = b; self.a = a }
    init(hex: UInt32, a: Double = 1) {
        self.init(Double((hex >> 16) & 0xff) / 255, Double((hex >> 8) & 0xff) / 255, Double(hex & 0xff) / 255, a)
    }
    /// A CGColor in any colour space, as sRGB-encoded components.
    init(_ c: CGColor) {
        let v = c.srgba
        self.init(v.r, v.g, v.b, v.a)
    }
    func with(a: Double) -> Color { Color(r, g, b, a) }
    var cg: CGColor { CGColor(red: CGFloat(r), green: CGFloat(g), blue: CGFloat(b), alpha: CGFloat(a)) }
    static let clear = Color(0, 0, 0, 0)

    var description: String {
        ColorMath.hexString(r: r, g: g, b: b) + (a < 1 ? String(format: "/%.3g", a) : "")
    }

    /// A theme colour value: `#rrggbb[/a]`, "r g b [a]" in fractions, or
    /// `mix(a, b, t)` (OKLCH) where a and b are colours or other tokens'
    /// names, and may themselves be `mix(…)`.
    static func parse(_ s: String, lookup: (String) -> Color?) -> Color? {
        parse(Syntax.trimmed(Array(s.utf8)[...]), lookup: lookup)
    }

    static func parse(_ v: ArraySlice<UInt8>, lookup: (String) -> Color?) -> Color? {
        if let args = Syntax.call("mix", v) {
            guard args.count == 3, let f = PlainNumber.parse(args[2]), (0...1).contains(f),
                  let a = parse(args[0], lookup: lookup) ?? lookup(Syntax.string(args[0])),
                  let b = parse(args[1], lookup: lookup) ?? lookup(Syntax.string(args[1])) else { return nil }
            return mixOKLCH(a, b, f)
        }
        if v.first == UInt8(ascii: "#") {
            let body = v.dropFirst()
            let slash = body.firstIndex(of: UInt8(ascii: "/"))
            guard let hex = ColorMath.hex6(Syntax.trimmed(body[..<(slash ?? body.endIndex)])) else { return nil }
            guard let slash else { return Color(hex: hex) }
            guard let a = PlainNumber.parse(Syntax.trimmed(body[(slash + 1)...])), (0...1).contains(a) else { return nil }
            return Color(hex: hex, a: a)
        }
        let words = v.split(separator: UInt8(ascii: " "))
        guard words.count == 3 || words.count == 4 else { return nil }
        var f: [Double] = []
        for w in words {
            guard let d = PlainNumber.parse(w), (0...1).contains(d) else { return nil }
            f.append(d)
        }
        return Color(f[0], f[1], f[2], f.count == 4 ? f[3] : 1)
    }

    // MARK: OKLCH (from ADE's ThemeLoader)

    /// `color-mix(in oklch, a (1-t), b t)`: lightness and chroma linear, hue
    /// the short way round; an achromatic end takes the other's hue.
    static func mixOKLCH(_ a: Color, _ b: Color, _ t: Double) -> Color {
        let (la, ca, ha) = oklch(a), (lb, cb, hb) = oklch(b)
        var h1 = ha, h2 = hb
        if ca < 1e-4 { h1 = hb }
        if cb < 1e-4 { h2 = h1 }
        var dh = h2 - h1
        if dh > .pi { dh -= 2 * .pi } else if dh < -.pi { dh += 2 * .pi }
        let l = la + (lb - la) * t, c = ca + (cb - ca) * t, h = h1 + dh * t
        let (r, g, bl) = ColorMath.srgb(fromOKLab: l, c * cos(h), c * sin(h))
        return Color(r, g, bl, a.a + (b.a - a.a) * t)
    }

    static func oklch(_ c: Color) -> (Double, Double, Double) {
        let (L, A, B) = ColorMath.oklab(r: c.r, g: c.g, b: c.b)
        return (L, (A * A + B * B).squareRoot(), atan2(B, A))
    }

    // MARK: Graphite

    /// The Graphite variant's recolouring of a colour (APPEARANCE: a colour variant of
    /// Aqua, not another style): chroma scaled down by `scale` for hues from `from` to `to`
    /// degrees (OKLCH; Aqua's blues sit near 240–265), fading out over `feather` degrees at
    /// each end. Lightness and alpha are kept, so every gradient keeps its relief and the
    /// red, yellow and green of the traffic lights, which are outside the range, stay.
    func graphite(scale: Double, from: Double, to: Double, feather: Double) -> Color {
        let (l, c, h) = Color.oklch(self)
        guard c > 1e-4 else { return self }
        var deg = h * 180 / .pi
        if deg < 0 { deg += 360 }
        let inside: Double
        if deg >= from && deg <= to { inside = 1 }
        else if feather > 0 {
            let d = deg < from ? from - deg : deg - to
            inside = max(0, 1 - d / feather)
        } else { inside = 0 }
        guard inside > 0 else { return self }
        let k = 1 + (scale - 1) * inside
        let (r, g, b) = ColorMath.srgb(fromOKLab: l, c * k * cos(h), c * k * sin(h))
        return Color(min(1, max(0, r)), min(1, max(0, g)), min(1, max(0, b)), a)
    }
}
