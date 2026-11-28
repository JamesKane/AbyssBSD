// SPDX-License-Identifier: BSD-2-Clause
//
// CGContext: Quartz 2D over a private cairo backend (PHASE1 P1.4/P1.5).
//
// Spaces:
//  - user space: what the caller draws in; the CTM maps it to base space;
//  - base space: the bitmap's own coordinates, y up, origin bottom-left (as
//    Quartz bitmap contexts are);
//  - cairo device space: y down. F (a fixed flip) maps base to device. It
//    never escapes this file.
//
// The current path is kept in base space: Quartz transforms points by the
// CTM when they are added, not when the path is painted.
//
// Every painting operation goes through `render`, which draws directly when
// it can, and otherwise into a group, which `composite` then lays down with
// the state's global alpha, shadow, soft mask and blend mode. Transparency
// layers are groups composited the same way.
//
// The cairo matrix is the identity outside a drawing body. Bodies set what
// they need and put the identity back.

import Foundation
internal import CCairo
internal import CGBackend

public final class CGContext {
    public let width: Int
    public let height: Int
    public let bitsPerComponent: Int
    public let bitsPerPixel: Int
    public let bytesPerRow: Int
    public let colorSpace: CGColorSpace?
    public let bitmapInfo: CGBitmapInfo
    public var alphaInfo: CGImageAlphaInfo { bitmapInfo.alphaInfo }

    let surface: OpaquePointer
    let cr: OpaquePointer
    let layout: PixelLayout
    /// Caller-visible memory in `layout` when it is not the native plane.
    private let mirror: UnsafeMutableRawPointer?
    private let ownsMirror: Bool
    private let native: UnsafeMutableRawPointer
    private let ownsNative: Bool
    private let nativeStride: Int
    private let flip: CGAffineTransform

    struct Shadow { var offset: CGSize; var blur: CGFloat; var color: CGColor }

    /// A soft mask in device space (A8, the context's size).
    final class Mask {
        let surface: OpaquePointer
        init(_ s: OpaquePointer) { surface = s }
        deinit { cairo_surface_destroy(surface) }
    }

    struct GState {
        var ctm = CGAffineTransform.identity
        var fill = CGColor.black
        var stroke = CGColor.black
        var alpha: CGFloat = 1
        var lineWidth: CGFloat = 1
        var lineCap = CGLineCap.butt
        var lineJoin = CGLineJoin.miter
        var miterLimit: CGFloat = 10
        var dashPhase: CGFloat = 0
        var dashLengths: [CGFloat] = []
        var blend = CGBlendMode.normal
        var shouldAntialias = true
        var allowsAntialiasing = true
        var interpolation = CGInterpolationQuality.default
        var shadow: Shadow?
        var mask: Mask?
    }

    #if OTO_LAYOUT_PROBE
    // Only for tools/check-library-evolution.sh: changes CGContext's stored
    // layout so the check can show an old client survives it.
    private var _layoutProbe: (Int, Int, Int, Int) = (1, 2, 3, 4)
    #endif
    private var gs = GState()
    private var stack: [GState] = []
    private var layers: [GState] = []
    private var current = CGMutablePath()

    /// Not part of the graphics state, as in Quartz.
    public var textMatrix = CGAffineTransform.identity
    public var textPosition: CGPoint {
        get { CGPoint(x: textMatrix.tx, y: textMatrix.ty) }
        set { textMatrix.tx = newValue.x; textMatrix.ty = newValue.y }
    }

    // MARK: - Creation

    /// A bitmap context. Supported: 8 bits per component; 32-bit RGB with
    /// premultiplied or skipped alpha (first/little-endian is native, the
    /// others are converted), `.last` straight alpha, 8-bit gray, and 8-bit
    /// alpha-only. Anything else returns nil, as Quartz does for layouts it
    /// does not support.
    public init?(data: UnsafeMutableRawPointer?, width: Int, height: Int, bitsPerComponent: Int,
                 bytesPerRow: Int, space: CGColorSpace, bitmapInfo: UInt32) {
        let info = CGBitmapInfo(rawValue: bitmapInfo)
        guard width > 0, height > 0, bitsPerComponent == 8 else { return nil }
        let alphaOnly = info.alphaInfo == .alphaOnly
        let bpp = (space.model == .monochrome || alphaOnly) && (alphaOnly || info.alphaInfo == .none) ? 8 : 32
        guard let layout = PixelLayout(bitsPerPixel: bpp, space: space, info: info) else {
            Unsupported.note("CGContext with bitmapInfo \(bitmapInfo) in a \(space.model) space", instead: "no context")
            return nil
        }
        let rowBytes = bytesPerRow == 0 ? width * layout.bytesPerPixel : bytesPerRow
        guard rowBytes >= width * layout.bytesPerPixel else { return nil }

        self.width = width; self.height = height
        self.bitsPerComponent = 8; self.bitsPerPixel = bpp; self.bytesPerRow = rowBytes
        self.colorSpace = space; self.bitmapInfo = info; self.layout = layout
        flip = CGAffineTransform(a: 1, b: 0, c: 0, d: -1, tx: 0, ty: CGFloat(height))

        let fmt: cairo_format_t
        switch layout {
        case .alphaOnly: fmt = CAIRO_FORMAT_A8
        case .nativeOpaque, .rgbx, .gray: fmt = CAIRO_FORMAT_RGB24
        default: fmt = CAIRO_FORMAT_ARGB32
        }
        let cairoStride = Int(cairo_format_stride_for_width(fmt, Int32(width)))
        let direct = (layout == .native || layout == .nativeOpaque || layout == .alphaOnly) && rowBytes % 4 == 0
            && rowBytes >= cairoStride

        if direct {
            let mem = data ?? UnsafeMutableRawPointer.allocate(byteCount: rowBytes * height, alignment: 16)
            if data == nil { memset(mem, 0, rowBytes * height) }
            native = mem; ownsNative = data == nil; nativeStride = rowBytes
            mirror = nil; ownsMirror = false
        } else {
            nativeStride = cairoStride
            let nat = UnsafeMutableRawPointer.allocate(byteCount: cairoStride * height, alignment: 16)
            native = nat
            ownsNative = true
            let m = data ?? UnsafeMutableRawPointer.allocate(byteCount: rowBytes * height, alignment: 16)
            if data == nil { memset(m, 0, rowBytes * height) }
            mirror = m; ownsMirror = data == nil
            // Start from what the caller's memory holds.
            let src = [UInt8](UnsafeRawBufferPointer(start: m, count: rowBytes * height))
            let conv = layout.toNative(src, width: width, height: height, stride: rowBytes, nativeStride: cairoStride)
            conv.withUnsafeBytes { _ = memcpy(nat, $0.baseAddress!, min(conv.count, cairoStride * height)) }
        }
        guard let s = cairo_image_surface_create_for_data(native.assumingMemoryBound(to: UInt8.self), fmt,
                                                          Int32(width), Int32(height), Int32(nativeStride)),
              cairo_surface_status(s) == CAIRO_STATUS_SUCCESS, let c = cairo_create(s) else {
            if ownsNative { native.deallocate() }
            if ownsMirror { mirror?.deallocate() }
            return nil
        }
        surface = s; cr = c
        applyStroke()
    }

    deinit {
        cairo_destroy(cr)
        cairo_surface_destroy(surface)
        if ownsNative { native.deallocate() }
        if ownsMirror { mirror?.deallocate() }
    }

    /// The caller-visible pixels, in the layout the context was created with.
    public var data: UnsafeMutableRawPointer? { mirror ?? native }

    public func flush() { cairo_surface_flush(surface); syncMirror() }

    public func makeImage() -> CGImage? {
        cairo_surface_flush(surface)
        return CGImage(surface: surface)
    }

    // MARK: - Graphics state

    public func saveGState() { stack.append(gs); cairo_save(cr) }

    public func restoreGState() {
        guard let g = stack.popLast() else { return }
        gs = g
        cairo_restore(cr)
        applyStroke()
    }

    public var ctm: CGAffineTransform { gs.ctm }
    public var userSpaceToDeviceSpaceTransform: CGAffineTransform { gs.ctm }

    public func translateBy(x: CGFloat, y: CGFloat) { gs.ctm = gs.ctm.translatedBy(x: x, y: y) }
    public func scaleBy(x: CGFloat, y: CGFloat) { gs.ctm = gs.ctm.scaledBy(x: x, y: y) }
    public func rotate(by angle: CGFloat) { gs.ctm = gs.ctm.rotated(by: angle) }
    public func concatenate(_ t: CGAffineTransform) { gs.ctm = t.concatenating(gs.ctm) }

    public func convertToDeviceSpace(_ p: CGPoint) -> CGPoint { p.applying(gs.ctm) }
    public func convertToUserSpace(_ p: CGPoint) -> CGPoint { p.applying(gs.ctm.inverted()) }
    public func convertToDeviceSpace(_ r: CGRect) -> CGRect { r.applying(gs.ctm) }
    public func convertToUserSpace(_ r: CGRect) -> CGRect { r.applying(gs.ctm.inverted()) }

    public func setFillColor(_ c: CGColor) { gs.fill = c }
    public func setStrokeColor(_ c: CGColor) { gs.stroke = c }
    public func setFillColor(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) {
        gs.fill = CGColor(red: red, green: green, blue: blue, alpha: alpha)
    }
    public func setStrokeColor(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) {
        gs.stroke = CGColor(red: red, green: green, blue: blue, alpha: alpha)
    }
    public func setFillColor(gray: CGFloat, alpha: CGFloat) { gs.fill = CGColor(gray: gray, alpha: alpha) }
    public func setStrokeColor(gray: CGFloat, alpha: CGFloat) { gs.stroke = CGColor(gray: gray, alpha: alpha) }

    public func setAlpha(_ a: CGFloat) { gs.alpha = min(max(a, 0), 1) }
    public func setLineWidth(_ w: CGFloat) { gs.lineWidth = max(w, 0); applyStroke() }
    public func setLineCap(_ c: CGLineCap) { gs.lineCap = c; applyStroke() }
    public func setLineJoin(_ j: CGLineJoin) { gs.lineJoin = j; applyStroke() }
    public func setMiterLimit(_ m: CGFloat) { gs.miterLimit = m; applyStroke() }
    public func setLineDash(phase: CGFloat, lengths: [CGFloat]) {
        gs.dashPhase = phase; gs.dashLengths = lengths; applyStroke()
    }
    public func setBlendMode(_ m: CGBlendMode) { gs.blend = m }
    public func setShouldAntialias(_ b: Bool) { gs.shouldAntialias = b }
    public func setAllowsAntialiasing(_ b: Bool) { gs.allowsAntialiasing = b }
    public var interpolationQuality: CGInterpolationQuality {
        get { gs.interpolation }
        set { gs.interpolation = newValue }
    }

    public func setShadow(offset: CGSize, blur: CGFloat) {
        setShadow(offset: offset, blur: blur, color: CGColor(gray: 0, alpha: 1.0 / 3.0))
    }
    public func setShadow(offset: CGSize, blur: CGFloat, color: CGColor?) {
        if let color, color.alpha > 0 { gs.shadow = Shadow(offset: offset, blur: max(blur, 0), color: color) }
        else { gs.shadow = nil }
    }

    // MARK: - Path

    public func beginPath() { current = CGMutablePath() }
    public func move(to p: CGPoint) { current.move(to: p, transform: gs.ctm) }
    public func addLine(to p: CGPoint) { current.addLine(to: p, transform: gs.ctm) }
    public func addLines(between points: [CGPoint]) { current.addLines(between: points, transform: gs.ctm) }
    public func addCurve(to end: CGPoint, control1: CGPoint, control2: CGPoint) {
        current.addCurve(to: end, control1: control1, control2: control2, transform: gs.ctm)
    }
    public func addQuadCurve(to end: CGPoint, control: CGPoint) {
        current.addQuadCurve(to: end, control: control, transform: gs.ctm)
    }
    public func addRect(_ r: CGRect) { current.addRect(r, transform: gs.ctm) }
    public func addRects(_ rs: [CGRect]) { current.addRects(rs, transform: gs.ctm) }
    public func addEllipse(in r: CGRect) { current.addEllipse(in: r, transform: gs.ctm) }
    public func addArc(center: CGPoint, radius: CGFloat, startAngle: CGFloat, endAngle: CGFloat, clockwise: Bool) {
        current.addArc(center: center, radius: radius, startAngle: startAngle, endAngle: endAngle,
                    clockwise: clockwise, transform: gs.ctm)
    }
    public func addArc(tangent1End: CGPoint, tangent2End: CGPoint, radius: CGFloat) {
        current.addArc(tangent1End: tangent1End, tangent2End: tangent2End, radius: radius, transform: gs.ctm)
    }
    public func addPath(_ p: CGPath) { current.addPath(p, transform: gs.ctm) }
    public func closePath() { current.closeSubpath() }

    public var isPathEmpty: Bool { current.isEmpty }
    public var currentPointOfPath: CGPoint { current.currentPoint.applying(gs.ctm.inverted()) }
    public var boundingBoxOfPath: CGRect { current.boundingBox.applying(gs.ctm.inverted()) }
    /// The current path, in user space.
    public var path: CGPath? {
        current.isEmpty ? nil : CGPath(elements: CGPath.transform(current.elements, gs.ctm.inverted()))
    }

    // MARK: - Painting

    public func fillPath(using rule: CGPathFillRule = .winding) { drawPath(using: rule == .winding ? .fill : .eoFill) }
    public func eoFillPath() { drawPath(using: .eoFill) }
    public func strokePath() { drawPath(using: .stroke) }

    public func drawPath(using mode: CGPathDrawingMode) {
        let els = current.elements
        current = CGMutablePath()
        guard !els.isEmpty else { return }
        let fill: CGPathFillRule? = switch mode {
        case .fill, .fillStroke: .winding
        case .eoFill, .eoFillStroke: .evenOdd
        case .stroke: nil
        }
        let stroke = mode == .stroke || mode == .fillStroke || mode == .eoFillStroke
        render {
            if let rule = fill {
                replay(els)
                cairo_set_fill_rule(cr, rule == .winding ? CAIRO_FILL_RULE_WINDING : CAIRO_FILL_RULE_EVEN_ODD)
                setSource(gs.fill)
                cairo_fill(cr)
            }
            if stroke {
                replay(els)
                setSource(gs.stroke)
                setMatrix(gs.ctm.concatenating(flip))
                cairo_stroke(cr)
                cairo_identity_matrix(cr)
            }
        }
    }

    public func fill(_ rect: CGRect) { beginPath(); addRect(rect); fillPath() }
    public func fill(_ rects: [CGRect]) { beginPath(); addRects(rects); fillPath() }
    public func fillEllipse(in r: CGRect) { beginPath(); addEllipse(in: r); fillPath() }
    public func stroke(_ rect: CGRect) { beginPath(); addRect(rect); strokePath() }
    public func stroke(_ rect: CGRect, width: CGFloat) {
        saveGState(); setLineWidth(width); stroke(rect); restoreGState()
    }
    public func strokeEllipse(in r: CGRect) { beginPath(); addEllipse(in: r); strokePath() }
    public func strokeLineSegments(between points: [CGPoint]) {
        beginPath()
        var i = 0
        while i + 1 < points.count { move(to: points[i]); addLine(to: points[i + 1]); i += 2 }
        strokePath()
    }

    /// Paint `rect` transparent, ignoring alpha, shadow, mask and blend mode.
    public func clear(_ rect: CGRect) {
        let els = CGMutablePath(); els.addRect(rect, transform: gs.ctm)
        cairo_save(cr)
        cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR)
        replay(els.elements)
        cairo_fill(cr)
        cairo_restore(cr)
        syncMirror()
    }

    // MARK: - Clipping

    public func clip(using rule: CGPathFillRule = .winding) {
        let els = current.elements
        current = CGMutablePath()
        replay(els)
        cairo_set_fill_rule(cr, rule == .winding ? CAIRO_FILL_RULE_WINDING : CAIRO_FILL_RULE_EVEN_ODD)
        cairo_clip(cr)
    }
    public func clip() { clip(using: .winding) }
    public func eoClip() { clip(using: .evenOdd) }
    public func clip(to rect: CGRect) {
        let p = CGMutablePath(); p.addRect(rect, transform: gs.ctm)
        replay(p.elements); cairo_clip(cr)
    }
    public func clip(to rects: [CGRect]) {
        let p = CGMutablePath(); p.addRects(rects, transform: gs.ctm)
        replay(p.elements); cairo_clip(cr)
    }

    /// Soft mask: `mask`'s samples (an image mask's inverse, a gray image's
    /// luminance, or an alpha-only image's alpha) mapped onto `rect`;
    /// outside `rect` nothing paints.
    public func clip(to rect: CGRect, mask image: CGImage) {
        guard let a8 = cairo_image_surface_create(CAIRO_FORMAT_A8, Int32(width), Int32(height)),
              let m = cairo_create(a8) else { return }
        defer { cairo_destroy(m) }
        if let old = gs.mask {
            cairo_set_source_surface(m, old.surface, 0, 0)
            cairo_set_operator(m, CAIRO_OPERATOR_SOURCE)
        } else {
            cairo_set_source_rgba(m, 0, 0, 0, 1)
        }
        cairo_paint(m)
        guard let src = maskSurface(for: image) else { return }
        defer { cairo_surface_destroy(src) }
        cairo_set_operator(m, CAIRO_OPERATOR_IN)
        setMatrix(m, gs.ctm.concatenating(flip))
        cairo_translate(m, Double(rect.minX), Double(rect.maxY))
        cairo_scale(m, Double(rect.width) / Double(image.width), -Double(rect.height) / Double(image.height))
        cairo_set_source_surface(m, src, 0, 0)
        cairo_pattern_set_filter(cairo_get_source(m), filter)
        cairo_paint(m)
        gs.mask = Mask(a8)
    }

    public var boundingBoxOfClipPath: CGRect {
        var x1 = 0.0, y1 = 0.0, x2 = 0.0, y2 = 0.0
        cairo_clip_extents(cr, &x1, &y1, &x2, &y2)
        let device = CGRect(x: x1, y: y1, width: x2 - x1, height: y2 - y1)
        return device.applying(flip).applying(gs.ctm.inverted())
    }

    // MARK: - Images and gradients

    /// Draw `image` upright, scaled into `rect`. An image mask paints the
    /// fill colour where the mask allows.
    public func draw(_ image: CGImage, in rect: CGRect) {
        guard let s = image.makeSurface() else { return }
        defer { cairo_surface_destroy(s) }
        render {
            setMatrix(gs.ctm.concatenating(flip))
            cairo_translate(cr, Double(rect.minX), Double(rect.maxY))
            cairo_scale(cr, Double(rect.width) / Double(image.width), -Double(rect.height) / Double(image.height))
            if image.isMask || image.planeIsA8 {
                setSource(gs.fill)
                cairo_mask_surface(cr, s, 0, 0)
            } else {
                cairo_set_source_surface(cr, s, 0, 0)
                let pat = cairo_get_source(cr)
                cairo_pattern_set_filter(pat, image.shouldInterpolate ? filter : CAIRO_FILTER_NEAREST)
                cairo_pattern_set_extend(pat, CAIRO_EXTEND_PAD)
                cairo_rectangle(cr, 0, 0, Double(image.width), Double(image.height))
                cairo_fill(cr)
            }
            cairo_identity_matrix(cr)
        }
    }

    public func drawLinearGradient(_ g: CGGradient, start: CGPoint, end: CGPoint, options: CGGradientDrawingOptions) {
        guard let pat = cairo_pattern_create_linear(Double(start.x), Double(start.y), Double(end.x), Double(end.y)) else { return }
        defer { cairo_pattern_destroy(pat) }
        addStops(g, pat)
        let before = options.contains(.drawsBeforeStartLocation), after = options.contains(.drawsAfterEndLocation)
        cairo_pattern_set_extend(pat, before || after ? CAIRO_EXTEND_PAD : CAIRO_EXTEND_NONE)
        render {
            setMatrix(gs.ctm.concatenating(flip))
            if before != after { clipHalfPlane(start: start, end: end, keepBeforeStart: before) }
            cairo_set_source(cr, pat)
            cairo_paint(cr)
            cairo_identity_matrix(cr)
        }
    }

    public func drawRadialGradient(_ g: CGGradient, startCenter: CGPoint, startRadius: CGFloat,
                                   endCenter: CGPoint, endRadius: CGFloat, options: CGGradientDrawingOptions) {
        guard let pat = cairo_pattern_create_radial(Double(startCenter.x), Double(startCenter.y), Double(startRadius),
                                                    Double(endCenter.x), Double(endCenter.y), Double(endRadius)) else { return }
        defer { cairo_pattern_destroy(pat) }
        addStops(g, pat)
        let before = options.contains(.drawsBeforeStartLocation), after = options.contains(.drawsAfterEndLocation)
        if before != after {
            Unsupported.note("radial gradient extended on one side only", instead: "extended on both")
        }
        cairo_pattern_set_extend(pat, before || after ? CAIRO_EXTEND_PAD : CAIRO_EXTEND_NONE)
        render {
            setMatrix(gs.ctm.concatenating(flip))
            cairo_set_source(cr, pat)
            cairo_paint(cr)
            cairo_identity_matrix(cr)
        }
    }

    // MARK: - Transparency layers

    public func beginTransparencyLayer(auxiliaryInfo: [String: Any]? = nil) {
        layers.append(gs)
        saveGState()
        cairo_push_group(cr)
        gs.alpha = 1; gs.shadow = nil; gs.mask = nil; gs.blend = .normal
    }

    public func beginTransparencyLayer(in rect: CGRect, auxiliaryInfo: [String: Any]? = nil) {
        beginTransparencyLayer(auxiliaryInfo: auxiliaryInfo)
    }

    public func endTransparencyLayer() {
        guard let outer = layers.popLast(), let pat = cairo_pop_group(cr) else { return }
        defer { cairo_pattern_destroy(pat) }
        restoreGState()
        composite(pat, with: outer)
        syncMirror()
    }

    // MARK: - Backend access for sibling packages

    /// Run `body` with the cairo context set up to paint in user space with
    /// the fill colour as source, through the full pipeline (alpha, shadow,
    /// mask, blend). For Otorongo's text engine. The second argument is the
    /// user-to-device matrix in cairo's sense, already applied.
    @_spi(Otorongo)
    public func _withBackend(_ body: (OpaquePointer, CGAffineTransform) -> Void) {
        render {
            let m = gs.ctm.concatenating(flip)
            setMatrix(m)
            setSource(gs.fill)
            body(cr, m)
            cairo_identity_matrix(cr)
        }
    }

    /// Draw `body` into an offscreen group, then paint the group's alpha,
    /// blurred (Gaussian, standard deviation `blur / 2` device pixels), in
    /// `color` and moved by `offset` (user space): a glow, a cast shadow, a
    /// halo under text. The group itself is not painted. Honours the current
    /// alpha, clip, mask and blend mode for the result. For Otorongo's
    /// Appearance (draw lists' `glow`, `shadow` and text `halo`).
    @_spi(Otorongo)
    public func _drawBlurred(blur: CGFloat, color: CGColor, offset: CGSize = .zero, _ body: () -> Void) {
        cairo_push_group(cr)
        let saved = gs
        gs.alpha = 1; gs.shadow = nil; gs.mask = nil; gs.blend = .normal
        body()
        gs = saved
        guard let pat = cairo_pop_group(cr), let flat = flatten(pat) else { return }
        defer { cairo_pattern_destroy(pat); cairo_surface_destroy(flat) }
        guard let a8 = cairo_image_surface_create(CAIRO_FORMAT_A8, Int32(width), Int32(height)) else { return }
        defer { cairo_surface_destroy(a8) }
        cairo_surface_flush(a8)
        cgb_extract_alpha(cairo_image_surface_get_data(flat), cairo_image_surface_get_stride(flat),
                          cairo_image_surface_get_data(a8), cairo_image_surface_get_stride(a8),
                          Int32(width), Int32(height))
        _ = cgb_blur_a8(cairo_image_surface_get_data(a8), Int32(width), Int32(height),
                        cairo_image_surface_get_stride(a8), Double(blur) / 2)
        cairo_surface_mark_dirty(a8)
        // The offset, user space → device (y down).
        let d = offset.applying(gs.ctm.concatenating(flip))
        render {
            let c = color.srgba
            cairo_set_source_rgba(cr, c.r, c.g, c.b, c.a)
            cairo_mask_surface(cr, a8, Double(d.width), Double(d.height))
        }
    }

    // MARK: - Internals

    private var filter: cairo_filter_t {
        switch gs.interpolation {
        case .none: CAIRO_FILTER_NEAREST
        case .low: CAIRO_FILTER_FAST
        case .high: CAIRO_FILTER_BEST
        case .default, .medium: CAIRO_FILTER_GOOD
        }
    }

    private func setMatrix(_ t: CGAffineTransform) { setMatrix(cr, t) }
    private func setMatrix(_ c: OpaquePointer, _ t: CGAffineTransform) {
        var m = cairo_matrix_t(xx: Double(t.a), yx: Double(t.b), xy: Double(t.c), yy: Double(t.d),
                               x0: Double(t.tx), y0: Double(t.ty))
        cairo_set_matrix(c, &m)
    }

    private func setSource(_ c: CGColor) {
        let v = c.srgba
        cairo_set_source_rgba(cr, v.r, v.g, v.b, v.a)
    }

    private func applyStroke() {
        cairo_set_line_width(cr, Double(gs.lineWidth))
        cairo_set_line_cap(cr, [CAIRO_LINE_CAP_BUTT, CAIRO_LINE_CAP_ROUND, CAIRO_LINE_CAP_SQUARE][Int(gs.lineCap.rawValue)])
        cairo_set_line_join(cr, [CAIRO_LINE_JOIN_MITER, CAIRO_LINE_JOIN_ROUND, CAIRO_LINE_JOIN_BEVEL][Int(gs.lineJoin.rawValue)])
        cairo_set_miter_limit(cr, Double(gs.miterLimit))
        let d = gs.dashLengths.map(Double.init)
        d.withUnsafeBufferPointer { cairo_set_dash(cr, $0.baseAddress, Int32($0.count), Double(gs.dashPhase)) }
    }

    /// Add base-space elements to cairo's path (in device space).
    private func replay(_ els: [CGPath.Element]) {
        cairo_new_path(cr)
        setMatrix(flip)
        for e in els {
            switch e {
            case .move(let p): cairo_move_to(cr, Double(p.x), Double(p.y))
            case .line(let p): cairo_line_to(cr, Double(p.x), Double(p.y))
            case .quad(let c, let p):
                var x0 = 0.0, y0 = 0.0
                cairo_get_current_point(cr, &x0, &y0)
                let cur = CGPoint(x: x0, y: y0)      // in base space: the matrix is `flip` here
                let c1 = CGPoint(x: cur.x + 2 / 3 * (c.x - cur.x), y: cur.y + 2 / 3 * (c.y - cur.y))
                let c2 = CGPoint(x: p.x + 2 / 3 * (c.x - p.x), y: p.y + 2 / 3 * (c.y - p.y))
                cairo_curve_to(cr, Double(c1.x), Double(c1.y), Double(c2.x), Double(c2.y), Double(p.x), Double(p.y))
            case .curve(let a, let b, let p):
                cairo_curve_to(cr, Double(a.x), Double(a.y), Double(b.x), Double(b.y), Double(p.x), Double(p.y))
            case .close: cairo_close_path(cr)
            }
        }
        cairo_identity_matrix(cr)
    }

    private func clipHalfPlane(start: CGPoint, end: CGPoint, keepBeforeStart: Bool) {
        // In user space (the matrix is already user → device).
        let d = CGVector(dx: end.x - start.x, dy: end.y - start.y)
        let len = max(hypot(d.dx, d.dy), 1e-9)
        let u = CGVector(dx: d.dx / len, dy: d.dy / len), n = CGVector(dx: -u.dy, dy: u.dx)
        let big: CGFloat = 1e6
        // Keep everything at or past `start` (after only), or at or before `end` (before only).
        let o = keepBeforeStart ? end : start
        let dir: CGFloat = keepBeforeStart ? -1 : 1
        let pts = [CGPoint(x: o.x + n.dx * big, y: o.y + n.dy * big),
                   CGPoint(x: o.x - n.dx * big, y: o.y - n.dy * big),
                   CGPoint(x: o.x - n.dx * big + dir * u.dx * big, y: o.y - n.dy * big + dir * u.dy * big),
                   CGPoint(x: o.x + n.dx * big + dir * u.dx * big, y: o.y + n.dy * big + dir * u.dy * big)]
        cairo_new_path(cr)
        cairo_move_to(cr, Double(pts[0].x), Double(pts[0].y))
        for p in pts.dropFirst() { cairo_line_to(cr, Double(p.x), Double(p.y)) }
        cairo_close_path(cr)
        cairo_clip(cr)
    }

    private func addStops(_ g: CGGradient, _ pat: OpaquePointer) {
        for s in g.stops { cairo_pattern_add_color_stop_rgba(pat, s.0, s.1, s.2, s.3, s.4) }
    }

    private func antialias() -> cairo_antialias_t {
        gs.shouldAntialias && gs.allowsAntialiasing ? CAIRO_ANTIALIAS_DEFAULT : CAIRO_ANTIALIAS_NONE
    }

    private static func cairoOperator(_ m: CGBlendMode) -> cairo_operator_t {
        if m == .plusDarker {
            Unsupported.note("CGBlendMode.plusDarker", instead: "normal")
            return CAIRO_OPERATOR_OVER
        }
        return switch m {
        case .normal: CAIRO_OPERATOR_OVER
        case .multiply: CAIRO_OPERATOR_MULTIPLY
        case .screen: CAIRO_OPERATOR_SCREEN
        case .overlay: CAIRO_OPERATOR_OVERLAY
        case .darken: CAIRO_OPERATOR_DARKEN
        case .lighten: CAIRO_OPERATOR_LIGHTEN
        case .colorDodge: CAIRO_OPERATOR_COLOR_DODGE
        case .colorBurn: CAIRO_OPERATOR_COLOR_BURN
        case .softLight: CAIRO_OPERATOR_SOFT_LIGHT
        case .hardLight: CAIRO_OPERATOR_HARD_LIGHT
        case .difference: CAIRO_OPERATOR_DIFFERENCE
        case .exclusion: CAIRO_OPERATOR_EXCLUSION
        case .hue: CAIRO_OPERATOR_HSL_HUE
        case .saturation: CAIRO_OPERATOR_HSL_SATURATION
        case .color: CAIRO_OPERATOR_HSL_COLOR
        case .luminosity: CAIRO_OPERATOR_HSL_LUMINOSITY
        case .clear: CAIRO_OPERATOR_CLEAR
        case .copy: CAIRO_OPERATOR_SOURCE
        case .sourceIn: CAIRO_OPERATOR_IN
        case .sourceOut: CAIRO_OPERATOR_OUT
        case .sourceAtop: CAIRO_OPERATOR_ATOP
        case .destinationOver: CAIRO_OPERATOR_DEST_OVER
        case .destinationIn: CAIRO_OPERATOR_DEST_IN
        case .destinationOut: CAIRO_OPERATOR_DEST_OUT
        case .destinationAtop: CAIRO_OPERATOR_DEST_ATOP
        case .xor: CAIRO_OPERATOR_XOR
        case .plusLighter: CAIRO_OPERATOR_ADD
        case .plusDarker: CAIRO_OPERATOR_OVER
        }
    }

    /// Draw with `body`, honouring the whole state.
    private func render(_ body: () -> Void) {
        cairo_set_antialias(cr, antialias())
        let simple = gs.shadow == nil && gs.mask == nil && gs.alpha >= 1
        if simple {
            cairo_set_operator(cr, Self.cairoOperator(gs.blend))
            body()
            cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
        } else {
            cairo_push_group(cr)
            cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
            body()
            guard let pat = cairo_pop_group(cr) else { return }
            composite(pat, with: gs)
            cairo_pattern_destroy(pat)
        }
        syncMirror()
    }

    /// Lay a group down with `state`'s alpha, shadow, mask and blend mode.
    private func composite(_ group: OpaquePointer, with state: GState) {
        cairo_identity_matrix(cr)
        let op = Self.cairoOperator(state.blend)
        let needsMaskGroup = state.mask != nil
        if needsMaskGroup { cairo_push_group(cr) }

        if let sh = state.shadow, let flat = flatten(group) {
            defer { cairo_surface_destroy(flat) }
            if let a8 = cairo_image_surface_create(CAIRO_FORMAT_A8, Int32(width), Int32(height)) {
                defer { cairo_surface_destroy(a8) }
                cairo_surface_flush(a8)
                cgb_extract_alpha(cairo_image_surface_get_data(flat), cairo_image_surface_get_stride(flat),
                                  cairo_image_surface_get_data(a8), cairo_image_surface_get_stride(a8),
                                  Int32(width), Int32(height))
                _ = cgb_blur_a8(cairo_image_surface_get_data(a8), Int32(width), Int32(height),
                                cairo_image_surface_get_stride(a8), Double(sh.blur) / 2)
                cairo_surface_mark_dirty(a8)
                let c = sh.color.srgba
                cairo_set_source_rgba(cr, c.r, c.g, c.b, c.a * Double(state.alpha))
                cairo_set_operator(cr, needsMaskGroup ? CAIRO_OPERATOR_OVER : op)
                // Shadow offsets are in base space, y up; the device is y down.
                cairo_mask_surface(cr, a8, Double(sh.offset.width), -Double(sh.offset.height))
            }
        }

        cairo_set_source(cr, group)
        cairo_set_operator(cr, needsMaskGroup ? CAIRO_OPERATOR_OVER : op)
        cairo_paint_with_alpha(cr, Double(state.alpha))

        if needsMaskGroup, let masked = cairo_pop_group(cr), let mask = state.mask {
            cairo_set_source(cr, masked)
            cairo_set_operator(cr, op)
            cairo_mask_surface(cr, mask.surface, 0, 0)
            cairo_pattern_destroy(masked)
        }
        cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
    }

    /// A group pattern painted into a full-size ARGB surface.
    private func flatten(_ group: OpaquePointer) -> OpaquePointer? {
        guard let s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, Int32(width), Int32(height)),
              let c = cairo_create(s) else { return nil }
        cairo_set_source(c, group)
        cairo_paint(c)
        cairo_destroy(c)
        cairo_surface_flush(s)
        return s
    }

    /// The alpha a mask image contributes.
    private func maskSurface(for image: CGImage) -> OpaquePointer? {
        if image.planeIsA8 { return image.makeSurface() }
        guard let s = cairo_image_surface_create(CAIRO_FORMAT_A8, Int32(image.width), Int32(image.height)) else { return nil }
        cairo_surface_flush(s)
        let d = cairo_image_surface_get_data(s)!, ds = Int(cairo_image_surface_get_stride(s))
        for y in 0..<image.height {
            for x in 0..<image.width {
                let p = image.pixel(x: x, y: y)
                // Luminance of the (premultiplied, over black) sample.
                d[y * ds + x] = luma(p.r, p.g, p.b)
            }
        }
        cairo_surface_mark_dirty(s)
        return s
    }

    private func syncMirror() {
        guard let m = mirror else { return }
        cairo_surface_flush(surface)
        layout.fromNative(native.assumingMemoryBound(to: UInt8.self), nativeStride: nativeStride,
                          into: m.assumingMemoryBound(to: UInt8.self), stride: bytesPerRow,
                          width: width, height: height)
    }
}
