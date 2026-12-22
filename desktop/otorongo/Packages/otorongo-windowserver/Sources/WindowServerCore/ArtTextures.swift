// SPDX-License-Identifier: BSD-2-Clause
//
// The WindowServer's own art as wlroots textures (PHASE2 P2.9–P2.11): the
// bitmaps under Art/ are drawn through Appearance and CoreGraphics, and
// uploaded here with `wlr_texture_from_pixels` (DRM_FORMAT_ARGB8888, which
// is premultiplied BGRA in memory, the layout `ArtBitmap` has).
//
// Shadows and grips are shared: one set of textures per (kind, scale). A
// shadow is nine textures cut from its nine-slice; the scene stretches the
// edges and the middle over each window, so no frame ever blurs.

@_spi(Otorongo) import CoreGraphics
import CWlroots
@_spi(Otorongo) import Appearance

/// Where the nine pieces of a shadow go around a window, in layout points:
/// row-major, top-left first. Inline, because every commit of a framed
/// window lays its shadow out again, and that is on the frame path.
package struct ShadowLayout: Equatable {
    package var pieces: InlineArray<9, Rect>

    package static func == (a: ShadowLayout, b: ShadowLayout) -> Bool {
        for i in 0..<9 where a.pieces[i] != b.pieces[i] { return false }
        return true
    }
}

@safe // owns every texture it uploads and destroys them in deinit; renderer is private
package final class ArtTextures {
    /// What the next textures are made with; replaced after `dropTextures`.
    package var renderer: UnsafeMutablePointer<wlr_renderer>
    private struct ShadowKey: Hashable { var kind: ShadowArt.Kind; var scale: CGFloat }
    @safe // textures are borrowed from ArtTextures, which destroys them in deinit; the array is unsafe-typed, so each use is marked
    package struct ShadowPieces {
        package let slices: ShadowArt.Slices
        /// Row-major, top-left first; nil where a piece is empty.
        package let textures: [UnsafeMutablePointer<wlr_texture>?]
    }
    private var shadows: [ShadowKey: ShadowPieces] = [:]
    private var grips: [CGFloat: UnsafeMutablePointer<wlr_texture>] = unsafe [:]
    @safe // the texture is borrowed from ArtTextures, which destroys it in deinit; `texture` is unsafe-typed, so each use is marked
    package struct Pointer {
        package let texture: UnsafeMutablePointer<wlr_texture>
        /// Its size and hotspot in layout points.
        package let size: Int32, hotX: Int32, hotY: Int32
    }
    private struct PointerKey: Hashable { var shape: PointerArt.Shape; var scale: CGFloat }
    private var pointers: [PointerKey: Pointer] = [:]
    /// Uploads made, all told: the cache's witness.
    package private(set) var uploads = 0

    package init(renderer: UnsafeMutablePointer<wlr_renderer>) { unsafe self.renderer = unsafe renderer }

    deinit { destroyAll() }

    /// Destroy every texture, before the renderer they belong to goes: who
    /// shows one asks for it again.
    package func dropTextures() {
        destroyAll()
        shadows = [:]
        unsafe grips = unsafe [:]
        pointers = [:]
    }

    private func destroyAll() {
        for p in shadows.values { for unsafe t in unsafe p.textures { if let t = unsafe t { unsafe wlr_texture_destroy(t) } } }
        for unsafe t in unsafe grips.values { unsafe wlr_texture_destroy(t) }
        for p in pointers.values { unsafe wlr_texture_destroy(p.texture) }
    }

    /// A texture of `bitmap`, or of the `w` × `h` pixels at (`x`, `y`) in it.
    package func upload(_ bitmap: ArtBitmap, x: Int = 0, y: Int = 0, width: Int? = nil,
                        height: Int? = nil) -> UnsafeMutablePointer<wlr_texture>? {
        let w = width ?? bitmap.width, h = height ?? bitmap.height
        guard w > 0, h > 0, x >= 0, y >= 0, x + w <= bitmap.width, y + h <= bitmap.height else { return nil }
        uploads += 1
        if x == 0 && y == 0 && w == bitmap.width && h == bitmap.height {
            return unsafe bitmap.bytes.withUnsafeBytes { raw in
                unsafe wlr_texture_from_pixels(renderer, ArtBitmap.drmFormat, UInt32(bitmap.stride), UInt32(w), UInt32(h),
                                        raw.baseAddress!)
            }
        }
        // A piece of it, copied out tight: wlroots' pixman renderer copies
        // `stride × height` bytes from the pointer it is given, which for a
        // piece to the right runs past the end of the bitmap.
        var piece = [UInt8](repeating: 0, count: w * h * 4)
        for row in 0..<h {
            let src = (y + row) * bitmap.stride + x * 4
            piece.replaceSubrange(row * w * 4..<(row + 1) * w * 4, with: bitmap.bytes[src..<src + w * 4])
        }
        return unsafe piece.withUnsafeBytes { raw in
            unsafe wlr_texture_from_pixels(renderer, ArtBitmap.drmFormat, UInt32(w * 4), UInt32(w), UInt32(h), raw.baseAddress!)
        }
    }

    // MARK: - Shadows

    package func shadow(_ kind: ShadowArt.Kind, scale: CGFloat) -> ShadowPieces {
        let key = ShadowKey(kind: kind, scale: scale)
        if let p = shadows[key] { return p }
        let sl = ShadowArt.slices(kind, scale: scale)
        let b = sl.bitmap
        let xs = [0, sl.left, b.width - sl.right], ws = [sl.left, b.width - sl.left - sl.right, sl.right]
        let ys = [0, sl.top, b.height - sl.bottom], hs = [sl.top, b.height - sl.top - sl.bottom, sl.bottom]
        var textures: [UnsafeMutablePointer<wlr_texture>?] = unsafe []
        for r in 0..<3 {
            for c in 0..<3 { unsafe textures.append(upload(b, x: xs[c], y: ys[r], width: ws[c], height: hs[r])) }
        }
        let p = unsafe ShadowPieces(slices: sl, textures: textures)
        shadows[key] = p
        return p
    }

    /// Where the nine pieces of `kind`'s shadow go around `window` (layout
    /// points). Nil for a window smaller than the nine-slice can stretch to.
    package static func shadowLayout(_ kind: ShadowArt.Kind, window w: Rect) -> ShadowLayout? {
        let min = Int32(ShadowArt.minimumSize(kind))
        guard w.width >= min, w.height >= min else { return nil }
        let o = kind.outsets, k = Int32(kind.inner)
        let l = Int32(o.left) + k, r = Int32(o.right) + k, t = Int32(o.top) + k, b = Int32(o.bottom) + k
        let sx = w.x - Int32(o.left), sy = w.y - Int32(o.top)
        let sw = w.width + Int32(o.left + o.right), sh = w.height + Int32(o.top + o.bottom)
        let xs: InlineArray<3, Int32> = [sx, sx + l, sx + sw - r], ws: InlineArray<3, Int32> = [l, sw - l - r, r]
        let ys: InlineArray<3, Int32> = [sy, sy + t, sy + sh - b], hs: InlineArray<3, Int32> = [t, sh - t - b, b]
        var pieces = InlineArray<9, Rect>(repeating: Rect(x: 0, y: 0, width: 0, height: 0))
        for row in 0..<3 {
            for col in 0..<3 {
                pieces[row * 3 + col] = Rect(x: xs[col], y: ys[row], width: ws[col], height: hs[row])
            }
        }
        return ShadowLayout(pieces: pieces)
    }

    // MARK: - Grip and pointers

    package func grip(scale: CGFloat) -> UnsafeMutablePointer<wlr_texture>? {
        if let t = unsafe grips[scale] { return unsafe t }
        guard let b = try? FrameArt.grip(scale: scale), let t = unsafe upload(b) else { return nil }
        unsafe grips[scale] = unsafe t
        return unsafe t
    }

    package func pointer(_ shape: PointerArt.Shape, scale: CGFloat) -> Pointer? {
        let key = PointerKey(shape: shape, scale: scale)
        if let p = pointers[key] { return p }
        guard let img = try? PointerArt.image(shape, scale: scale), let t = unsafe upload(img.bitmap) else { return nil }
        let p = unsafe Pointer(texture: t, size: Int32(PointerArt.size),
                        hotX: Int32((CGFloat(img.hotspotX) / scale).rounded(.down)),
                        hotY: Int32((CGFloat(img.hotspotY) / scale).rounded(.down)))
        pointers[key] = p
        return p
    }
}
