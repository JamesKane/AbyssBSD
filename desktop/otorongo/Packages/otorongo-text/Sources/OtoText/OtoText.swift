// SPDX-License-Identifier: BSD-2-Clause
//
// OtoText: the text engine under AppKit's text classes (and, later, a
// CoreText face). Fonts, shaping with fallback by coverage, and drawing
// shaped runs into a CGContext. Internal to Otorongo (SPI).
//
// Shaping is at fractional, unhinted advances, as Quartz and ATS laid text
// out. Runs are cached by the text's bytes, size and font chain.
//
// Direction: a caller that has resolved the text's bidi levels (the layout
// engine does, per paragraph) shapes each run in its direction; `.automatic`
// resolves UAX #9 over the whole string as one left-to-right-by-default line
// and returns its glyphs in visual order (menus, labels, titles). Glyphs of a
// right-to-left run are in visual order with descending clusters.

import Foundation
import Synchronization
internal import COtoText
internal import OtoTextModel
@_spi(Otorongo) import CoreGraphics

/// The NUL-terminated UTF-8 a C call wrote into `buf`, decoded as bytes.
private func string(fromC buf: [CChar]) -> String {
    String(decoding: buf.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
}

@_spi(Otorongo)
public enum FontLibrary {
    /// Make the fonts in `directory` available to matching (a theme's fonts).
    @discardableResult
    public static func addDirectory(_ directory: String) -> Bool {
        unsafe oto_text_add_font_dir(directory) != 0
    }
}

/// One face of one font file. Sizes are given when it is used.
/// (`@unchecked Sendable`: the handle is a C object, which guards its own
/// shaping state with a lock; everything else is immutable.)
@_spi(Otorongo)
@safe // owns its font handle, closed in deinit; `handle` is internal and every read is an `unsafe` call
public final class Font: @unchecked Sendable, Hashable, CustomStringConvertible {
    let handle: OpaquePointer
    public let path: String
    public let index: Int
    public let family: String
    public let style: String

    public init?(path: String, index: Int = 0) {
        guard let h = unsafe oto_font_open(path, Int32(index)) else { return nil }
        unsafe handle = unsafe h
        self.path = path
        self.index = index
        var buf = [CChar](repeating: 0, count: 256)
        unsafe oto_font_family(h, &buf, buf.count)
        family = string(fromC: buf)
        unsafe oto_font_style(h, &buf, buf.count)
        style = string(fromC: buf)
    }

    deinit { unsafe oto_font_close(handle) }

    public enum Weight: Int32, Sendable { case regular = 80, bold = 200 }

    /// The font fontconfig matches for `family`. With `exactFamily`, only a
    /// face of that family counts, not a substitute wearing its name.
    public static func matching(family: String, weight: Weight = .regular, italic: Bool = false,
                                exactFamily: Bool = true) -> Font? {
        var path = [CChar](repeating: 0, count: 4096)
        var index: Int32 = 0, exact: Int32 = 0
        guard unsafe oto_text_match(family, weight.rawValue, italic ? 100 : 0, &path, path.count, &index, &exact) != 0,
              !exactFamily || exact != 0 else { return nil }
        return Font(path: string(fromC: path), index: Int(index))
    }

    public func hasGlyph(for scalar: Unicode.Scalar) -> Bool { unsafe oto_font_has_glyph(handle, scalar.value) != 0 }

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
        unsafe oto_font_get_metrics(handle, Double(size), &m)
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

    /// The same run with `tracking` added once per spacing unit
    /// (letter-spacing): after the last glyph of a cluster and of any
    /// zero-advance marks that follow it, so marks stay on their bases and a
    /// ligature or a multi-glyph cluster is spaced once.
    public func tracked(_ tracking: CGFloat) -> ShapedRun {
        guard tracking != 0 else { return self }
        var g = glyphs, clusters = 0
        for i in g.indices {
            let ends = i == g.count - 1
                || (g[i + 1].cluster != g[i].cluster && g[i + 1].advance.width != 0)
            guard ends else { continue }
            g[i].advance.width += tracking
            clusters += 1
        }
        return ShapedRun(text: text, size: size, fonts: fonts, glyphs: g,
                         width: width + tracking * CGFloat(clusters), missing: missing)
    }

    /// The x offset of each glyph's origin from the run's start.
    public var positions: [CGFloat] {
        var x: CGFloat = 0
        return glyphs.map { g in defer { x += g.advance.width }; return x }
    }
}

@_spi(Otorongo)
public enum Shaper {
    /// The text's bytes, not the String: Strings compare by canonical
    /// equivalence, and "é" precomposed and decomposed shape differently.
    private struct Key: Hashable { let text: [UInt8]; let size: CGFloat; let fonts: [Font]; let direction: Direction }

    /// How a string is shaped.
    public enum Direction: Sendable, Hashable {
        /// One run, left to right.
        case leftToRight
        /// One run, right to left: its glyphs are in visual order.
        case rightToLeft
        /// UAX #9 over the string (paragraph direction by its first strong
        /// character): runs by level, shaped in their directions, joined in
        /// visual order. Text with nothing right-to-left in it is one
        /// left-to-right run.
        case automatic
    }
    private static let cache = Mutex<[Key: ShapedRun]>([:])
    private static let cacheLimit = 4096

    /// Shape `text` at `size`. Each character (grapheme cluster) is drawn
    /// from the first font in `fonts` that has all of it; runs of characters
    /// from one font are shaped together, so kerning and ligatures work
    /// within a run.
    public static func shape(_ text: String, size: CGFloat, fonts: [Font], direction: Direction = .automatic) -> ShapedRun {
        precondition(!fonts.isEmpty, "a font chain needs a font")
        let key = Key(text: Array(text.utf8), size: size, fonts: fonts, direction: direction)
        if let hit = cache.withLock({ $0[key] }) { return hit }
        let run = shapeUncached(text, size: size, fonts: fonts, direction: direction)
        cache.withLock {
            if $0.count >= cacheLimit { $0.removeAll(keepingCapacity: true) }
            $0[key] = run
        }
        return run
    }

    static func shapeUncached(_ text: String, size: CGFloat, fonts: [Font], direction: Direction) -> ShapedRun {
        if direction == .automatic {
            let units = Array(text.utf16)
            guard Bidi.mayNeedBidi(units) else { return shapeUncached(text, size: size, fonts: fonts, direction: .leftToRight) }
            let para = BidiParagraph(utf16: units)
            guard para.isMixed else { return shapeUncached(text, size: size, fonts: fonts, direction: .leftToRight) }
            // Each level run is shaped alone and its glyphs placed in visual order;
            // clusters stay offsets in `text`'s UTF-8.
            var offsets = [0]   // UTF-8 offset of each UTF-16 unit boundary
            var u8 = 0
            for sc in text.unicodeScalars {
                u8 += sc.utf8.count
                offsets.append(u8)
                if sc.utf16.count == 2 { offsets.append(u8) }
            }
            var glyphs: [Glyph] = [], missing: [Unicode.Scalar] = []
            for r in para.visualRuns(in: 0..<units.count) {
                let piece = String(decoding: units[r.range], as: UTF16.self)
                let sub = shapeUncached(piece, size: size, fonts: fonts, direction: r.isRightToLeft ? .rightToLeft : .leftToRight)
                for var g in sub.glyphs { g.cluster += offsets[r.range.lowerBound]; glyphs.append(g) }
                missing += sub.missing
            }
            let width = glyphs.reduce(CGFloat(0)) { $0 + $1.advance.width }
            return ShapedRun(text: text, size: size, fonts: fonts, glyphs: glyphs, width: width, missing: missing)
        }
        let rtl = direction == .rightToLeft
        let (items, missing) = itemize(text, fontCount: fonts.count) { fonts[$0].hasGlyph(for: $1) }
        var groups: [[Glyph]] = []
        let bytes = Array(text.utf8)
        for (fi, range) in items {
            var glyphs: [Glyph] = []
            let slice = Array(bytes[range])
            // Shape into room for twice the bytes; a text that makes more
            // glyphs than that is shaped again into the size it asked for.
            func shapeInto(_ cap: Int) -> (Int32, [oto_glyph]) {
                var n: Int32 = 0
                let buf = unsafe [oto_glyph](unsafeUninitializedCapacity: cap) { out, count in
                    n = unsafe slice.withUnsafeBufferPointer { s in
                        unsafe s.withMemoryRebound(to: CChar.self) {
                            unsafe oto_font_shape_dir(fonts[fi].handle, $0.baseAddress, Int32($0.count), Double(size), rtl ? 1 : 0,
                                           out.baseAddress, Int32(cap))
                        }
                    }
                    count = Int(min(max(n, 0), Int32(cap)))
                }
                return (n, buf)
            }
            var (n, buf) = shapeInto(max(16, slice.count * 2))
            if Int(n) > buf.count { (n, buf) = shapeInto(Int(n)) }
            for g in buf {
                glyphs.append(Glyph(id: g.glyph, font: fi, cluster: range.lowerBound + Int(g.cluster),
                                    advance: CGSize(width: g.x_advance, height: g.y_advance),
                                    offset: CGSize(width: g.x_offset, height: g.y_offset)))
            }
            groups.append(glyphs)
        }
        // A right-to-left run's font items are in logical order; on the screen the last is first.
        let glyphs = (rtl ? groups.reversed() : groups).flatMap { $0 }
        let width = glyphs.reduce(CGFloat(0)) { $0 + $1.advance.width }
        return ShapedRun(text: text, size: size, fonts: fonts, glyphs: glyphs, width: width, missing: missing)
    }

    /// Split `text` by coverage, a whole character (grapheme cluster) at a
    /// time, so no cluster (a base and its marks, an emoji sequence, a Hangul
    /// syllable in jamo) is split across fonts. Each character goes to the
    /// first font that `covers` all its scalars, else the first that has its
    /// base, else font 0. Returns (font index, UTF-8 byte range) runs and the
    /// scalars no font has.
    static func itemize(_ text: String, fontCount: Int, covers: (Int, Unicode.Scalar) -> Bool)
        -> (items: [(Int, Range<Int>)], missing: [Unicode.Scalar]) {
        var items: [(Int, Range<Int>)] = []
        var missing: [Unicode.Scalar] = []
        var offset = 0
        let fonts = 0..<fontCount
        for ch in text {
            let n = ch.utf8.count
            // Joiners and variation selectors are not in fonts' character maps.
            let needed = ch.unicodeScalars.filter { !$0.properties.isDefaultIgnorableCodePoint }
            let f = fonts.first { fi in needed.allSatisfy { covers(fi, $0) } }
                ?? needed.first.flatMap { base in fonts.first { covers($0, base) } }
                ?? 0
            for sc in needed where !sc.properties.isWhitespace && !fonts.contains(where: { covers($0, sc) }) {
                missing.append(sc)
            }
            if let last = items.last, last.0 == f {
                items[items.count - 1] = (f, last.1.lowerBound..<(offset + n))
            } else {
                items.append((f, offset..<(offset + n)))
            }
            offset += n
        }
        return (items, missing)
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
        unsafe _withBackend { cr, _ in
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
                unsafe oto_font_draw(UnsafeMutableRawPointer(cr), run.fonts[f].handle, Double(run.size), ids, xs, ys,
                              Int32(ids.count), rendering.antialias ? 1 : 0, rendering.hinting ? 1 : 0)
                start = end
            }
        }
    }
}
