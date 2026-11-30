// SPDX-License-Identifier: BSD-2-Clause
//
// AppKit's drawing additions to Foundation's NSAffineTransform (PHASE4
// S1.3). Apple's documentation dates set(), concat() and transform(_:)
// of a path to Mac OS X 10.0. NSAffineTransform itself is Foundation's.

extension NSAffineTransform {
    private var cgAffineTransform: CGAffineTransform {
        let s = transformStruct
        return CGAffineTransform(a: s.m11, b: s.m12, c: s.m21, d: s.m22, tx: s.tX, ty: s.tY)
    }

    /// Apply this transform to what is drawn next, within the current one.
    @MainActor public func concat() {
        NSGraphicsContext.current?.cgContext.concatenate(cgAffineTransform)
    }

    /// Replace the current context's matrix, dropping whatever the window
    /// and views had put in it. That includes the backing scale, which the
    /// window backends put in the same matrix: on a 2× display, drawing
    /// after this is in pixels. (Whether a Mac drops its scale too is
    /// unverified.) A matrix that cannot be inverted (after a
    /// scale of zero) cannot be replaced here, and is left as it is.
    @MainActor public func set() {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let old = c.ctm
        guard old.a * old.d - old.b * old.c != 0 else { return }
        c.concatenate(old.inverted())
        c.concatenate(cgAffineTransform)
    }

    /// A copy of `path` with every point transformed.
    public func transform(_ path: NSBezierPath) -> NSBezierPath {
        let result = path.copy() as! NSBezierPath    // NSBezierPath.copy(with:) makes one
        let s = transformStruct
        result.transform(using: AffineTransform(m11: s.m11, m12: s.m12, m21: s.m21, m22: s.m22,
                                                tX: s.tX, tY: s.tY))
        return result
    }
}
