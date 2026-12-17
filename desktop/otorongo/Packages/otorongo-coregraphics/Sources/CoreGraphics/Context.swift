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
//
// cairo errors are sticky: one failed call disables the cairo context for
// good. Quartz treats the same inputs (a CTM that cannot be inverted, an
// empty image rectangle, a dash pattern with nothing in it, a restore with
// no save) as "draw nothing", so this file checks them before cairo sees
// them.

import Foundation
internal import CCairo
internal import CGBackend

@safe // owns its cairo context and any pixel storage it allocated; the caller's memory is covered by the caller's `unsafe` at the initialiser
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

    /// A soft mask in device space (A8, the context's size). A class: copies
    /// of the graphics state share it.
    final class Mask {
        let surface: CairoSurface
        init(_ s: consuming CairoSurface) { surface = s }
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
    /// Groups being drawn into: open transparency layers and `_drawBlurred`
    /// bodies, each with the depth of `stack` when it began. A restore inside
    /// one never pops below that depth, or cairo's group would come apart.
    private enum Frame { case layer, blur }
    private var frames: [(kind: Frame, floor: Int)] = []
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
        guard width > 0, height > 0, width <= Int(Int16.max), height <= Int(Int16.max),
              bitsPerComponent == 8 else { return nil }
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
            let mem = unsafe data ?? UnsafeMutableRawPointer.allocate(byteCount: rowBytes * height, alignment: 16)
            if unsafe data == nil { unsafe memset(mem, 0, rowBytes * height) }
            unsafe native = unsafe mem; ownsNative = unsafe data == nil; nativeStride = rowBytes
            unsafe mirror = nil; ownsMirror = false
        } else {
            nativeStride = cairoStride
            let nat = UnsafeMutableRawPointer.allocate(byteCount: cairoStride * height, alignment: 16)
            unsafe native = unsafe nat
            ownsNative = true
            let m = unsafe data ?? UnsafeMutableRawPointer.allocate(byteCount: rowBytes * height, alignment: 16)
            if unsafe data == nil { unsafe memset(m, 0, rowBytes * height) }
            unsafe mirror = unsafe m; ownsMirror = unsafe data == nil
            // Start from what the caller's memory holds.
            let src = unsafe UnsafeBufferPointer(start: m.assumingMemoryBound(to: UInt8.self), count: rowBytes * height)
            let conv = unsafe layout.toNative(src.span, width: width, height: height, stride: rowBytes, nativeStride: cairoStride)
            unsafe conv.withUnsafeBytes { _ = unsafe memcpy(nat, $0.baseAddress!, min(conv.count, cairoStride * height)) }
        }
        guard let s = unsafe cairo_image_surface_create_for_data(native.assumingMemoryBound(to: UInt8.self), fmt,
                                                          Int32(width), Int32(height), Int32(nativeStride)),
              unsafe cairo_surface_status(s) == CAIRO_STATUS_SUCCESS, let c = unsafe cairo_create(s),
              unsafe cairo_status(c) == CAIRO_STATUS_SUCCESS else {
            if ownsNative { unsafe native.deallocate() }
            if ownsMirror { unsafe mirror?.deallocate() }
            return nil
        }
        unsafe surface = unsafe s; unsafe cr = unsafe c
        applyStroke()
    }

    deinit {
        unsafe cairo_destroy(cr)
        unsafe cairo_surface_destroy(surface)
        if ownsNative { unsafe native.deallocate() }
        if ownsMirror { unsafe mirror?.deallocate() }
    }

    /// The caller-visible pixels, in the layout the context was created with.
    public var data: UnsafeMutableRawPointer? { unsafe mirror ?? native }

    public func flush() { unsafe cairo_surface_flush(surface); syncMirror(whole: true) }

    /// A copy of the context's pixels, in its colour space and layout.
    public func makeImage() -> CGImage? {
        unsafe cairo_surface_flush(surface)
        guard let m = unsafe mirror, let space = colorSpace else { return unsafe CGImage(surface: surface, space: colorSpace) }
        syncMirror(whole: true)
        let bytes = unsafe [UInt8](UnsafeRawBufferPointer(start: m, count: bytesPerRow * height))
        return unsafe CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: bitsPerPixel,
                       bytesPerRow: bytesPerRow, space: space, bitmapInfo: bitmapInfo,
                       provider: CGDataProvider(bytes: bytes), decode: nil, shouldInterpolate: true,
                       intent: .defaultIntent)
    }

    // MARK: - Graphics state

    public func saveGState() { stack.append(gs); unsafe cairo_save(cr) }

    /// Pops the last save. A restore with no save to match (or, inside a
    /// transparency layer, none made inside the layer) does nothing.
    public func restoreGState() {
        guard stack.count > (frames.last?.floor ?? 0), let g = stack.popLast() else { return }
        gs = g
        unsafe cairo_restore(cr)       // cairo's state includes the stroke style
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

    public func setAlpha(_ a: CGFloat) { if a.isFinite { gs.alpha = min(max(a, 0), 1) } }
    public func setLineWidth(_ w: CGFloat) { if w.isFinite { gs.lineWidth = max(w, 0); applyStroke() } }
    public func setLineCap(_ c: CGLineCap) { gs.lineCap = c; applyStroke() }
    public func setLineJoin(_ j: CGLineJoin) { gs.lineJoin = j; applyStroke() }
    public func setMiterLimit(_ m: CGFloat) { if m.isFinite { gs.miterLimit = m; applyStroke() } }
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
        if let color, color.alpha > 0, offset.width.isFinite, offset.height.isFinite, blur.isFinite {
            gs.shadow = Shadow(offset: offset, blur: max(blur, 0), color: color)
        } else {
            gs.shadow = nil
        }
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
    /// The box around the current path's points, control points included,
    /// in user space (the points are taken to user space first, so a
    /// rotated CTM does not widen it).
    public var boundingBoxOfPath: CGRect { userPath.boundingBox }
    /// The current path, in user space.
    public var path: CGPath? { current.isEmpty ? nil : userPath }

    private var userPath: CGPath { CGPath(elements: CGPath.transform(current.elements, gs.ctm.inverted())) }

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
                unsafe cairo_set_fill_rule(cr, Self.cairoRule(rule))
                setSource(gs.fill)
                unsafe cairo_fill(cr)
                unsafe cairo_set_fill_rule(cr, CAIRO_FILL_RULE_WINDING)
            }
            if stroke {
                replay(els)
                setSource(gs.stroke)
                // The line width is in user space; a CTM that cannot be inverted strokes nothing.
                if setMatrix(gs.ctm.concatenating(flip)) { unsafe cairo_stroke(cr) } else { unsafe cairo_new_path(cr) }
                unsafe cairo_identity_matrix(cr)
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
        unsafe cairo_save(cr)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR)
        replay(els.elements)
        unsafe cairo_set_fill_rule(cr, CAIRO_FILL_RULE_WINDING)
        unsafe cairo_fill(cr)
        unsafe cairo_restore(cr)
        syncMirror()
    }

    // MARK: - Clipping

    public func clip(using rule: CGPathFillRule = .winding) {
        let els = current.elements
        current = CGMutablePath()
        clip(els, rule)
    }
    public func clip() { clip(using: .winding) }
    public func eoClip() { clip(using: .evenOdd) }
    public func clip(to rect: CGRect) {
        let p = CGMutablePath(); p.addRect(rect, transform: gs.ctm)
        clip(p.elements, .winding)
    }
    /// The union of `rects`, whatever fill rule the last fill used.
    public func clip(to rects: [CGRect]) {
        let p = CGMutablePath(); p.addRects(rects, transform: gs.ctm)
        clip(p.elements, .winding)
    }

    private func clip(_ els: [CGPath.Element], _ rule: CGPathFillRule) {
        replay(els)
        unsafe cairo_set_fill_rule(cr, Self.cairoRule(rule))
        unsafe cairo_clip(cr)
        unsafe cairo_set_fill_rule(cr, CAIRO_FILL_RULE_WINDING)
    }

    /// Soft mask: `mask`'s samples (an image mask's inverse, a gray image's
    /// luminance, or an alpha-only image's alpha) mapped onto `rect`;
    /// outside `rect` nothing paints.
    public func clip(to rect: CGRect, mask image: CGImage) {
        guard let a8 = CairoSurface(format: CAIRO_FORMAT_A8, width: width, height: height),
              let m = unsafe cairo_create(a8.raw) else { return }
        defer { unsafe cairo_destroy(m) }
        if let old = gs.mask {
            unsafe cairo_set_source_surface(m, old.surface.raw, 0, 0)
            unsafe cairo_set_operator(m, CAIRO_OPERATOR_SOURCE)
        } else {
            unsafe cairo_set_source_rgba(m, 0, 0, 0, 1)
        }
        unsafe cairo_paint(m)
        // An empty rectangle (or a CTM that cannot be inverted) leaves nothing to paint through.
        let placed = unsafe withMaskSurface(for: image) { src in
            unsafe cairo_set_operator(m, CAIRO_OPERATOR_IN)
            guard Self.drawable(rect), unsafe placeImage(m, image, in: rect) else { return false }
            unsafe cairo_set_source_surface(m, src, 0, 0)
            unsafe cairo_pattern_set_filter(cairo_get_source(m), filter)
            unsafe cairo_paint(m)
            unsafe cairo_set_source_rgba(m, 0, 0, 0, 0)
            return true
        } ?? false
        if !placed {
            unsafe cairo_identity_matrix(m)
            unsafe cairo_set_operator(m, CAIRO_OPERATOR_CLEAR)
            unsafe cairo_paint(m)
        }
        guard unsafe cairo_status(m) == CAIRO_STATUS_SUCCESS else { return }
        gs.mask = Mask(a8)
    }

    public var boundingBoxOfClipPath: CGRect {
        var x1 = 0.0, y1 = 0.0, x2 = 0.0, y2 = 0.0
        unsafe cairo_clip_extents(cr, &x1, &y1, &x2, &y2)
        let device = CGRect(x: x1, y: y1, width: x2 - x1, height: y2 - y1)
        return device.applying(flip).applying(gs.ctm.inverted())
    }

    // MARK: - Images and gradients

    /// Draw `image` upright, scaled into `rect`. An image mask paints the
    /// fill colour where the mask allows. An empty `rect` draws nothing.
    public func draw(_ image: CGImage, in rect: CGRect) {
        guard Self.drawable(rect) else { return }
        _ = unsafe image.withSurface { s in
            render {
                defer { unsafe cairo_identity_matrix(cr) }
                guard unsafe placeImage(cr, image, in: rect) else { return }
                if image.isMask || image.planeIsA8 {
                    setSource(gs.fill)
                    unsafe cairo_mask_surface(cr, s, 0, 0)
                } else if shapeOnly {
                    unsafe cairo_set_source_rgba(cr, 1, 1, 1, 1)
                    unsafe cairo_rectangle(cr, 0, 0, Double(image.width), Double(image.height))
                    unsafe cairo_fill(cr)
                } else {
                    unsafe cairo_set_source_surface(cr, s, 0, 0)
                    let pat = unsafe cairo_get_source(cr)
                    unsafe cairo_pattern_set_filter(pat, image.shouldInterpolate ? filter : CAIRO_FILTER_NEAREST)
                    unsafe cairo_pattern_set_extend(pat, CAIRO_EXTEND_PAD)
                    unsafe cairo_rectangle(cr, 0, 0, Double(image.width), Double(image.height))
                    unsafe cairo_fill(cr)
                    // The image's pixels live only for this call.
                    unsafe cairo_set_source_rgba(cr, 0, 0, 0, 0)
                }
            }
        }
    }

    public func drawLinearGradient(_ g: CGGradient, start: CGPoint, end: CGPoint, options: CGGradientDrawingOptions) {
        guard let pat = unsafe CairoPattern(cairo_pattern_create_linear(Double(start.x), Double(start.y),
                                                                 Double(end.x), Double(end.y))) else { return }
        unsafe addStops(g, pat.raw)
        let before = options.contains(.drawsBeforeStartLocation), after = options.contains(.drawsAfterEndLocation)
        unsafe cairo_pattern_set_extend(pat.raw, before || after ? CAIRO_EXTEND_PAD : CAIRO_EXTEND_NONE)
        let p = unsafe pat.raw
        render {
            // The half-plane clip is for this gradient only.
            unsafe cairo_save(cr)
            defer { unsafe cairo_restore(cr); unsafe cairo_identity_matrix(cr) }
            guard setMatrix(gs.ctm.concatenating(flip)) else { return }
            if before != after { clipHalfPlane(start: start, end: end, keepBeforeStart: before) }
            unsafe setSource(pattern: p)
            unsafe cairo_paint(cr)
        }
    }

    public func drawRadialGradient(_ g: CGGradient, startCenter: CGPoint, startRadius: CGFloat,
                                   endCenter: CGPoint, endRadius: CGFloat, options: CGGradientDrawingOptions) {
        guard let pat = unsafe CairoPattern(cairo_pattern_create_radial(
            Double(startCenter.x), Double(startCenter.y), Double(startRadius),
            Double(endCenter.x), Double(endCenter.y), Double(endRadius))) else { return }
        unsafe addStops(g, pat.raw)
        let before = options.contains(.drawsBeforeStartLocation), after = options.contains(.drawsAfterEndLocation)
        if before != after {
            Unsupported.note("radial gradient extended on one side only", instead: "extended on both")
        }
        unsafe cairo_pattern_set_extend(pat.raw, before || after ? CAIRO_EXTEND_PAD : CAIRO_EXTEND_NONE)
        let p = unsafe pat.raw
        render {
            defer { unsafe cairo_identity_matrix(cr) }
            guard setMatrix(gs.ctm.concatenating(flip)) else { return }
            unsafe setSource(pattern: p)
            unsafe cairo_paint(cr)
            unsafe cairo_set_source_rgba(cr, 0, 0, 0, 0)
        }
    }

    // MARK: - Transparency layers

    public func beginTransparencyLayer(auxiliaryInfo: [String: Any]? = nil) {
        saveGState()
        frames.append((.layer, stack.count))
        unsafe cairo_push_group(cr)
        gs.alpha = 1; gs.shadow = nil; gs.mask = nil; gs.blend = .normal
    }

    /// The rectangle is a hint in Quartz; the layer covers the clip here.
    public func beginTransparencyLayer(in rect: CGRect, auxiliaryInfo: [String: Any]? = nil) {
        beginTransparencyLayer(auxiliaryInfo: auxiliaryInfo)
    }

    public func endTransparencyLayer() {
        guard let top = frames.last, top.kind == .layer else { return }
        while stack.count > top.floor { restoreGState() }   // saves left open inside the layer
        frames.removeLast()
        let group = unsafe CairoPattern(cairo_pop_group(cr))
        restoreGState()                                 // the layer's own save
        if let group { composite(group, with: gs) }
        syncMirror()
    }

    // MARK: - Backend access for sibling packages

    /// Run `body` with the cairo context set up to paint in user space with
    /// the fill colour as source, through the full pipeline (alpha, shadow,
    /// mask, blend). For Otorongo's text engine. The second argument is the
    /// user-to-device matrix in cairo's sense, already applied. A CTM that
    /// cannot be inverted runs nothing.
    @_spi(Otorongo)
    public func _withBackend(_ body: (OpaquePointer, CGAffineTransform) -> Void) {
        render {
            let m = gs.ctm.concatenating(flip)
            defer { unsafe cairo_identity_matrix(cr) }
            guard setMatrix(m) else { return }
            setSource(gs.fill)
            unsafe body(cr, m)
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
        unsafe cairo_push_group(cr)
        let saved = gs
        gs.alpha = 1; gs.shadow = nil; gs.mask = nil; gs.blend = .normal
        frames.append((.blur, stack.count))
        body()
        while stack.count > frames.last!.floor { restoreGState() }  // saves the body left open
        // A layer the body began and did not end.
        while frames.last?.kind == .layer { endTransparencyLayer() }
        frames.removeLast()
        gs = saved
        guard let group = unsafe CairoPattern(cairo_pop_group(cr)),
              let blurred = blurredAlpha(of: group, sigma: Double(blur) / 2) else { return }
        // The offset, user space → device (y down).
        let d = offset.applying(gs.ctm.concatenating(flip))
        let a8 = unsafe blurred.surface.raw, x = Double(blurred.x) + Double(d.width), y = Double(blurred.y) + Double(d.height)
        render {
            setSource(color)
            unsafe cairo_mask_surface(cr, a8, x, y)
        }
    }

    // MARK: - Internals

    /// True while `renderBounded` draws a shape's coverage: every source
    /// is opaque white.
    private var shapeOnly = false

    private var filter: cairo_filter_t {
        switch gs.interpolation {
        case .none: CAIRO_FILTER_NEAREST
        case .low: CAIRO_FILTER_FAST
        case .high: CAIRO_FILTER_BEST
        case .default, .medium: CAIRO_FILTER_GOOD
        }
    }

    /// Whether a rectangle has an area and finite corners.
    private static func drawable(_ r: CGRect) -> Bool {
        r.width != 0 && r.height != 0 && r.minX.isFinite && r.minY.isFinite && r.width.isFinite && r.height.isFinite
    }

    /// Set the matrix, unless cairo would refuse it (not invertible, not
    /// finite): then leave it and return false.
    @discardableResult
    private func setMatrix(_ t: CGAffineTransform) -> Bool { unsafe setMatrix(cr, t) }
    @discardableResult
    private func setMatrix(_ c: OpaquePointer, _ t: CGAffineTransform) -> Bool {
        let det = t.a * t.d - t.b * t.c
        guard det != 0, det.isFinite, t.tx.isFinite, t.ty.isFinite else { return false }
        var m = cairo_matrix_t(xx: Double(t.a), yx: Double(t.b), xy: Double(t.c), yy: Double(t.d),
                               x0: Double(t.tx), y0: Double(t.ty))
        unsafe cairo_set_matrix(c, &m)
        return true
    }

    /// Map `image`'s pixels (y down) onto `rect` in user space, on cairo
    /// context `c`. False when that mapping cannot be inverted.
    private func placeImage(_ c: OpaquePointer, _ image: CGImage, in rect: CGRect) -> Bool {
        let t = CGAffineTransform(a: rect.width / CGFloat(image.width), b: 0, c: 0,
                                  d: -rect.height / CGFloat(image.height), tx: rect.minX, ty: rect.maxY)
        return unsafe setMatrix(c, t.concatenating(gs.ctm).concatenating(flip))
    }

    private func setSource(_ c: CGColor) {
        if shapeOnly { unsafe cairo_set_source_rgba(cr, 1, 1, 1, 1); return }
        let v = c.srgba
        unsafe cairo_set_source_rgba(cr, v.r, v.g, v.b, v.a)
    }

    /// Set `pattern` as the source, or, when drawing coverage, an opaque
    /// pattern of the same geometry and extend.
    private func setSource(pattern p: OpaquePointer) {
        guard shapeOnly else { unsafe cairo_set_source(cr, p); return }
        var x0 = 0.0, y0 = 0.0, r0 = 0.0, x1 = 0.0, y1 = 0.0, r1 = 0.0
        let white: CairoPattern?
        if unsafe cairo_pattern_get_type(p) == CAIRO_PATTERN_TYPE_RADIAL {
            unsafe cairo_pattern_get_radial_circles(p, &x0, &y0, &r0, &x1, &y1, &r1)
            white = unsafe CairoPattern(cairo_pattern_create_radial(x0, y0, r0, x1, y1, r1))
        } else {
            unsafe cairo_pattern_get_linear_points(p, &x0, &y0, &x1, &y1)
            white = unsafe CairoPattern(cairo_pattern_create_linear(x0, y0, x1, y1))
        }
        guard let white else { return }
        unsafe cairo_pattern_add_color_stop_rgba(white.raw, 0, 1, 1, 1, 1)
        unsafe cairo_pattern_add_color_stop_rgba(white.raw, 1, 1, 1, 1, 1)
        unsafe cairo_pattern_set_extend(white.raw, cairo_pattern_get_extend(p))
        unsafe cairo_set_source(cr, white.raw)
    }

    private func applyStroke() {
        unsafe cairo_set_line_width(cr, Double(gs.lineWidth))
        let cap: cairo_line_cap_t = switch gs.lineCap {
        case .butt: CAIRO_LINE_CAP_BUTT
        case .round: CAIRO_LINE_CAP_ROUND
        case .square: CAIRO_LINE_CAP_SQUARE
        }
        let join: cairo_line_join_t = switch gs.lineJoin {
        case .miter: CAIRO_LINE_JOIN_MITER
        case .round: CAIRO_LINE_JOIN_ROUND
        case .bevel: CAIRO_LINE_JOIN_BEVEL
        }
        unsafe cairo_set_line_cap(cr, cap)
        unsafe cairo_set_line_join(cr, join)
        unsafe cairo_set_miter_limit(cr, Double(gs.miterLimit))
        let d = gs.dashLengths.map(Double.init)
        let valid = d.allSatisfy { $0 >= 0 && $0.isFinite } && d.contains { $0 > 0 } && gs.dashPhase.isFinite
        if !d.isEmpty && !valid {
            Unsupported.note("a dash pattern with a negative or non-finite length, or none above zero",
                             instead: "a solid line")
        }
        if valid {
            unsafe d.withUnsafeBufferPointer { unsafe cairo_set_dash(cr, $0.baseAddress, Int32($0.count), Double(gs.dashPhase)) }
        } else {
            unsafe cairo_set_dash(cr, nil, 0, 0)
        }
    }

    private static func cairoRule(_ r: CGPathFillRule) -> cairo_fill_rule_t {
        r == .winding ? CAIRO_FILL_RULE_WINDING : CAIRO_FILL_RULE_EVEN_ODD
    }

    /// Add base-space elements to cairo's path (in device space).
    private func replay(_ els: [CGPath.Element]) {
        unsafe cairo_new_path(cr)
        setMatrix(flip)
        for e in els {
            switch e {
            case .move(let p): unsafe cairo_move_to(cr, Double(p.x), Double(p.y))
            case .line(let p): unsafe cairo_line_to(cr, Double(p.x), Double(p.y))
            case .quad(let c, let p):
                var x0 = 0.0, y0 = 0.0
                unsafe cairo_get_current_point(cr, &x0, &y0)
                let cur = CGPoint(x: x0, y: y0)      // in base space: the matrix is `flip` here
                let c1 = CGPoint(x: cur.x + 2 / 3 * (c.x - cur.x), y: cur.y + 2 / 3 * (c.y - cur.y))
                let c2 = CGPoint(x: p.x + 2 / 3 * (c.x - p.x), y: p.y + 2 / 3 * (c.y - p.y))
                unsafe cairo_curve_to(cr, Double(c1.x), Double(c1.y), Double(c2.x), Double(c2.y), Double(p.x), Double(p.y))
            case .curve(let a, let b, let p):
                unsafe cairo_curve_to(cr, Double(a.x), Double(a.y), Double(b.x), Double(b.y), Double(p.x), Double(p.y))
            case .close: unsafe cairo_close_path(cr)
            }
        }
        unsafe cairo_identity_matrix(cr)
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
        unsafe cairo_new_path(cr)
        unsafe cairo_move_to(cr, Double(pts[0].x), Double(pts[0].y))
        for p in pts.dropFirst() { unsafe cairo_line_to(cr, Double(p.x), Double(p.y)) }
        unsafe cairo_close_path(cr)
        unsafe cairo_clip(cr)
    }

    private func addStops(_ g: CGGradient, _ pat: OpaquePointer) {
        for s in g.stops { unsafe cairo_pattern_add_color_stop_rgba(pat, s.0, s.1, s.2, s.3, s.4) }
    }

    private func antialias() -> cairo_antialias_t {
        gs.shouldAntialias && gs.allowsAntialiasing ? CAIRO_ANTIALIAS_DEFAULT : CAIRO_ANTIALIAS_NONE
    }

    private static func cairoOperator(_ m: CGBlendMode) -> cairo_operator_t {
        switch m {
        case .normal: return CAIRO_OPERATOR_OVER
        case .multiply: return CAIRO_OPERATOR_MULTIPLY
        case .screen: return CAIRO_OPERATOR_SCREEN
        case .overlay: return CAIRO_OPERATOR_OVERLAY
        case .darken: return CAIRO_OPERATOR_DARKEN
        case .lighten: return CAIRO_OPERATOR_LIGHTEN
        case .colorDodge: return CAIRO_OPERATOR_COLOR_DODGE
        case .colorBurn: return CAIRO_OPERATOR_COLOR_BURN
        case .softLight: return CAIRO_OPERATOR_SOFT_LIGHT
        case .hardLight: return CAIRO_OPERATOR_HARD_LIGHT
        case .difference: return CAIRO_OPERATOR_DIFFERENCE
        case .exclusion: return CAIRO_OPERATOR_EXCLUSION
        case .hue: return CAIRO_OPERATOR_HSL_HUE
        case .saturation: return CAIRO_OPERATOR_HSL_SATURATION
        case .color: return CAIRO_OPERATOR_HSL_COLOR
        case .luminosity: return CAIRO_OPERATOR_HSL_LUMINOSITY
        case .clear: return CAIRO_OPERATOR_CLEAR
        case .copy: return CAIRO_OPERATOR_SOURCE
        case .sourceIn: return CAIRO_OPERATOR_IN
        case .sourceOut: return CAIRO_OPERATOR_OUT
        case .sourceAtop: return CAIRO_OPERATOR_ATOP
        case .destinationOver: return CAIRO_OPERATOR_DEST_OVER
        case .destinationIn: return CAIRO_OPERATOR_DEST_IN
        case .destinationOut: return CAIRO_OPERATOR_DEST_OUT
        case .destinationAtop: return CAIRO_OPERATOR_DEST_ATOP
        case .xor: return CAIRO_OPERATOR_XOR
        case .plusLighter: return CAIRO_OPERATOR_ADD
        case .plusDarker:
            Unsupported.note("CGBlendMode.plusDarker", instead: "normal")
            return CAIRO_OPERATOR_OVER
        }
    }

    /// Draw with `body`, honouring the whole state.
    private func render(_ body: () -> Void) {
        unsafe cairo_set_antialias(cr, antialias())
        if Self.clearsOutside(gs.blend) { renderBounded(body); syncMirror(); return }
        let simple = gs.shadow == nil && gs.mask == nil && gs.alpha >= 1
        if simple {
            unsafe cairo_set_operator(cr, Self.cairoOperator(gs.blend))
            body()
            unsafe cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
        } else {
            unsafe cairo_push_group(cr)
            unsafe cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
            body()
            if let group = unsafe CairoPattern(cairo_pop_group(cr)) { composite(group, with: gs) }
        }
        syncMirror()
    }

    /// Lay a group down with `state`'s alpha, shadow, mask and blend mode.
    ///
    /// Blend modes act only where the group has ink, as in Quartz. cairo
    /// bounds most operators by the shape already. Copy and clear would
    /// replace the whole clip if the group were painted, so they replace
    /// through the group's coverage. (A transparency layer is laid down as
    /// an image is: its shape is the whole clip, so sourceIn and the other
    /// unbounded modes act over all of it, in Quartz as here. Drawing
    /// primitives with those modes goes through `renderBounded`.)
    private func composite(_ group: borrowing CairoPattern, with state: GState) {
        unsafe cairo_identity_matrix(cr)
        let op = Self.cairoOperator(state.blend)
        let alpha = Double(state.alpha)
        if state.blend == .copy || state.blend == .clear {
            if let sh = state.shadow, let shadow = shadowGroup(of: group, sh) {
                unsafe replace(through: shadow.raw, clear: state.blend == .clear, alpha: alpha, mask: state.mask)
            }
            unsafe replace(through: group.raw, clear: state.blend == .clear, alpha: alpha, mask: state.mask)
            return
        }
        let masked = state.mask != nil
        if masked { unsafe cairo_push_group(cr) }
        let layOp = masked ? CAIRO_OPERATOR_OVER : op
        if let sh = state.shadow, let blurred = blurredAlpha(of: group, sigma: Double(sh.blur) / 2) {
            let c = sh.color.srgba
            unsafe cairo_set_source_rgba(cr, c.r, c.g, c.b, c.a * alpha)
            unsafe cairo_set_operator(cr, layOp)
            // Shadow offsets are in base space, y up; the device is y down.
            unsafe cairo_mask_surface(cr, blurred.surface.raw, Double(blurred.x) + Double(sh.offset.width),
                               Double(blurred.y) - Double(sh.offset.height))
        }
        unsafe cairo_set_source(cr, group.raw)
        unsafe cairo_set_operator(cr, layOp)
        unsafe cairo_paint_with_alpha(cr, alpha)
        if masked, let inner = unsafe CairoPattern(cairo_pop_group(cr)), let mask = state.mask {
            unsafe cairo_set_source(cr, inner.raw)
            unsafe cairo_set_operator(cr, op)
            unsafe cairo_mask_surface(cr, mask.surface.raw, 0, 0)
        }
        unsafe cairo_set_source_rgba(cr, 0, 0, 0, 0)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
    }

    /// The Porter-Duff modes cairo applies outside the source's shape.
    static func clearsOutside(_ mode: CGBlendMode) -> Bool {
        switch mode {
        case .sourceIn, .sourceOut, .destinationIn, .destinationAtop: true
        default: false
        }
    }

    /// Draw `body` with sourceIn, sourceOut, destinationIn or
    /// destinationAtop as Quartz does: `colour op destination` only within
    /// the shape `body` draws. cairo's operators of those names act over
    /// the whole clip, so the result is worked out over the clip and laid
    /// down through the shape's coverage, which `body` draws a second time
    /// with opaque sources. Alpha and the shadow tint the colour; the soft
    /// mask limits the coverage.
    private func renderBounded(_ body: () -> Void) {
        let op = Self.cairoOperator(gs.blend)
        unsafe cairo_push_group(cr)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
        body()
        guard let colour = unsafe CairoPattern(cairo_pop_group(cr)) else { return }
        unsafe cairo_push_group_with_content(cr, CAIRO_CONTENT_ALPHA)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
        shapeOnly = true
        body()
        shapeOnly = false
        if let mask = gs.mask {
            unsafe cairo_set_source_surface(cr, mask.surface.raw, 0, 0)
            unsafe cairo_set_operator(cr, CAIRO_OPERATOR_IN)
            unsafe cairo_paint(cr)
        }
        guard let shape = unsafe CairoPattern(cairo_pop_group(cr)) else { return }
        var plain = gs
        plain.blend = .normal; plain.mask = nil
        unsafe cairo_push_group(cr)
        composite(colour, with: plain)
        guard let drawn = unsafe CairoPattern(cairo_pop_group(cr)), let target = unsafe cairo_get_group_target(cr) else { return }
        unsafe cairo_identity_matrix(cr)
        unsafe cairo_push_group(cr)
        unsafe cairo_set_source_surface(cr, target, 0, 0)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_SOURCE)
        unsafe cairo_paint(cr)
        unsafe cairo_set_source(cr, drawn.raw)
        unsafe cairo_set_operator(cr, op)
        unsafe cairo_paint(cr)
        guard let result = unsafe CairoPattern(cairo_pop_group(cr)) else { return }
        unsafe cairo_set_source(cr, result.raw)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_SOURCE)
        unsafe cairo_mask(cr, shape.raw)
        unsafe cairo_set_source_rgba(cr, 0, 0, 0, 0)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
    }

    /// `group`'s shadow (blurred, offset, in the shadow colour) as a group of
    /// its own.
    private func shadowGroup(of group: borrowing CairoPattern, _ sh: Shadow) -> CairoPattern? {
        guard let blurred = blurredAlpha(of: group, sigma: Double(sh.blur) / 2) else { return nil }
        unsafe cairo_push_group(cr)
        let c = sh.color.srgba
        unsafe cairo_set_source_rgba(cr, c.r, c.g, c.b, c.a)
        unsafe cairo_mask_surface(cr, blurred.surface.raw, Double(blurred.x) + Double(sh.offset.width),
                           Double(blurred.y) - Double(sh.offset.height))
        return unsafe CairoPattern(cairo_pop_group(cr))
    }

    /// Copy `source` (or, with `clear`, transparency) onto the destination
    /// only where `source` has coverage: its alpha, times `alpha`, times the
    /// soft mask. The coverage is the group's alpha, so a translucent source
    /// replaces partly, where Quartz would replace by the shape alone.
    private func replace(through source: OpaquePointer, clear: Bool, alpha: Double, mask: Mask?) {
        unsafe cairo_push_group_with_content(cr, CAIRO_CONTENT_ALPHA)
        unsafe cairo_set_source(cr, source)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_SOURCE)
        unsafe cairo_paint_with_alpha(cr, alpha)
        if let mask {
            unsafe cairo_set_source_surface(cr, mask.surface.raw, 0, 0)
            unsafe cairo_set_operator(cr, CAIRO_OPERATOR_IN)
            unsafe cairo_paint(cr)
        }
        guard let coverage = unsafe CairoPattern(cairo_pop_group(cr)) else { return }
        if clear { unsafe cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR) } else {
            unsafe cairo_set_source(cr, source)
            unsafe cairo_set_operator(cr, CAIRO_OPERATOR_SOURCE)
        }
        unsafe cairo_mask(cr, coverage.raw)        // both operators are bounded by the mask
        unsafe cairo_set_source_rgba(cr, 0, 0, 0, 0)
        unsafe cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
    }

    /// An A8 plane whose pixel (0, 0) sits at device (`x`, `y`).
    struct PlacedAlpha: ~Copyable {
        let surface: CairoSurface
        let x: Int, y: Int
    }

    /// `group`'s alpha, blurred with standard deviation `sigma` (device
    /// pixels), over only the part of the device it can reach: the clip,
    /// padded by the blur's reach. Pixel for pixel the same as blurring the
    /// whole device. Nil when the group is empty.
    private func blurredAlpha(of group: borrowing CairoPattern, sigma: Double) -> PlacedAlpha? {
        let pad = Int(cgb_blur_extent(sigma))
        let clip = deviceClipBox()
        let xs = max(0, clip.xs.lowerBound - pad)..<min(width, clip.xs.upperBound + pad)
        let ys = max(0, clip.ys.lowerBound - pad)..<min(height, clip.ys.upperBound + pad)
        guard !xs.isEmpty, !ys.isEmpty,
              let flat = CairoSurface(format: CAIRO_FORMAT_ARGB32, width: xs.count, height: ys.count),
              let a8 = CairoSurface(format: CAIRO_FORMAT_A8, width: xs.count, height: ys.count) else { return nil }
        unsafe cairo_surface_set_device_offset(flat.raw, -Double(xs.lowerBound), -Double(ys.lowerBound))
        guard let c = unsafe cairo_create(flat.raw) else { return nil }
        unsafe cairo_set_source(c, group.raw)
        unsafe cairo_paint(c)
        let ok = unsafe cairo_status(c) == CAIRO_STATUS_SUCCESS
        unsafe cairo_destroy(c)
        guard ok else { return nil }
        let w = Int32(xs.count), h = Int32(ys.count), stride = a8.stride
        let plane = unsafe a8.data
        unsafe cgb_extract_alpha(flat.data, Int32(flat.stride), plane, Int32(stride), w, h)
        var x0: Int32 = 0, y0: Int32 = 0, x1: Int32 = 0, y1: Int32 = 0
        guard unsafe cgb_alpha_bounds(plane, Int32(stride), w, h, &x0, &y0, &x1, &y1) == 1 else { return nil }
        // Blur only the ink and its reach; the rest stays zero either way.
        let bx0 = max(0, Int(x0) - pad), by0 = max(0, Int(y0) - pad)
        let bx1 = min(xs.count, Int(x1) + pad), by1 = min(ys.count, Int(y1) + pad)
        _ = unsafe cgb_blur_a8(plane + by0 * stride + bx0, Int32(bx1 - bx0), Int32(by1 - by0), Int32(stride), sigma)
        unsafe cairo_surface_mark_dirty(a8.raw)
        return PlacedAlpha(surface: a8, x: xs.lowerBound, y: ys.lowerBound)
    }

    /// The clip's extents in device pixels, rounded out, within the device.
    private func deviceClipBox() -> (xs: Range<Int>, ys: Range<Int>) {
        unsafe cairo_identity_matrix(cr)
        var x1 = 0.0, y1 = 0.0, x2 = 0.0, y2 = 0.0
        unsafe cairo_clip_extents(cr, &x1, &y1, &x2, &y2)
        guard x1.isFinite, y1.isFinite, x2.isFinite, y2.isFinite else { return (0..<width, 0..<height) }
        let lx = max(0, min(width, Int(x1.rounded(.down)))), hx = max(lx, min(width, Int(x2.rounded(.up))))
        let ly = max(0, min(height, Int(y1.rounded(.down)))), hy = max(ly, min(height, Int(y2.rounded(.up))))
        return (lx..<hx, ly..<hy)
    }

    /// Run `body` with the alpha a mask image contributes, as an A8 surface.
    private func withMaskSurface<R>(for image: CGImage, _ body: (OpaquePointer) -> R) -> R? {
        if image.planeIsA8 { return unsafe image.withSurface(body) }
        guard let s = CairoSurface(format: CAIRO_FORMAT_A8, width: image.width, height: image.height) else { return nil }
        let d = unsafe s.data, ds = s.stride
        for y in 0..<image.height {
            for x in 0..<image.width {
                let p = image.pixel(x: x, y: y)
                // Luminance of the (premultiplied, over black) sample.
                unsafe d[y * ds + x] = ColorMath.luma8(p.r, p.g, p.b)
            }
        }
        unsafe cairo_surface_mark_dirty(s.raw)
        return unsafe body(s.raw)
    }

    /// Copy what drawing changed into the caller's memory, when it is in a
    /// layout other than the native one. Drawing only changes pixels inside
    /// the clip, so only those are converted; inside a layer or a blurred
    /// body nothing reaches the device until the group is laid down.
    private func syncMirror(whole: Bool = false) {
        guard let m = unsafe mirror else { return }
        guard whole || frames.isEmpty else { return }
        unsafe cairo_surface_flush(surface)
        let box = whole ? (xs: 0..<width, ys: 0..<height) : deviceClipBox()
        guard !box.xs.isEmpty, !box.ys.isEmpty else { return }
        let src = unsafe UnsafeBufferPointer(start: native.assumingMemoryBound(to: UInt8.self), count: nativeStride * height)
        let dst = unsafe UnsafeMutableBufferPointer(start: m.assumingMemoryBound(to: UInt8.self), count: bytesPerRow * height)
        var out = unsafe dst.mutableSpan
        unsafe layout.fromNative(src.span, nativeStride: nativeStride, into: &out, stride: bytesPerRow, xs: box.xs, ys: box.ys)
    }
}
