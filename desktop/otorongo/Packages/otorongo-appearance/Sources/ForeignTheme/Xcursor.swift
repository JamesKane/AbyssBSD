// SPDX-License-Identifier: BSD-2-Clause
//
// Xcursor files, written and read as bytes (S6, the foreign-app theme).
//
// The format, as the freedesktop cursor documentation gives it: a 16-byte
// header (magic "Xcur", header size, version, number of TOC entries), then
// one 12-byte TOC entry per image (type, subtype, absolute position), then
// the image chunks. Every integer is a little-endian u32. An image chunk
// (type 0xfffd0002, subtype = the nominal size) is a 36-byte header
// (header size, type, subtype, version 1, width, height, xhot, yhot, delay in
// ms) and then width*height premultiplied ARGB pixels, one u32 each.

/// One image of a cursor at one nominal size.
public struct XcursorImage: Equatable, Sendable {
    public var nominalSize: UInt32
    public var width: UInt32
    public var height: UInt32
    public var xhot: UInt32
    public var yhot: UInt32
    /// Milliseconds; 0 for a still cursor.
    public var delay: UInt32
    /// Premultiplied ARGB, row-major from the top left.
    public var pixels: [UInt32]

    public init(nominalSize: UInt32, width: UInt32, height: UInt32, xhot: UInt32, yhot: UInt32,
                delay: UInt32 = 0, pixels: [UInt32]) {
        self.nominalSize = nominalSize; self.width = width; self.height = height
        self.xhot = xhot; self.yhot = yhot; self.delay = delay; self.pixels = pixels
    }
}

public struct XcursorError: Error, CustomStringConvertible, Equatable, Sendable {
    public let description: String
    public init(_ d: String) { description = d }
}

public enum Xcursor {
    public static let magic: [UInt8] = [0x58, 0x63, 0x75, 0x72]       // "Xcur"
    public static let fileVersion: UInt32 = 0x0001_0000
    public static let imageType: UInt32 = 0xfffd_0002
    public static let headerSize: UInt32 = 16
    public static let chunkHeaderSize: UInt32 = 36

    /// The bytes of a cursor file holding `images` (several sizes, or the
    /// frames of an animation in order).
    public static func encode(_ images: [XcursorImage]) -> [UInt8] {
        var out: [UInt8] = []
        out += magic
        put(&out, headerSize); put(&out, fileVersion); put(&out, UInt32(images.count))
        var position = headerSize + 12 * UInt32(images.count)
        for im in images {
            put(&out, imageType); put(&out, im.nominalSize); put(&out, position)
            position += chunkHeaderSize + 4 * UInt32(im.pixels.count)
        }
        for im in images {
            put(&out, chunkHeaderSize); put(&out, imageType); put(&out, im.nominalSize); put(&out, 1)
            put(&out, im.width); put(&out, im.height); put(&out, im.xhot); put(&out, im.yhot); put(&out, im.delay)
            for p in im.pixels { put(&out, p) }
        }
        return out
    }

    /// The images of a cursor file, in TOC order. Refuses anything that is not
    /// a well-formed file of image chunks.
    public static func parse(_ b: [UInt8]) throws(XcursorError) -> [XcursorImage] {
        guard b.count >= 16, Array(b[0..<4]) == magic else { throw XcursorError("not an Xcursor file") }
        guard get(b, 4) == headerSize else { throw XcursorError("header size") }
        let n = Int(get(b, 12))
        guard n <= (b.count - 16) / 12 else { throw XcursorError("TOC runs past the end") }
        var images: [XcursorImage] = []
        for i in 0..<n {
            let e = 16 + 12 * i
            let type = get(b, e), subtype = get(b, e + 4), pos = Int(get(b, e + 8))
            guard type == imageType else { throw XcursorError("TOC entry \(i): type \(type)") }
            guard pos >= 16 + 12 * n, pos <= b.count - 36 else { throw XcursorError("TOC entry \(i): position") }
            guard get(b, pos) == chunkHeaderSize, get(b, pos + 4) == type, get(b, pos + 8) == subtype,
                  get(b, pos + 12) == 1 else { throw XcursorError("chunk \(i): header") }
            let w = get(b, pos + 16), h = get(b, pos + 20)
            guard w > 0, h > 0, w <= 0x7fff, h <= 0x7fff else { throw XcursorError("chunk \(i): size") }
            let count = Int(w) * Int(h)
            guard pos + 36 + 4 * count <= b.count else { throw XcursorError("chunk \(i): pixels run past the end") }
            let xh = get(b, pos + 24), yh = get(b, pos + 28)
            guard xh < w, yh < h else { throw XcursorError("chunk \(i): hotspot outside the image") }
            var px = [UInt32](); px.reserveCapacity(count)
            for k in 0..<count { px.append(get(b, pos + 36 + 4 * k)) }
            images.append(XcursorImage(nominalSize: subtype, width: w, height: h, xhot: xh, yhot: yh,
                                       delay: get(b, pos + 32), pixels: px))
        }
        return images
    }

    private static func put(_ out: inout [UInt8], _ v: UInt32) {
        out.append(UInt8(truncatingIfNeeded: v)); out.append(UInt8(truncatingIfNeeded: v >> 8))
        out.append(UInt8(truncatingIfNeeded: v >> 16)); out.append(UInt8(truncatingIfNeeded: v >> 24))
    }
    private static func get(_ b: [UInt8], _ at: Int) -> UInt32 {
        UInt32(b[at]) | UInt32(b[at + 1]) << 8 | UInt32(b[at + 2]) << 16 | UInt32(b[at + 3]) << 24
    }
}
