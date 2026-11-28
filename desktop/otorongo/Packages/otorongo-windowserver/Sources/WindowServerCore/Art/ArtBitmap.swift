// SPDX-License-Identifier: BSD-2-Clause
//
// What the WindowServer's own art (frames, shadows, pointers) is drawn into:
// premultiplied BGRA, which is DRM_FORMAT_ARGB8888 in memory, the format
// `wlr_texture_from_pixels` takes. Everything under Art/ is plain
// CoreGraphics and Appearance; nothing touches wlroots, so all of it is
// testable alone.

@_spi(Otorongo) import CoreGraphics

/// A rendered image: premultiplied BGRA rows of `stride` bytes.
@_spi(Otorongo)
public struct ArtBitmap: Sendable, Equatable {
    public let width: Int
    public let height: Int
    public let stride: Int
    public let bytes: [UInt8]

    public init(width: Int, height: Int, stride: Int, bytes: [UInt8]) {
        self.width = width; self.height = height; self.stride = stride; self.bytes = bytes
    }

    /// `DRM_FORMAT_ARGB8888` ('AR24'): the layout of `bytes`.
    public static let drmFormat: UInt32 = 0x3432_5241

    /// Premultiplied (b, g, r, a) of pixel (x, y), top-left origin.
    public func pixel(_ x: Int, _ y: Int) -> (b: UInt8, g: UInt8, r: UInt8, a: UInt8) {
        let i = y * stride + x * 4
        return (bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3])
    }
}

enum Art {
    static let sRGB = CGColorSpace(name: CGColorSpace.sRGB)!

    /// A transparent `width`×`height` device-pixel canvas in the layout
    /// `ArtBitmap` describes.
    static func canvas(_ width: Int, _ height: Int) -> CGContext {
        CGContext(data: nil, width: max(width, 1), height: max(height, 1), bitsPerComponent: 8, bytesPerRow: 0,
                  space: sRGB,
                  bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    }

    /// The canvas's pixels.
    static func bitmap(of context: CGContext) -> ArtBitmap {
        let image = context.makeImage()!
        let bytes = [UInt8](image.dataProvider!.data!)
        return ArtBitmap(width: image.width, height: image.height, stride: image.bytesPerRow, bytes: bytes)
    }

    /// `rect`, given with a top-left origin in points, in CoreGraphics' y-up
    /// user space on a canvas `height` points tall.
    static func flipped(_ rect: CGRect, height: CGFloat) -> CGRect {
        CGRect(x: rect.minX, y: height - rect.maxY, width: rect.width, height: rect.height)
    }
}
