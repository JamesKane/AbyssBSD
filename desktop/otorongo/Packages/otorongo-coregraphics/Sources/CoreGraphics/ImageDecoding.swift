// SPDX-License-Identifier: BSD-2-Clause
//
// Picture files as bytes: which format a file is by its first bytes, never by
// its name, and the pixels of PNG (cairo), JPEG (libjpeg-turbo), GIF and TIFF
// (both read here, from the bytes). Every length, offset and count in a file
// is checked before it is used; a file that lies gives nil, not a crash. On a
// Mac this is ImageIO's job; apps get images through AppKit's NSImage.

import Foundation
internal import CGJPEG

@_spi(Otorongo)
public enum ImageFormat: String, Sendable {
    case png, jpeg, gif, tiff

    /// The format the first bytes say, if any.
    public init?(sniffing d: [UInt8]) {
        if d.starts(with: [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) { self = .png }
        else if d.starts(with: [0xFF, 0xD8, 0xFF]) { self = .jpeg }
        else if d.starts(with: Array("GIF87a".utf8)) || d.starts(with: Array("GIF89a".utf8)) { self = .gif }
        else if d.starts(with: [0x49, 0x49, 0x2A, 0x00]) || d.starts(with: [0x4D, 0x4D, 0x00, 0x2A]) { self = .tiff }
        else { return nil }
    }
}

extension CGImage {
    /// The most pixels a decoded picture may have (a file's size lies).
    static let maxDecodedPixels = 100_000_000

    /// Decode a picture file of any of the four formats; nil if it is not one
    /// or is damaged.
    @_spi(Otorongo)
    public static func decode(_ data: Data) -> CGImage? {
        let bytes = [UInt8](data)
        switch ImageFormat(sniffing: bytes) {
        case .png: return decodePNG(data)
        case .jpeg: return decodeJPEG(bytes)
        case .gif: return GIFDecoder.decode(bytes).flatMap { image(rgba: $0.rgba, width: $0.width, height: $0.height) }
        case .tiff: return TIFFDecoder.decode(bytes).flatMap { image(rgba: $0.rgba, width: $0.width, height: $0.height) }
        case nil: return nil
        }
    }

    /// An image from straight (not premultiplied) RGBA bytes, rows top down.
    static func image(rgba: [UInt8], width: Int, height: Int) -> CGImage? {
        guard width > 0, height > 0, rgba.count == width * height * 4 else { return nil }
        return unsafe CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                       space: CGColorSpace.sRGBSpace, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                       provider: CGDataProvider(bytes: rgba), decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }

    static func decodeJPEG(_ bytes: [UInt8]) -> CGImage? {
        var out: UnsafeMutablePointer<UInt8>?
        var w: Int32 = 0, h: Int32 = 0
        let rc = unsafe bytes.withUnsafeBufferPointer {
            unsafe cgjpeg_decode($0.baseAddress, $0.count, UInt32(maxDecodedPixels), &out, &w, &h)
        }
        guard rc == 0, let out = unsafe out, w > 0, h > 0 else { return nil }
        defer { unsafe cgjpeg_free(out) }
        let pixels = unsafe Array(UnsafeBufferPointer(start: out, count: Int(w) * Int(h) * 4))
        return image(rgba: pixels, width: Int(w), height: Int(h))
    }
}

// MARK: - Bytes

/// A bounds-checked reader.
struct ByteReader {
    let bytes: [UInt8]
    var littleEndian = true
    func u8(_ at: Int) -> Int? { at >= 0 && at < bytes.count ? Int(bytes[at]) : nil }
    func u16(_ at: Int) -> Int? {
        guard at >= 0, at <= bytes.count - 2 else { return nil }
        let a = Int(bytes[at]), b = Int(bytes[at + 1])
        return littleEndian ? a | b << 8 : a << 8 | b
    }
    func u32(_ at: Int) -> Int? {
        guard let a = u16(at), let b = u16(at + 2) else { return nil }
        return littleEndian ? a | b << 16 : a << 16 | b
    }
}

// MARK: - GIF

/// The first picture of a GIF, on the logical screen, with its transparent
/// colour clear.
enum GIFDecoder {
    static func decode(_ bytes: [UInt8]) -> (rgba: [UInt8], width: Int, height: Int)? {
        let r = ByteReader(bytes: bytes)
        guard let sw = r.u16(6), let sh = r.u16(8), let flags = r.u8(10), sw > 0, sh > 0,
              sw * sh <= CGImage.maxDecodedPixels else { return nil }
        var pos = 13
        var global: [UInt8] = []
        if flags & 0x80 != 0 {
            let n = 3 << ((flags & 7) + 1)
            guard pos + n <= bytes.count else { return nil }
            global = Array(bytes[pos..<pos + n]); pos += n
        }
        var transparent: Int?
        while let b = r.u8(pos) {
            pos += 1
            switch b {
            case 0x21:
                guard let label = r.u8(pos) else { return nil }
                pos += 1
                if label == 0xF9, r.u8(pos) == 4, let packed = r.u8(pos + 1), let t = r.u8(pos + 4) {
                    transparent = packed & 1 != 0 ? t : nil
                }
                guard let after = skipBlocks(r, pos) else { return nil }
                pos = after
            case 0x2C:
                guard let fx = r.u16(pos), let fy = r.u16(pos + 2), let fw = r.u16(pos + 4), let fh = r.u16(pos + 6),
                      let packed = r.u8(pos + 8) else { return nil }
                pos += 9
                var table = global
                if packed & 0x80 != 0 {
                    let n = 3 << ((packed & 7) + 1)
                    guard pos + n <= bytes.count else { return nil }
                    table = Array(bytes[pos..<pos + n]); pos += n
                }
                guard let minimum = r.u8(pos), (1...8).contains(minimum), fw > 0, fh > 0,
                      fw * fh <= CGImage.maxDecodedPixels else { return nil }
                pos += 1
                var data: [UInt8] = []
                while let n = r.u8(pos), n > 0 {
                    guard pos + 1 + n <= bytes.count else { return nil }
                    data.append(contentsOf: bytes[pos + 1..<pos + 1 + n]); pos += 1 + n
                }
                guard let indices = lzw(data, minimum: minimum, count: fw * fh) else { return nil }
                var out = [UInt8](repeating: 0, count: sw * sh * 4)
                let interlaced = packed & 0x40 != 0
                var rowOrder = Array(0..<fh)
                if interlaced {
                    rowOrder = []
                    for (start, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] { rowOrder += Array(stride(from: start, to: fh, by: step)) }
                }
                for (i, y) in rowOrder.enumerated() {
                    let dy = fy + y
                    guard dy < sh else { continue }
                    for x in 0..<fw where fx + x < sw {
                        let idx = Int(indices[i * fw + x])
                        if idx == transparent { continue }
                        guard idx * 3 + 2 < table.count else { continue }
                        let o = (dy * sw + fx + x) * 4
                        out[o] = table[idx * 3]; out[o + 1] = table[idx * 3 + 1]; out[o + 2] = table[idx * 3 + 2]; out[o + 3] = 255
                    }
                }
                return (out, sw, sh)
            default:
                return nil
            }
        }
        return nil
    }

    private static func skipBlocks(_ r: ByteReader, _ start: Int) -> Int? {
        var p = start
        while let n = r.u8(p) {
            p += 1 + n
            if n == 0 { return p <= r.bytes.count ? p : nil }
        }
        return nil
    }

    /// GIF's variable-width, least-significant-bit-first LZW. Short data is
    /// padded with index 0; too much is ignored.
    static func lzw(_ data: [UInt8], minimum: Int, count: Int) -> [UInt8]? {
        let clear = 1 << minimum, end = clear + 1
        var prefix = [Int](repeating: 0, count: 4096), suffix = [UInt8](repeating: 0, count: 4096)
        var size = minimum + 1, next = end + 1, previous = -1
        var out = [UInt8](); out.reserveCapacity(count)
        var bits = 0, nbits = 0, pos = 0
        var stack = [UInt8]()
        func first(_ c: Int) -> UInt8 { var c = c; while c >= clear { c = prefix[c] }; return UInt8(c) }
        while out.count < count {
            while nbits < size {
                guard pos < data.count else { while out.count < count { out.append(0) }; return out }
                bits |= Int(data[pos]) << nbits; pos += 1; nbits += 8
            }
            let code = bits & ((1 << size) - 1)
            bits >>= size; nbits -= size
            if code == clear { size = minimum + 1; next = end + 1; previous = -1; continue }
            if code == end { break }
            var c = code
            stack.removeAll(keepingCapacity: true)
            if code >= next {
                guard previous >= 0, code == next else { return nil }
                stack.append(first(previous)); c = previous
            } else if previous < 0, code >= clear { return nil }
            while c >= clear { stack.append(suffix[c]); c = prefix[c] }
            stack.append(UInt8(c))
            let head = stack.last!
            out.append(contentsOf: stack.reversed())
            if previous >= 0, next < 4096 {
                prefix[next] = previous; suffix[next] = head; next += 1
                if next == 1 << size, size < 12 { size += 1 }
            }
            previous = code
        }
        while out.count < count { out.append(0) }
        return Array(out.prefix(count))
    }
}

// MARK: - TIFF

/// The first image of a baseline TIFF: 1, 2, 4 or 8 bits grey or palette,
/// 8-bit RGB with or without alpha, chunky, uncompressed, PackBits or LZW
/// (with or without the horizontal predictor), in strips.
enum TIFFDecoder {
    static func decode(_ bytes: [UInt8]) -> (rgba: [UInt8], width: Int, height: Int)? {
        var r = ByteReader(bytes: bytes)
        r.littleEndian = bytes[0] == 0x49
        guard let ifd = r.u32(4), let count = r.u16(ifd) else { return nil }
        var tags: [Int: [Int]] = [:]
        for i in 0..<count {
            let e = ifd + 2 + i * 12
            guard let tag = r.u16(e), let type = r.u16(e + 2), let n = r.u32(e + 4) else { return nil }
            let size = [0, 1, 1, 2, 4][type < 5 ? type : 0]
            guard size > 0, n >= 0, n <= 1 << 20 else { continue }
            let at = size * n <= 4 ? e + 8 : (r.u32(e + 8) ?? -1)
            var values: [Int] = []
            for k in 0..<n {
                guard let v = size == 1 ? r.u8(at + k) : size == 2 ? r.u16(at + k * 2) : r.u32(at + k * 4) else { return nil }
                values.append(v)
            }
            tags[tag] = values
        }
        func one(_ t: Int, _ d: Int? = nil) -> Int? { tags[t]?.first ?? d }
        guard let w = one(256), let h = one(257), w > 0, h > 0, w * h <= CGImage.maxDecodedPixels,
              let compression = one(259, 1), let photometric = one(262),
              let spp = one(277, 1), one(284, 1) == 1, let offsets = tags[273] else { return nil }
        let bitsEach = tags[258]?.first ?? 1
        guard [1, 2, 4, 8].contains(bitsEach), (tags[258] ?? [bitsEach]).allSatisfy({ $0 == bitsEach }) else { return nil }
        let rowBytes = (w * spp * bitsEach + 7) / 8
        let rowsPerStrip = min(one(278, h) ?? h, h)
        guard rowsPerStrip > 0 else { return nil }
        let counts = tags[279] ?? []
        let predictor = one(317, 1) ?? 1
        var raw = [UInt8](); raw.reserveCapacity(rowBytes * h)
        for (i, off) in offsets.enumerated() {
            let rows = min(rowsPerStrip, h - i * rowsPerStrip)
            guard rows > 0 else { break }
            let want = rowBytes * rows
            let length = i < counts.count ? counts[i] : bytes.count - off
            guard off >= 0, length >= 0, off + length <= bytes.count else { return nil }
            let strip = Array(bytes[off..<off + length])
            var plain: [UInt8]
            switch compression {
            case 1: plain = strip
            case 32773: guard let p = packBits(strip, want: want) else { return nil }; plain = p
            case 5: guard let p = tiffLZW(strip, want: want) else { return nil }; plain = p
            default: return nil
            }
            guard plain.count >= want else { return nil }
            plain = Array(plain.prefix(want))
            if predictor == 2, compression == 5, bitsEach == 8 {
                for y in 0..<rows { for x in spp..<(w * spp) { plain[y * rowBytes + x] = plain[y * rowBytes + x] &+ plain[y * rowBytes + x - spp] } }
            }
            raw += plain
        }
        guard raw.count >= rowBytes * h else { return nil }
        let palette = tags[320]
        var out = [UInt8](repeating: 255, count: w * h * 4)
        func sample(_ y: Int, _ i: Int) -> Int {          // the i-th sample of a row
            let bit = i * bitsEach
            let b = Int(raw[y * rowBytes + bit / 8])
            return bitsEach == 8 ? b : (b >> (8 - bitsEach - bit % 8)) & ((1 << bitsEach) - 1)
        }
        let top = (1 << bitsEach) - 1
        for y in 0..<h {
            for x in 0..<w {
                let o = (y * w + x) * 4
                switch photometric {
                case 0, 1:
                    guard spp == 1 else { return nil }
                    var g = sample(y, x) * 255 / top
                    if photometric == 0 { g = 255 - g }
                    out[o] = UInt8(g); out[o + 1] = UInt8(g); out[o + 2] = UInt8(g)
                case 2:
                    guard spp >= 3, bitsEach == 8 else { return nil }
                    out[o] = UInt8(sample(y, x * spp)); out[o + 1] = UInt8(sample(y, x * spp + 1)); out[o + 2] = UInt8(sample(y, x * spp + 2))
                    if spp >= 4 { out[o + 3] = UInt8(sample(y, x * spp + 3)) }
                case 3:
                    guard spp == 1, let pal = palette, pal.count >= 3 << bitsEach else { return nil }
                    let n = 1 << bitsEach, i = sample(y, x)
                    func scaled(_ v: Int) -> UInt8 { UInt8((v * 255 + 32767) / 65535) }   // 16 bits to 8, rounded
                    out[o] = scaled(pal[i]); out[o + 1] = scaled(pal[n + i]); out[o + 2] = scaled(pal[2 * n + i])
                default: return nil
                }
            }
        }
        return (out, w, h)
    }

    static func packBits(_ d: [UInt8], want: Int) -> [UInt8]? {
        var out = [UInt8](), i = 0
        while i < d.count, out.count < want {
            let n = Int(Int8(bitPattern: d[i])); i += 1
            if n >= 0 {
                guard i + n + 1 <= d.count else { return nil }
                out += d[i...i + n]; i += n + 1
            } else if n != -128 {
                guard i < d.count else { return nil }
                out += [UInt8](repeating: d[i], count: 1 - n); i += 1
            }
        }
        return out
    }

    /// TIFF's LZW: most-significant-bit first, codes from 9 to 12 bits, the
    /// width growing one code early.
    static func tiffLZW(_ d: [UInt8], want: Int) -> [UInt8]? {
        var table: [[UInt8]] = []
        func reset() { table = (0..<256).map { [UInt8($0)] } + [[], []] }
        reset()
        var out = [UInt8](), bits = 0, nbits = 0, pos = 0, size = 9
        var previous: [UInt8]?
        while out.count < want {
            while nbits < size {
                guard pos < d.count else { return out.count >= want ? out : nil }
                bits = bits << 8 | Int(d[pos]); pos += 1; nbits += 8
            }
            let code = (bits >> (nbits - size)) & ((1 << size) - 1)
            nbits -= size; bits &= (1 << nbits) - 1
            if code == 257 { break }
            if code == 256 { reset(); size = 9; previous = nil; continue }
            var entry: [UInt8]
            if code < table.count, code != 256, code != 257 { entry = table[code] }
            else if let p = previous, code == table.count { entry = p + [p[0]] }
            else { return nil }
            out += entry
            if let p = previous, table.count < 4096 {
                table.append(p + [entry[0]])
                if table.count + 1 >= 1 << size, size < 12 { size += 1 }
            }
            previous = entry
        }
        return out
    }
}
