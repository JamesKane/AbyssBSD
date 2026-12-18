// SPDX-License-Identifier: BSD-2-Clause
//
// Images. Whatever layout an image is created from, it is held as one
// premultiplied 32-bit native-endian ARGB plane (cairo's ARGB32), or an A8
// plane for masks, so drawing never converts. Images are immutable, so
// drawing wraps the plane in a cairo surface without copying it.
//
// `original` keeps the bytes as given, for `dataProvider`: Quartz hands back
// the caller's data, and converting the plane back would not round-trip
// straight alpha or gray. For images made from a native plane the two are
// the same array, so nothing is held twice.

import Foundation
internal import CCairo

public final class CGDataProvider: Sendable {
    let bytes: [UInt8]
    public init?(data: Data) { bytes = [UInt8](data) }
    init(bytes: [UInt8]) { self.bytes = bytes }
    public var data: Data? { Data(bytes) }
}

public final class CGImage: Sendable {
    public let width: Int
    public let height: Int
    public let bitsPerComponent: Int
    public let bitsPerPixel: Int
    public let bytesPerRow: Int
    public let colorSpace: CGColorSpace?
    public let bitmapInfo: CGBitmapInfo
    public let isMask: Bool
    public let shouldInterpolate: Bool
    public var alphaInfo: CGImageAlphaInfo { bitmapInfo.alphaInfo }
    public var dataProvider: CGDataProvider? { CGDataProvider(bytes: original) }

    /// The bytes as given (what dataProvider returns).
    let original: [UInt8]
    /// The drawing plane: ARGB32 premultiplied, or A8 for masks / alpha-only.
    let plane: [UInt8]
    let planeStride: Int
    let planeIsA8: Bool

    public init?(width: Int, height: Int, bitsPerComponent: Int, bitsPerPixel: Int, bytesPerRow: Int,
                 space: CGColorSpace, bitmapInfo: CGBitmapInfo, provider: CGDataProvider,
                 decode: UnsafePointer<CGFloat>?, shouldInterpolate: Bool, intent: CGColorRenderingIntent) {
        guard width > 0, height > 0, bitsPerComponent == 8 else { return nil }
        guard let conv = PixelLayout(bitsPerPixel: bitsPerPixel, space: space, info: bitmapInfo) else {
            Unsupported.note("CGImage with \(bitsPerPixel) bpp, \(bitmapInfo.rawValue) info", instead: "no image")
            return nil
        }
        guard Self.fits(provider.bytes.count, width: width, height: height, bytesPerRow: bytesPerRow,
                        bytesPerPixel: conv.bytesPerPixel) else { return nil }
        unsafe Self.noteIgnored(decode: decode, intent: intent)
        self.width = width; self.height = height
        self.bitsPerComponent = 8; self.bitsPerPixel = bitsPerPixel; self.bytesPerRow = bytesPerRow
        self.colorSpace = space; self.bitmapInfo = bitmapInfo; self.isMask = false
        self.shouldInterpolate = shouldInterpolate
        original = provider.bytes
        let isA8 = conv == .alphaOnly
        planeIsA8 = isA8
        planeStride = Int(cairo_format_stride_for_width(isA8 ? CAIRO_FORMAT_A8 : CAIRO_FORMAT_ARGB32, Int32(width)))
        let bytes = provider.bytes
        plane = conv.toNative(bytes.span, width: width, height: height, stride: bytesPerRow, nativeStride: planeStride)
    }

    /// Whether `count` bytes hold `height` rows of `bytesPerRow`, each at
    /// least `width` pixels long (no overflow, no negative strides).
    static func fits(_ count: Int, width: Int, height: Int, bytesPerRow: Int, bytesPerPixel: Int) -> Bool {
        let (row, o1) = width.multipliedReportingOverflow(by: bytesPerPixel)
        let (all, o2) = bytesPerRow.multipliedReportingOverflow(by: height)
        return !o1 && !o2 && bytesPerRow >= row && count >= all
    }

    static func noteIgnored(decode: UnsafePointer<CGFloat>?, intent: CGColorRenderingIntent) {
        if unsafe decode != nil { Unsupported.note("CGImage decode arrays", instead: "samples used as given") }
        if intent != .defaultIntent && intent != .perceptual {
            Unsupported.note("rendering intent \(intent)", instead: "the default intent (the backend is sRGB only)")
        }
    }

    /// An image mask: 8-bit samples where 0 paints and 255 masks out (Quartz's sense).
    public init?(maskWidth width: Int, height: Int, bitsPerComponent: Int, bitsPerPixel: Int,
                 bytesPerRow: Int, provider: CGDataProvider, decode: UnsafePointer<CGFloat>?, shouldInterpolate: Bool) {
        guard width > 0, height > 0, bitsPerComponent == 8, bitsPerPixel == 8,
              Self.fits(provider.bytes.count, width: width, height: height, bytesPerRow: bytesPerRow,
                        bytesPerPixel: 1) else { return nil }
        unsafe Self.noteIgnored(decode: decode, intent: .defaultIntent)
        self.width = width; self.height = height; self.bitsPerComponent = 8; self.bitsPerPixel = 8
        self.bytesPerRow = bytesPerRow; colorSpace = nil; bitmapInfo = CGBitmapInfo(alphaInfo: .alphaOnly)
        isMask = true; self.shouldInterpolate = shouldInterpolate
        original = provider.bytes
        planeIsA8 = true
        planeStride = Int(cairo_format_stride_for_width(CAIRO_FORMAT_A8, Int32(width)))
        var p = [UInt8](repeating: 0, count: planeStride * height)
        for y in 0..<height { for x in 0..<width { p[y * planeStride + x] = 255 - provider.bytes[y * bytesPerRow + x] } }
        plane = p
    }

    /// From a native plane (makeImage, PNG decode).
    init(nativeARGB plane: [UInt8], width: Int, height: Int, stride: Int, opaque: Bool, space: CGColorSpace? = nil) {
        self.width = width; self.height = height; bitsPerComponent = 8; bitsPerPixel = 32
        bytesPerRow = stride; colorSpace = space ?? .sRGBSpace
        bitmapInfo = CGBitmapInfo(rawValue: (opaque ? CGImageAlphaInfo.noneSkipFirst : .premultipliedFirst).rawValue
                                  | CGBitmapInfo.byteOrder32Little.rawValue)
        isMask = false; shouldInterpolate = true
        original = plane; self.plane = plane; planeStride = stride; planeIsA8 = false
    }

    init(nativeA8 plane: [UInt8], width: Int, height: Int, stride: Int) {
        self.width = width; self.height = height; bitsPerComponent = 8; bitsPerPixel = 8
        bytesPerRow = stride; colorSpace = nil; bitmapInfo = CGBitmapInfo(alphaInfo: .alphaOnly)
        isMask = false; shouldInterpolate = true
        original = plane; self.plane = plane; planeStride = stride; planeIsA8 = true
    }

    public func cropping(to rect: CGRect) -> CGImage? {
        let r = rect.integral.intersection(CGRect(x: 0, y: 0, width: width, height: height))
        guard !r.isNull, r.width > 0, r.height > 0 else { return nil }
        let x0 = Int(r.minX), y0 = Int(r.minY), w = Int(r.width), h = Int(r.height)
        let bpp = planeIsA8 ? 1 : 4
        let fmt = planeIsA8 ? CAIRO_FORMAT_A8 : CAIRO_FORMAT_ARGB32
        let stride = Int(cairo_format_stride_for_width(fmt, Int32(w)))
        var out = [UInt8](repeating: 0, count: stride * h)
        for y in 0..<h {
            let s = (y0 + y) * planeStride + x0 * bpp
            out.replaceSubrange(y * stride..<(y * stride + w * bpp), with: plane[s..<(s + w * bpp)])
        }
        return planeIsA8 ? CGImage(nativeA8: out, width: w, height: h, stride: stride)
                         : CGImage(nativeARGB: out, width: w, height: h, stride: stride, opaque: alphaInfo == .noneSkipFirst)
    }

    /// Run `body` with a cairo surface over the plane itself (no copy); nil
    /// if cairo cannot wrap it. cairo never writes to a source, so the
    /// const-ness is only in the spelling. The surface is only valid inside
    /// `body`: a caller that sets it as a source must replace that source
    /// before returning.
    func withSurface<R>(_ body: (OpaquePointer) -> R) -> R? {
        let fmt = planeIsA8 ? CAIRO_FORMAT_A8 : CAIRO_FORMAT_ARGB32
        return unsafe plane.withUnsafeBytes { buf -> R? in
            guard let base = buf.baseAddress,
                  let s = unsafe CairoSurface(cairo_image_surface_create_for_data(
                      UnsafeMutablePointer(mutating: base.assumingMemoryBound(to: UInt8.self)), fmt,
                      Int32(width), Int32(height), Int32(planeStride))) else { return nil }
            return unsafe body(s.raw)
        }
    }
}

/// The pixel layouts Otorongo's CoreGraphics accepts, and their conversion
/// to and from the native plane.
enum PixelLayout: Equatable {
    case native                 // ARGB32 premultiplied, native (little) endian: B G R A in memory
    case nativeOpaque           // xRGB32 native endian
    case rgbaPremultiplied      // R G B A bytes (premultipliedLast, big/default order)
    case argbPremultipliedBytes // A R G B bytes (premultipliedFirst, big order)
    case rgbaStraight           // R G B A, not premultiplied (last)
    case rgbx                   // R G B x (noneSkipLast)
    case gray                   // 8-bit gray, no alpha
    case alphaOnly              // 8-bit alpha

    init?(bitsPerPixel bpp: Int, space: CGColorSpace?, info: CGBitmapInfo) {
        let a = info.alphaInfo, o = info.byteOrder
        let little = o == CGBitmapInfo.byteOrder32Little.rawValue
        let big = o == 0 || o == CGBitmapInfo.byteOrder32Big.rawValue
        switch (bpp, space?.model, a) {
        case (8, nil, .alphaOnly), (8, .some(_), .alphaOnly): self = .alphaOnly
        case (8, .monochrome, .none): self = .gray
        case (32, .rgb, .premultipliedFirst) where little: self = .native
        case (32, .rgb, .noneSkipFirst) where little: self = .nativeOpaque
        case (32, .rgb, .premultipliedLast) where big: self = .rgbaPremultiplied
        case (32, .rgb, .premultipliedFirst) where big: self = .argbPremultipliedBytes
        case (32, .rgb, .last) where big: self = .rgbaStraight
        case (32, .rgb, .noneSkipLast) where big: self = .rgbx
        default: return nil
        }
    }

    var bytesPerPixel: Int { (self == .gray || self == .alphaOnly) ? 1 : 4 }

    /// Convert to the native plane (ARGB32 premultiplied, or A8 for alphaOnly).
    func toNative(_ src: Span<UInt8>, width: Int, height: Int, stride: Int, nativeStride ns: Int) -> [UInt8] {
        var out = [UInt8](repeating: 0, count: ns * height)
        var o = out.mutableSpan
        let bpp = bytesPerPixel
        for y in 0..<height {
            for x in 0..<width {
                let s = y * stride + x * bpp
                if self == .alphaOnly { o[y * ns + x] = src[s]; continue }
                let d = y * ns + x * 4
                var r: UInt8 = 0, g: UInt8 = 0, b: UInt8 = 0, a: UInt8 = 255
                switch self {
                case .alphaOnly: break
                case .native: b = src[s]; g = src[s + 1]; r = src[s + 2]; a = src[s + 3]
                case .nativeOpaque: b = src[s]; g = src[s + 1]; r = src[s + 2]
                case .rgbaPremultiplied: r = src[s]; g = src[s + 1]; b = src[s + 2]; a = src[s + 3]
                case .argbPremultipliedBytes: a = src[s]; r = src[s + 1]; g = src[s + 2]; b = src[s + 3]
                case .rgbaStraight:
                    a = src[s + 3]
                    r = Self.mul(src[s], a); g = Self.mul(src[s + 1], a); b = Self.mul(src[s + 2], a)
                case .rgbx: r = src[s]; g = src[s + 1]; b = src[s + 2]
                case .gray: r = src[s]; g = r; b = r
                }
                o[d] = b; o[d + 1] = g; o[d + 2] = r; o[d + 3] = a
            }
        }
        _ = consume o
        return out
    }

    /// Convert the pixels `xs` x `ys` of a native plane back into this
    /// layout (for contexts over caller memory in a non-native layout).
    func fromNative(_ src: Span<UInt8>, nativeStride ns: Int, into dst: inout MutableSpan<UInt8>, stride: Int,
                    xs: Range<Int>, ys: Range<Int>) {
        let bpp = bytesPerPixel
        for y in ys {
            for x in xs {
                let d = y * stride + x * bpp
                if self == .alphaOnly { dst[d] = src[y * ns + x]; continue }
                let s = y * ns + x * 4
                let b = src[s], g = src[s + 1], r = src[s + 2], a = src[s + 3]
                switch self {
                case .native: dst[d] = b; dst[d + 1] = g; dst[d + 2] = r; dst[d + 3] = a
                case .nativeOpaque: dst[d] = b; dst[d + 1] = g; dst[d + 2] = r; dst[d + 3] = 255
                case .rgbaPremultiplied: dst[d] = r; dst[d + 1] = g; dst[d + 2] = b; dst[d + 3] = a
                case .argbPremultipliedBytes: dst[d] = a; dst[d + 1] = r; dst[d + 2] = g; dst[d + 3] = b
                case .rgbaStraight:
                    dst[d] = Self.div(r, a); dst[d + 1] = Self.div(g, a); dst[d + 2] = Self.div(b, a); dst[d + 3] = a
                case .rgbx: dst[d] = r; dst[d + 1] = g; dst[d + 2] = b; dst[d + 3] = 255
                case .gray:
                    // Rec. 709 luma of the premultiplied-over-black colour.
                    dst[d] = ColorMath.luma8(r, g, b)
                case .alphaOnly: break
                }
            }
        }
    }

    static func mul(_ c: UInt8, _ a: UInt8) -> UInt8 { UInt8((Int(c) * Int(a) + 127) / 255) }
    static func div(_ c: UInt8, _ a: UInt8) -> UInt8 { a == 0 ? 0 : UInt8(min(255, (Int(c) * 255 + Int(a) / 2) / Int(a))) }
}

// MARK: - PNG (Otorongo-internal; on a Mac this is ImageIO's job)

extension CGImage {
    /// Decode a PNG. For Otorongo's own tools and tests (refcheck); apps get
    /// images through AppKit's NSImage.
    @_spi(Otorongo)
    public static func decodePNG(_ data: Data) -> CGImage? {
        final class Reader { var bytes: [UInt8]; var pos = 0; init(_ b: [UInt8]) { bytes = b } }
        let reader = Reader([UInt8](data))
        let box = unsafe Unmanaged.passRetained(reader)
        defer { unsafe box.release() }
        guard let s = unsafe cairo_image_surface_create_from_png_stream({ closure, buf, len in
            let r = unsafe Unmanaged<Reader>.fromOpaque(closure!).takeUnretainedValue()
            let n = Int(len)
            guard r.pos + n <= r.bytes.count else { return CAIRO_STATUS_READ_ERROR }
            unsafe r.bytes.withUnsafeBytes { unsafe memcpy(buf!, $0.baseAddress! + r.pos, n) }
            r.pos += n
            return CAIRO_STATUS_SUCCESS
        }, unsafe box.toOpaque()) else { return nil }
        defer { unsafe cairo_surface_destroy(s) }
        guard unsafe cairo_surface_status(s) == CAIRO_STATUS_SUCCESS else { return nil }
        return unsafe CGImage(surface: s)
    }

    /// Copy a cairo image surface (ARGB32, RGB24 or A8) into a CGImage, in
    /// `space` (sRGB when nil).
    convenience init?(surface s: OpaquePointer, space: CGColorSpace? = nil) {
        unsafe cairo_surface_flush(s)
        let fmt = unsafe cairo_image_surface_get_format(s)
        let w = unsafe Int(cairo_image_surface_get_width(s)), h = unsafe Int(cairo_image_surface_get_height(s))
        let stride = unsafe Int(cairo_image_surface_get_stride(s))
        guard w > 0, h > 0, let p = unsafe cairo_image_surface_get_data(s) else { return nil }
        let bytes = unsafe Array(UnsafeBufferPointer(start: p, count: stride * h))
        switch fmt {
        case CAIRO_FORMAT_ARGB32:
            self.init(nativeARGB: bytes, width: w, height: h, stride: stride, opaque: false, space: space)
        case CAIRO_FORMAT_RGB24:
            var b = bytes
            for y in 0..<h { for x in 0..<w { b[y * stride + x * 4 + 3] = 255 } }
            self.init(nativeARGB: b, width: w, height: h, stride: stride, opaque: true, space: space)
        case CAIRO_FORMAT_A8: self.init(nativeA8: bytes, width: w, height: h, stride: stride)
        default: return nil
        }
    }

    /// Encode as PNG.
    @_spi(Otorongo)
    public func pngData() -> Data? {
        final class Writer { var bytes: [UInt8] = [] }
        let w = Writer()
        let box = unsafe Unmanaged.passRetained(w)
        defer { unsafe box.release() }
        let st = unsafe withSurface { s in
            unsafe cairo_surface_write_to_png_stream(s, { closure, buf, len in
                let wr = unsafe Unmanaged<Writer>.fromOpaque(closure!).takeUnretainedValue()
                unsafe wr.bytes.append(contentsOf: UnsafeBufferPointer(start: buf, count: Int(len)))
                return CAIRO_STATUS_SUCCESS
            }, unsafe box.toOpaque())
        }
        return st == CAIRO_STATUS_SUCCESS ? Data(w.bytes) : nil
    }

    /// The premultiplied pixel at (x, y), y counted from the top row, as
    /// (r, g, b, a) bytes. For tests and refcheck.
    @_spi(Otorongo)
    public func pixel(x: Int, y: Int) -> (r: UInt8, g: UInt8, b: UInt8, a: UInt8) {
        guard x >= 0, y >= 0, x < width, y < height else { return (0, 0, 0, 0) }
        if planeIsA8 { let a = plane[y * planeStride + x]; return (0, 0, 0, a) }
        let i = y * planeStride + x * 4
        return (plane[i + 2], plane[i + 1], plane[i], plane[i + 3])
    }
}
