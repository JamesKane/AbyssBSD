// SPDX-License-Identifier: BSD-2-Clause
//
// Colour arithmetic shared by the kits and the tools: the sRGB transfer
// curve, OKLab, Rec. 709 luma and `#rrggbb` hex. One copy, here, so the
// backend, the theme loader and the reference checker cannot drift apart.

import Foundation

@_spi(Otorongo)
public enum ColorMath {
    /// sRGB-encoded → linear light, both 0…1.
    @inlinable
    public static func srgbDecode(_ s: Double) -> Double {
        s <= 0.04045 ? s / 12.92 : pow((s + 0.055) / 1.055, 2.4)
    }

    /// Linear light → sRGB-encoded, clamped to 0…1.
    @inlinable
    public static func srgbEncode(_ l: Double) -> Double {
        let y = l <= 0.0031308 ? 12.92 * l : 1.055 * pow(l, 1 / 2.4) - 0.055
        return min(max(y, 0), 1)
    }

    /// OKLab of an sRGB-encoded colour (components 0…1).
    public static func oklab(r: Double, g: Double, b: Double) -> (L: Double, a: Double, b: Double) {
        let r = srgbDecode(r), g = srgbDecode(g), bl = srgbDecode(b)
        let l = cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * bl)
        let m = cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * bl)
        let s = cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * bl)
        return (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
                1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
                0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s)
    }

    /// The sRGB-encoded colour (clamped) of an OKLab value.
    public static func srgb(fromOKLab L: Double, _ A: Double, _ B: Double) -> (r: Double, g: Double, b: Double) {
        let l = pow(L + 0.3963377774 * A + 0.2158037573 * B, 3)
        let m = pow(L - 0.1055613458 * A - 0.0638541728 * B, 3)
        let s = pow(L - 0.0894841775 * A - 1.2914855480 * B, 3)
        return (srgbEncode(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
                srgbEncode(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
                srgbEncode(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s))
    }

    /// Rec. 709 luma of 8-bit sRGB-encoded components (on the encoded
    /// values, as video luma is), rounded, 0…255.
    @inlinable
    public static func luma8(_ r: UInt8, _ g: UInt8, _ b: UInt8) -> UInt8 {
        let y = Int(r) * 2126 + Int(g) * 7152 + Int(b) * 722
        return UInt8(min(255, (y + 5000) / 10000))
    }

    /// Six hex digits (no `#`) as 0xRRGGBB, from bytes. Nil unless exactly
    /// six ASCII hex digits.
    public static func hex6<C: Collection<UInt8>>(_ bytes: C) -> UInt32? {
        guard bytes.count == 6 else { return nil }
        var v: UInt32 = 0
        for c in bytes {
            let d: UInt8
            switch c {
            case 0x30...0x39: d = c - 0x30
            case 0x41...0x46: d = c - 0x41 + 10
            case 0x61...0x66: d = c - 0x61 + 10
            default: return nil
            }
            v = v << 4 | UInt32(d)
        }
        return v
    }

    /// `#rrggbb` (lower case) of 0…1 components, rounded and clamped.
    public static func hexString(r: Double, g: Double, b: Double) -> String {
        func byte(_ v: Double) -> UInt8 { UInt8((min(max(v, 0), 1) * 255).rounded()) }
        return hexString(byte(r), byte(g), byte(b))
    }

    /// `#rrggbb` (lower case).
    public static func hexString(_ r: UInt8, _ g: UInt8, _ b: UInt8) -> String {
        let digits = Array("0123456789abcdef".utf8)
        var out: [UInt8] = [0x23]
        for v in [r, g, b] { out.append(digits[Int(v >> 4)]); out.append(digits[Int(v & 0xF)]) }
        return String(decoding: out, as: UTF8.self)
    }
}
