// SPDX-License-Identifier: BSD-2-Clause
//
// Owners for the cairo objects the backend makes for one operation: a
// surface or a pattern is destroyed when its owner goes out of scope, on
// every path, so no `defer … destroy` is needed and none can be forgotten.
// An owner only exists for an object whose status is success: cairo's error
// objects never reach drawing code.

internal import CCairo

struct CairoSurface: ~Copyable {
    let raw: OpaquePointer

    /// Take ownership of `s`; nil (and `s` destroyed) unless it is usable.
    init?(_ s: OpaquePointer?) {
        guard let s else { return nil }
        guard cairo_surface_status(s) == CAIRO_STATUS_SUCCESS else { cairo_surface_destroy(s); return nil }
        raw = s
    }

    /// A new image surface, cleared to transparent.
    init?(format: cairo_format_t, width: Int, height: Int) {
        guard width > 0, height > 0, width <= Int(Int32.max), height <= Int(Int32.max) else { return nil }
        self.init(cairo_image_surface_create(format, Int32(width), Int32(height)))
    }

    deinit { cairo_surface_destroy(raw) }

    /// The image surface's pixels (after a flush), and its stride.
    var data: UnsafeMutablePointer<UInt8> { cairo_surface_flush(raw); return cairo_image_surface_get_data(raw)! }
    var stride: Int { Int(cairo_image_surface_get_stride(raw)) }
}

struct CairoPattern: ~Copyable {
    let raw: OpaquePointer

    init?(_ p: OpaquePointer?) {
        guard let p else { return nil }
        guard cairo_pattern_status(p) == CAIRO_STATUS_SUCCESS else { cairo_pattern_destroy(p); return nil }
        raw = p
    }

    deinit { cairo_pattern_destroy(raw) }
}
