// SPDX-License-Identifier: BSD-2-Clause
//
// OtoText: the text engine under AppKit's text classes (and, later, a
// CoreText face). Fonts, shaping with fallback by coverage, and drawing
// shaped runs into a CGContext. Internal to Otorongo (SPI).
//
// Shaping is at fractional, unhinted advances, as Quartz and ATS laid text
// out. Runs are cached by text, size and font chain.
//
// Not here yet (PHASE1 P1.8): bidirectional text and line breaking. Text
// that needs them is laid out left to right on one line, and the first such
// use is reported once (no silent stubs). Phase 5 brings UAX #9 and #14.

import Foundation
import Synchronization
import COtoText
@_spi(Otorongo) import CoreGraphics

@_spi(Otorongo)
public enum FontLibrary {
    /// Make the fonts in `directory` available to matching (a theme's fonts).
    @discardableResult
    public static func addDirectory(_ directory: String) -> Bool {
        oto_text_add_font_dir(directory) != 0
    }
}

/// One face of one font file. Sizes are given when it is used.
@_spi(Otorongo)
public final class Font: @unchecked Sendable, Hashable, CustomStringConvertible {
    let handle: OpaquePointer
    public let path: String
    public let index: Int
    public let family: String
    public let style: String

    public init?(path: String, index: Int = 0) {
        guard let h = oto_font_open(path, Int32(index)) else { return nil }
        handle = h
        self.path = path
        self.index = index
        var buf = [CChar](repeating: 0, count: 256)
        oto_font_family(h, &buf, buf.count)
        family = String(decoding: buf.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
        oto_font_style(h, &buf, buf.count)
        style = String(decoding: buf.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    deinit { oto_font_close(handle) }

    public enum Weight: Int32, Sendable { case regular = 80, bold = 200 }

    /// The font fontconfig matches for `family`. With `exactFamily`, only a
    /// face of that family counts, not a substitute wearing its name.
    public static func matching(family: String, weight: Weight = .regular, italic: Bool = false,
                                exactFamily: Bool = true) -> Font? {
        var path = [CChar](repeating: 0, count: 4096)
        var index: Int32 = 0, exact: Int32 = 0
        guard oto_text_match(family, weight.rawValue, italic ? 100 : 0, &path, path.count, &index, &exact) != 0,
              !exactFamily || exact != 0 else { return nil }
        let p = String(decoding: path.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
        return Font(path: p, index: Int(index))
    }

    public func hasGlyph(for scalar: Unicode.Scalar) -> Bool { oto_font_has_glyph(handle, scalar.value) != 0 }

    public struct Metrics: Equatable, Sendable {
        public var unitsPerEm: CGFloat
        public var ascent: CGFloat
        public var descent: CGFloat
        public var leading: CGFloat
        public var xHeight: CGFloat
        public var capHeight: CGFloat
        /// Baseline to baseline.
        public var lineHeight: CGFloat { ascent + descent + leading }
    }

    public func metrics(size: CGFloat) -> Metrics {
        var m = oto_font_metrics()
        oto_font_get_metrics(handle, Double(size), &m)
        return Metrics(unitsPerEm: CGFloat(m.units_per_em), ascent: CGFloat(m.ascent), descent: CGFloat(m.descent),
                       leading: CGFloat(m.leading), xHeight: CGFloat(m.x_height), capHeight: CGFloat(m.cap_height))
    }

    public var description: String { "Font(\(family) \(style))" }
    public static func == (l: Font, r: Font) -> Bool { l.path == r.path && l.index == r.index }
    public func hash(into h: inout Hasher) { h.combine(path); h.combine(index) }
}

/// A shaped glyph.
@_spi(Otorongo)
public struct Glyph: Equatable, Sendable {
    public var id: UInt32
    /// Which font of the run's chain it comes from.
    public var font: Int
    /// The UTF-8 byte offset, in the run's text, of the cluster it belongs to.
    public var cluster: Int
    public var advance: CGSize
    public var offset: CGSize
}

/// Text shaped at a size with a chain of fonts: what drawing and measuring use.
@_spi(Otorongo)
public struct ShapedRun: Sendable {
    public let text: String
    public let size: CGFloat
    public let fonts: [Font]
    public let glyphs: [Glyph]
    /// The sum of the advances.
    public let width: CGFloat
    /// Scalars no font in the chain could draw (they shaped as .notdef).
    public let missing: [Unicode.Scalar]

    /// The same run with `tracking` added to every glyph's advance (letter-spacing).
    public func tracked(_ tracking: CGFloat) -> ShapedRun {
        guard tracking != 0 else { return self }
        let g = glyphs.map { var x = $0; x.advance.width += tracking; return x }
        return ShapedRun(text: text, size: size, fonts: fonts, glyphs: g,
                         width: width + tracking * CGFloat(g.count), missing: missing)
    }

    /// The x offset of each glyph's origin from the run's start.
    public var positions: [CGFloat] {
        var x: CGFloat = 0
        return glyphs.map { g in defer { x += g.advance.width }; return x }
    }
}

@_spi(Otorongo)
public enum Shaper {
    private struct Key: Hashable { let text: String; let size: CGFloat; let fonts: [Font] }
    private static let cache = Mutex<[Key: ShapedRun]>([:])
    private static let cacheLimit = 4096

    /// Shape `text` at `size`. Each scalar is drawn from the first font in
    /// `fonts` that has it; runs of scalars from one font are shaped
    /// together, so kerning and ligatures work within a run.
    public static func shape(_ text: String, size: CGFloat, fonts: [Font]) -> ShapedRun {
        precondition(!fonts.isEmpty, "a font chain needs a font")
        let key = Key(text: text, size: size, fonts: fonts)
        if let hit = cache.withLock({ $0[key] }) { return hit }
        let run = shapeUncached(text, size: size, fonts: fonts)
        cache.withLock {
            if $0.count >= cacheLimit { $0.removeAll(keepingCapacity: true) }
            $0[key] = run
        }
        return run
    }

    static func shapeUncached(_ text: String, size: CGFloat, fonts: [Font]) -> ShapedRun {
        if text.unicodeScalars.contains(where: Self.needsBidi) {
            Unsupported.once("right-to-left text", instead: "laid out left to right")
        }
        // Itemize by coverage: (font index, UTF-8 byte range).
        var items: [(Int, Range<Int>)] = []
        var missing: [Unicode.Scalar] = []
        var offset = 0
        for scalar in text.unicodeScalars {
            let n = String(scalar).utf8.count
            let isMark = scalar.properties.generalCategory == .nonspacingMark
                || scalar.properties.generalCategory == .enclosingMark
                || scalar.value == 0x200D || (0xFE00...0xFE0F).contains(scalar.value)
            var f = fonts.firstIndex { $0.hasGlyph(for: scalar) }
            if f == nil {
                if !isMark && !scalar.properties.isWhitespace { missing.append(scalar) }
                f = 0
            }
            // A combining mark stays with the item before it, so it shapes with its base.
            if isMark, let last = items.last {
                items[items.count - 1] = (last.0, last.1.lowerBound..<(offset + n))
            } else if let last = items.last, last.0 == f! {
                items[items.count - 1] = (last.0, last.1.lowerBound..<(offset + n))
            } else {
                items.append((f!, offset..<(offset + n)))
            }
            offset += n
        }

        var glyphs: [Glyph] = []
        let bytes = Array(text.utf8)
        for (fi, range) in items {
            let slice = Array(bytes[range])
            var cap = max(16, slice.count * 2)
            var buf = [oto_glyph](repeating: oto_glyph(), count: cap)
            var n: Int32 = slice.withUnsafeBufferPointer { s in
                s.withMemoryRebound(to: CChar.self) { oto_font_shape(fonts[fi].handle, $0.baseAddress, Int32($0.count), Double(size), &buf, Int32(cap)) }
            }
            if n > Int32(cap) {
                cap = Int(n)
                buf = [oto_glyph](repeating: oto_glyph(), count: cap)
                n = slice.withUnsafeBufferPointer { s in
                    s.withMemoryRebound(to: CChar.self) { oto_font_shape(fonts[fi].handle, $0.baseAddress, Int32($0.count), Double(size), &buf, Int32(cap)) }
                }
            }
            for g in buf.prefix(Int(max(n, 0))) {
                glyphs.append(Glyph(id: g.glyph, font: fi, cluster: range.lowerBound + Int(g.cluster),
                                    advance: CGSize(width: g.x_advance, height: g.y_advance),
                                    offset: CGSize(width: g.x_offset, height: g.y_offset)))
            }
        }
        let width = glyphs.reduce(CGFloat(0)) { $0 + $1.advance.width }
        return ShapedRun(text: text, size: size, fonts: fonts, glyphs: glyphs, width: width, missing: missing)
    }

    static func needsBidi(_ s: Unicode.Scalar) -> Bool {
        switch s.value {
        case 0x0590...0x08FF, 0xFB1D...0xFDFF, 0xFE70...0xFEFF, 0x10800...0x10FFF, 0x1E800...0x1EFFF: return true
        default: return false
        }
    }
}

/// How glyphs are rasterized.
@_spi(Otorongo)
public struct TextRendering: Sendable, Equatable {
    public var antialias: Bool
    public var hinting: Bool
    public init(antialias: Bool = true, hinting: Bool = false) { self.antialias = antialias; self.hinting = hinting }
    /// Jaguar's default for CRTs: grayscale smoothing, no hinting. To be
    /// confirmed against the references (PHASE1 P1.18).
    public static let jaguar = TextRendering()
}

extension CGContext {
    /// Draw `run` with its baseline starting at `origin` (user space), in the
    /// current fill colour, through the context's full state.
    @_spi(Otorongo)
    public func draw(_ run: ShapedRun, at origin: CGPoint, rendering: TextRendering = .jaguar) {
        guard !run.glyphs.isEmpty else { return }
        _withBackend { cr, _ in
            // One draw call per consecutive glyphs of one font.
            var start = 0
            var penX = origin.x
            while start < run.glyphs.count {
                let f = run.glyphs[start].font
                var end = start
                var ids: [UInt32] = [], xs: [Double] = [], ys: [Double] = []
                while end < run.glyphs.count && run.glyphs[end].font == f {
                    let g = run.glyphs[end]
                    ids.append(g.id)
                    xs.append(Double(penX + g.offset.width))
                    ys.append(Double(origin.y + g.offset.height))
                    penX += g.advance.width
                    end += 1
                }
                oto_font_draw(UnsafeMutableRawPointer(cr), run.fonts[f].handle, Double(run.size), ids, xs, ys,
                              Int32(ids.count), rendering.antialias ? 1 : 0, rendering.hinting ? 1 : 0)
                start = end
            }
        }
    }
}

enum Unsupported {
    private static let seen = Mutex<Set<String>>([])
    static func once(_ what: String, instead: String) {
        guard seen.withLock({ $0.insert(what).inserted }) else { return }
        FileHandle.standardError.write(Data("OtoText: unsupported: \(what); \(instead) (first use only)\n".utf8))
    }
}
