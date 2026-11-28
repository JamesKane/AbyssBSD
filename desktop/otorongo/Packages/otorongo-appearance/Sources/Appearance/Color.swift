// SPDX-License-Identifier: BSD-2-Clause
//
// Theme colours: sRGB-encoded components and alpha, with OKLCH mixing.
// The colour helpers are from ADE (e329b0c2^, aquadraw Theme.swift and
// ThemeLoader.swift), relicensed BSD-2-Clause by the owner.

import Foundation
@_spi(Otorongo) import CoreGraphics

struct Color: Sendable, Equatable, CustomStringConvertible {
    var r, g, b, a: Double
    init(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) { self.r = r; self.g = g; self.b = b; self.a = a }
    init(hex: UInt32, a: Double = 1) {
        self.init(Double((hex >> 16) & 0xff) / 255, Double((hex >> 8) & 0xff) / 255, Double(hex & 0xff) / 255, a)
    }
    func with(a: Double) -> Color { Color(r, g, b, a) }
    var cg: CGColor { CGColor(red: CGFloat(r), green: CGFloat(g), blue: CGFloat(b), alpha: CGFloat(a)) }
    static let clear = Color(0, 0, 0, 0)

    var description: String {
        func h(_ v: Double) -> String { String(format: "%02x", Int((max(0, min(1, v)) * 255).rounded())) }
        return "#" + h(r) + h(g) + h(b) + (a < 1 ? String(format: "/%.3g", a) : "")
    }

    /// A theme colour value: `#rrggbb[/a]`, "r g b [a]" in fractions, or
    /// `mix(a, b, t)` (OKLCH) where a and b are colours or other tokens' names.
    static func parse(_ s: String, lookup: (String) -> Color?) -> Color? {
        let v = s.trimmingCharacters(in: .whitespaces)
        if v.hasPrefix("mix("), v.hasSuffix(")") {
            let args = v.dropFirst(4).dropLast().split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
            guard args.count == 3, let f = Double(args[2]), (0...1).contains(f),
                  let a = parse(args[0], lookup: lookup) ?? lookup(args[0]),
                  let b = parse(args[1], lookup: lookup) ?? lookup(args[1]) else { return nil }
            return mixOKLCH(a, b, f)
        }
        if v.hasPrefix("#") {
            let parts = v.dropFirst().split(separator: "/").map { $0.trimmingCharacters(in: .whitespaces) }
            guard let hs = parts.first, hs.count == 6, let hex = UInt32(hs, radix: 16) else { return nil }
            if parts.count == 1 { return Color(hex: hex) }
            guard parts.count == 2, let a = Double(parts[1]), (0...1).contains(a) else { return nil }
            return Color(hex: hex, a: a)
        }
        let words = v.split(separator: " ")
        let f = words.compactMap { Double($0) }
        guard (f.count == 3 || f.count == 4), f.count == words.count, f.allSatisfy({ (0...1).contains($0) }) else { return nil }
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
        let (r, g, bl) = srgb(fromOKLab: l, c * cos(h), c * sin(h))
        return Color(r, g, bl, a.a + (b.a - a.a) * t)
    }

    static func lin(_ x: Double) -> Double { x <= 0.04045 ? x / 12.92 : pow((x + 0.055) / 1.055, 2.4) }
    static func gam(_ x: Double) -> Double {
        let y = x <= 0.0031308 ? 12.92 * x : 1.055 * pow(x, 1 / 2.4) - 0.055
        return Swift.min(Swift.max(y, 0), 1)
    }

    static func oklab(_ c: Color) -> (Double, Double, Double) {
        let r = lin(c.r), g = lin(c.g), b = lin(c.b)
        let l = cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
        let m = cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
        let s = cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
        return (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
                1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
                0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s)
    }

    static func oklch(_ c: Color) -> (Double, Double, Double) {
        let (L, A, B) = oklab(c)
        return (L, (A * A + B * B).squareRoot(), atan2(B, A))
    }

    static func srgb(fromOKLab L: Double, _ A: Double, _ B: Double) -> (Double, Double, Double) {
        let l = pow(L + 0.3963377774 * A + 0.2158037573 * B, 3)
        let m = pow(L - 0.1055613458 * A - 0.0638541728 * B, 3)
        let s = pow(L - 0.0894841775 * A - 1.2914855480 * B, 3)
        return (gam(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
                gam(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
                gam(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s))
    }
}
