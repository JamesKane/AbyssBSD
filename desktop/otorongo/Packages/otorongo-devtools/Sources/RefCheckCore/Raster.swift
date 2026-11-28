// SPDX-License-Identifier: BSD-2-Clause
//
// An opaque RGB raster, top row first, for comparison. Images are flattened
// over white when loaded: the references are opaque, and a render's
// transparency means "nothing painted here".

import Foundation
@_spi(Otorongo) import CoreGraphics

package struct RGB: Equatable, Hashable, Sendable {
    package var r: UInt8, g: UInt8, b: UInt8
    package init(_ r: UInt8, _ g: UInt8, _ b: UInt8) { self.r = r; self.g = g; self.b = b }
    package static let white = RGB(255, 255, 255)
    package static let black = RGB(0, 0, 0)

    /// "#rrggbb" or "rrggbb".
    package init?(hex: String) {
        var b = Array(hex.utf8)[...]
        if b.first == UInt8(ascii: "#") { b = b.dropFirst() }
        guard let v = ColorMath.hex6(b) else { return nil }
        self.init(UInt8(v >> 16 & 0xFF), UInt8(v >> 8 & 0xFF), UInt8(v & 0xFF))
    }
    package var hex: String { ColorMath.hexString(r, g, b) }

    /// Rec. 709 luma, 0…255, unrounded: edge detection compares steps
    /// between neighbours, and rounding (as `ColorMath.luma8` does for
    /// pixels) would move a step across the threshold.
    package var luma: Double { 0.2126 * Double(r) + 0.7152 * Double(g) + 0.0722 * Double(b) }
}

/// A rectangle in image pixels, top-left origin.
package struct PixelRect: Equatable, Hashable, Sendable, CustomStringConvertible {
    package var x: Int, y: Int, w: Int, h: Int
    package init(x: Int, y: Int, w: Int, h: Int) { self.x = x; self.y = y; self.w = w; self.h = h }
    package func contains(_ px: Int, _ py: Int) -> Bool { px >= x && px < x + w && py >= y && py < y + h }
    package var description: String { "\(x),\(y),\(w),\(h)" }

    /// "x,y,w,h": four integers, the size positive. Anything else is nil.
    package init?(_ s: String) {
        guard let v = integers(s), v.count == 4, v[2] > 0, v[3] > 0 else { return nil }
        self.init(x: v[0], y: v[1], w: v[2], h: v[3])
    }
}

/// Comma-separated integers ("3,7, 12"); nil if any field is not one, so a
/// typo is an error rather than a field quietly dropped.
package func integers(_ s: String, separator: Character = ",") -> [Int]? {
    var out: [Int] = []
    for f in s.split(separator: separator, omittingEmptySubsequences: false) {
        guard let v = Int(f.trimmingCharacters(in: .whitespaces)) else { return nil }
        out.append(v)
    }
    return out
}

package struct Raster: Equatable, Sendable {
    package let width: Int
    package let height: Int
    package private(set) var pixels: [RGB]

    package init(width: Int, height: Int, fill: RGB = .white) {
        self.width = width; self.height = height
        pixels = [RGB](repeating: fill, count: width * height)
    }

    package subscript(x: Int, y: Int) -> RGB {
        get { pixels[y * width + x] }
        set { pixels[y * width + x] = newValue }
    }

    package func fill(_ r: PixelRect, _ c: RGB) -> Raster {
        var out = self
        for y in max(0, r.y)..<min(height, r.y + r.h) { for x in max(0, r.x)..<min(width, r.x + r.w) { out[x, y] = c } }
        return out
    }

    package func cropped(to r: PixelRect) -> Raster? {
        guard r.x >= 0, r.y >= 0, r.x + r.w <= width, r.y + r.h <= height else { return nil }
        var out = Raster(width: r.w, height: r.h)
        for y in 0..<r.h { for x in 0..<r.w { out[x, y] = self[r.x + x, r.y + y] } }
        return out
    }

    /// Flatten a CGImage over white.
    package init(_ image: CGImage) {
        self.init(width: image.width, height: image.height)
        for y in 0..<height {
            for x in 0..<width {
                let p = image.pixel(x: x, y: y)            // premultiplied
                let inv = 255 - Int(p.a)
                self[x, y] = RGB(UInt8(min(255, Int(p.r) + inv)), UInt8(min(255, Int(p.g) + inv)),
                                 UInt8(min(255, Int(p.b) + inv)))
            }
        }
    }

    package static func load(png url: URL) throws -> Raster {
        let data = try Data(contentsOf: url)
        guard let img = CGImage.decodePNG(data) else { throw RefCheckError.badImage(url.path) }
        return Raster(img)
    }

    package func makeImage() -> CGImage? {
        var bytes = [UInt8](repeating: 255, count: width * height * 4)
        for i in 0..<pixels.count { bytes[i * 4] = pixels[i].r; bytes[i * 4 + 1] = pixels[i].g; bytes[i * 4 + 2] = pixels[i].b }
        return CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                       space: CGColorSpace(name: CGColorSpace.sRGB)!,
                       bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast),
                       provider: CGDataProvider(data: Data(bytes))!, decode: nil,
                       shouldInterpolate: false, intent: .defaultIntent)
    }

    package func writePNG(to url: URL) throws {
        guard let data = makeImage()?.pngData() else { throw RefCheckError.badImage(url.path) }
        try data.write(to: url)
    }
}

package enum RefCheckError: Error, CustomStringConvertible, Equatable {
    case badImage(String)
    case sizeMismatch(String)
    case usage(String)
    case recipe(String)

    package var description: String {
        switch self {
        case .badImage(let p): "cannot read or write image: \(p)"
        case .sizeMismatch(let s): "images differ in size: \(s)"
        case .usage(let s): s
        case .recipe(let s): "recipe: \(s)"
        }
    }
}
