// SPDX-License-Identifier: BSD-2-Clause
//
// NSBezierPath (PHASE4 S1.3), from Apple's public documentation. Every
// member below has a documentation page today, except `init()`, which the
// class page does not list: it is NSObject's initialiser, Swift's spelling
// of the documented `+bezierPath`. The pages consulted give an
// "introduced" version only for the two rounded-rectangle members (10.5,
// marked below); the version of every other member is UNVERIFIED.
//
// Also not here: setClip() (CGContext cannot widen a clip), flatness,
// flattened, reversed, element(at:) and the glyph methods.
//
// Apple's class page shows no main-actor isolation, and this class has
// none. The methods that draw are @MainActor, because
// NSGraphicsContext.current is.

import Synchronization

extension NSBezierPath {
    public typealias LineCapStyle = NSBezierPathLineCapStyle
    public typealias LineJoinStyle = NSBezierPathLineJoinStyle
    public typealias WindingRule = NSBezierPathWindingRule
    public typealias ElementType = NSBezierPathElement
}

#if OTO_OBJC
@objc(NSBezierPath) @objcMembers
#endif
open class NSBezierPath: NSObject, NSCopying {
    private struct Element {
        var type: NSBezierPathElement
        /// One point for a move, a line or a close (the subpath's start);
        /// three for a curve: two control points, then the end.
        var points: [NSPoint]
    }

    private var elements: [Element] = []

    // MARK: Settings

    private struct Defaults {
        var lineWidth: CGFloat = 1
        var cap = NSBezierPathLineCapStyle.butt
        var join = NSBezierPathLineJoinStyle.miter
        var miterLimit: CGFloat = 10
        var winding = NSBezierPathWindingRule.nonZero
    }

    private static let defaults = Mutex(Defaults())

    public class var defaultLineWidth: CGFloat {
        get { defaults.withLock { $0.lineWidth } }
        set { defaults.withLock { $0.lineWidth = newValue } }
    }
    public class var defaultLineCapStyle: LineCapStyle {
        get { defaults.withLock { $0.cap } }
        set { defaults.withLock { $0.cap = newValue } }
    }
    public class var defaultLineJoinStyle: LineJoinStyle {
        get { defaults.withLock { $0.join } }
        set { defaults.withLock { $0.join = newValue } }
    }
    public class var defaultMiterLimit: CGFloat {
        get { defaults.withLock { $0.miterLimit } }
        set { defaults.withLock { $0.miterLimit = newValue } }
    }
    public class var defaultWindingRule: WindingRule {
        get { defaults.withLock { $0.winding } }
        set { defaults.withLock { $0.winding = newValue } }
    }

    /// In user space. 0 strokes the thinnest line, one device pixel
    /// (unverified). A new path takes the class defaults as they are when
    /// it is made (unverified).
    open var lineWidth: CGFloat
    open var lineCapStyle: LineCapStyle
    open var lineJoinStyle: LineJoinStyle
    open var miterLimit: CGFloat
    open var windingRule: WindingRule

    private var dashPattern: [CGFloat] = []
    private var dashPhase: CGFloat = 0

    // MARK: Making paths

    public required override init() {
        let d = Self.defaults.withLock { $0 }
        lineWidth = d.lineWidth
        lineCapStyle = d.cap
        lineJoinStyle = d.join
        miterLimit = d.miterLimit
        windingRule = d.winding
        super.init()
    }

    public convenience init(rect: NSRect) {
        self.init()
        appendRect(rect)
    }

    public convenience init(ovalIn rect: NSRect) {
        self.init()
        appendOval(in: rect)
    }

    /// Introduced in Mac OS X 10.5.
    public convenience init(roundedRect rect: NSRect, xRadius: CGFloat, yRadius: CGFloat) {
        self.init()
        appendRoundedRect(rect, xRadius: xRadius, yRadius: yRadius)
    }

    open func copy(with zone: NSZone? = nil) -> Any {
        let p = type(of: self).init()
        p.elements = elements
        p.lineWidth = lineWidth; p.lineCapStyle = lineCapStyle; p.lineJoinStyle = lineJoinStyle
        p.miterLimit = miterLimit; p.windingRule = windingRule
        p.dashPattern = dashPattern; p.dashPhase = dashPhase
        return p
    }

    // MARK: Building

    open func move(to point: NSPoint) {
        elements.append(Element(type: .moveTo, points: [point]))
    }

    /// An empty path has no current point: as Cocoa raises, this traps.
    open func line(to point: NSPoint) {
        requireCurrentPoint("line(to:)")
        elements.append(Element(type: .lineTo, points: [point]))
    }

    open func curve(to endPoint: NSPoint, controlPoint1: NSPoint, controlPoint2: NSPoint) {
        requireCurrentPoint("curve(to:controlPoint1:controlPoint2:)")
        elements.append(Element(type: .cubicCurveTo, points: [controlPoint1, controlPoint2, endPoint]))
    }

    /// Close the current subpath. The current point goes back to its start.
    /// (No move is added after the close; whether Cocoa's element list has
    /// one is unverified.)
    open func close() {
        guard !elements.isEmpty else { return }
        elements.append(Element(type: .closePath, points: [subpathStart]))
    }

    open func removeAllPoints() { elements = [] }

    open func relativeMove(to point: NSPoint) {
        let c = requireCurrentPoint("relativeMove(to:)")
        move(to: offset(point, from: c))
    }

    open func relativeLine(to point: NSPoint) {
        let c = requireCurrentPoint("relativeLine(to:)")
        line(to: offset(point, from: c))
    }

    /// All three points are relative to the current point.
    open func relativeCurve(to endPoint: NSPoint, controlPoint1: NSPoint, controlPoint2: NSPoint) {
        let c = requireCurrentPoint("relativeCurve(to:controlPoint1:controlPoint2:)")
        curve(to: offset(endPoint, from: c), controlPoint1: offset(controlPoint1, from: c),
              controlPoint2: offset(controlPoint2, from: c))
    }

    /// A closed subpath, counterclockwise from the rectangle's origin.
    open func appendRect(_ rect: NSRect) {
        appendGeometry { $0.addRect(rect) }
    }

    /// A closed subpath of curves, counterclockwise.
    open func appendOval(in rect: NSRect) {
        appendGeometry { $0.addEllipse(in: rect) }
    }

    /// A closed subpath, counterclockwise from the top left corner, with
    /// quarter-ellipse corners. Radii are held to half the sides; without
    /// both, the corners are square. (Which point of that corner comes
    /// first is unverified.) Introduced in Mac OS X 10.5.
    open func appendRoundedRect(_ rect: NSRect, xRadius: CGFloat, yRadius: CGFloat) {
        let r = rect.standardized
        let rx = min(max(xRadius, 0), r.width / 2), ry = min(max(yRadius, 0), r.height / 2)
        guard rx > 0, ry > 0 else { return appendRect(r) }
        appendGeometry { path in
            // Each arc is joined to what came before by the straight side.
            path.move(to: NSPoint(x: r.minX, y: r.maxY - ry))
            for (x, y, start) in [(r.minX + rx, r.minY + ry, CGFloat.pi), (r.maxX - rx, r.minY + ry, 1.5 * .pi),
                                  (r.maxX - rx, r.maxY - ry, 0), (r.minX + rx, r.maxY - ry, 0.5 * .pi)] {
                path.addRelativeArc(center: .zero, radius: 1, startAngle: start, delta: .pi / 2,
                                    transform: CGAffineTransform(a: rx, b: 0, c: 0, d: ry, tx: x, ty: y))
            }
            path.closeSubpath()
        }
    }

    /// Angles are in degrees, counterclockwise from the x axis. A line
    /// joins the current point to the arc's start; an empty path starts at it.
    open func appendArc(withCenter center: NSPoint, radius: CGFloat, startAngle: CGFloat, endAngle: CGFloat,
                        clockwise: Bool) {
        appendJoined { path in
            path.addArc(center: center, radius: radius, startAngle: startAngle * .pi / 180,
                        endAngle: endAngle * .pi / 180, clockwise: clockwise)
        }
    }

    /// The counterclockwise arc.
    open func appendArc(withCenter center: NSPoint, radius: CGFloat, startAngle: CGFloat, endAngle: CGFloat) {
        appendArc(withCenter: center, radius: radius, startAngle: startAngle, endAngle: endAngle, clockwise: false)
    }

    /// The arc tangent to the lines from the current point to `point1` and
    /// from `point1` to `point2`.
    open func appendArc(from point1: NSPoint, to point2: NSPoint, radius: CGFloat) {
        requireCurrentPoint("appendArc(from:to:radius:)")
        appendJoined { path in
            path.addArc(tangent1End: point1, tangent2End: point2, radius: radius)
        }
    }

    open func append(_ path: NSBezierPath) {
        elements += path.elements
    }

    /// Lines through the points; an empty path starts at the first
    /// (unverified).
    open func appendPoints(_ points: NSPointArray, count: Int) {
        for i in 0..<max(count, 0) {
            if elements.isEmpty { move(to: points[i]) } else { line(to: points[i]) }
        }
    }

    open func transform(using transform: AffineTransform) {
        for i in elements.indices {
            elements[i].points = elements[i].points.map { transform.transform($0) }
        }
    }

    // MARK: Examining

    open var isEmpty: Bool { elements.isEmpty }
    open var elementCount: Int { elements.count }

    /// Writes the element's points: three for a curve, otherwise one.
    open func element(at index: Int, associatedPoints points: NSPointArray?) -> ElementType {
        let e = elements[index]
        if let points {
            for (i, p) in e.points.enumerated() { points[i] = p }
        }
        return e.type
    }

    /// Traps on an empty path, as Cocoa raises.
    open var currentPoint: NSPoint { requireCurrentPoint("currentPoint") }

    /// The box around the lines and curves themselves. Traps on an empty
    /// path, as Cocoa raises.
    open var bounds: NSRect {
        requireCurrentPoint("bounds")
        return makeCGPath().boundingBoxOfPath
    }

    /// The box around every point, control points included; zero for an
    /// empty path (unverified).
    open var controlPointBounds: NSRect {
        isEmpty ? .zero : makeCGPath().boundingBox
    }

    /// Whether the area the path encloses holds `point`, by the nonzero
    /// winding rule whatever `windingRule` says, as documented.
    open func contains(_ point: NSPoint) -> Bool {
        makeCGPath().contains(point, using: .winding)
    }

    // MARK: Dashes

    open func setLineDash(_ pattern: UnsafePointer<CGFloat>?, count: Int, phase: CGFloat) {
        if let pattern, count > 0 {
            dashPattern = Array(UnsafeBufferPointer(start: pattern, count: count))
        } else {
            dashPattern = []
        }
        dashPhase = phase
    }

    /// `pattern`, when given, must hold the count this reports (call once
    /// with nil to learn it).
    open func getLineDash(_ pattern: UnsafeMutablePointer<CGFloat>?, count: UnsafeMutablePointer<Int>?,
                          phase: UnsafeMutablePointer<CGFloat>?) {
        if let pattern {
            for (i, v) in dashPattern.enumerated() { pattern[i] = v }
        }
        count?.pointee = dashPattern.count
        phase?.pointee = dashPhase
    }

    // MARK: Drawing

    /// Paint the inside with the current fill colour, by `windingRule`.
    @MainActor open func fill() {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.beginPath()
        c.addPath(makeCGPath())
        c.fillPath(using: cgFillRule)
    }

    /// Draw along the path with the current stroke colour.
    @MainActor open func stroke() {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.saveGState()
        defer { c.restoreGState() }
        var width = lineWidth
        if width == 0 {
            let m = c.ctm
            let scale = abs(m.a * m.d - m.b * m.c).squareRoot()
            if scale > 0 { width = 1 / scale }
        }
        c.setLineWidth(width)
        c.setLineCap(cgLineCap)
        c.setLineJoin(cgLineJoin)
        c.setMiterLimit(miterLimit)
        c.setLineDash(phase: dashPhase, lengths: dashPattern)
        c.beginPath()
        c.addPath(makeCGPath())
        c.strokePath()
    }

    /// Narrow the clip to the inside of the path, by `windingRule`.
    @MainActor open func addClip() {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.beginPath()
        c.addPath(makeCGPath())
        c.clip(using: cgFillRule)
    }

    @MainActor open class func fill(_ rect: NSRect) { NSBezierPath(rect: rect).fill() }
    @MainActor open class func stroke(_ rect: NSRect) { NSBezierPath(rect: rect).stroke() }
    @MainActor open class func clip(_ rect: NSRect) { NSBezierPath(rect: rect).addClip() }

    @MainActor open class func strokeLine(from point1: NSPoint, to point2: NSPoint) {
        let p = NSBezierPath()
        p.move(to: point1)
        p.line(to: point2)
        p.stroke()
    }

    // MARK: Internals

    private var cgFillRule: CGPathFillRule { windingRule == .evenOdd ? .evenOdd : .winding }

    private var cgLineCap: CGLineCap {
        switch lineCapStyle {
        case .butt: .butt
        case .round: .round
        case .square: .square
        @unknown default: .butt
        }
    }

    private var cgLineJoin: CGLineJoin {
        switch lineJoinStyle {
        case .miter: .miter
        case .round: .round
        case .bevel: .bevel
        @unknown default: .miter
        }
    }

    /// Where the last subpath began.
    private var subpathStart: NSPoint {
        elements.last { $0.type == .moveTo || $0.type == .closePath }?.points[0] ?? .zero
    }

    @discardableResult
    private func requireCurrentPoint(_ what: String) -> NSPoint {
        guard let last = elements.last?.points.last else {
            preconditionFailure("NSBezierPath.\(what): the path is empty, it has no current point")
        }
        return last
    }

    private func offset(_ p: NSPoint, from origin: NSPoint) -> NSPoint {
        NSPoint(x: origin.x + p.x, y: origin.y + p.y)
    }

    private func makeCGPath() -> CGPath {
        let path = CGMutablePath()
        for e in elements {
            switch e.type {
            case .lineTo: path.addLine(to: e.points[0])
            case .cubicCurveTo: path.addCurve(to: e.points[2], control1: e.points[0], control2: e.points[1])
            case .closePath: path.closeSubpath()
            default: path.move(to: e.points[0])
            }
        }
        return path
    }

    /// Append the subpaths `build` makes, using CoreGraphics' geometry.
    private func appendGeometry(_ build: (CGMutablePath) -> Void) {
        let path = CGMutablePath()
        build(path)
        take(path, skippingFirst: false, joined: false)
    }

    /// Append what `build` adds to a path whose current point is this one's,
    /// so that it joins on.
    private func appendJoined(_ build: (CGMutablePath) -> Void) {
        let path = CGMutablePath()
        let seeded = !elements.isEmpty
        if seeded { path.move(to: currentPoint) }
        build(path)
        take(path, skippingFirst: seeded, joined: true)
    }

    /// With `joined`, a line to where the path already is gets dropped:
    /// CoreGraphics' tangent arc draws the line to its start twice.
    private func take(_ path: CGPath, skippingFirst: Bool, joined: Bool) {
        var skip = skippingFirst
        path.applyWithBlock { pointer in
            if skip { skip = false; return }
            let p = pointer.pointee.points
            switch pointer.pointee.type {
            case .moveToPoint: move(to: p[0])
            case .addLineToPoint: if !(joined && p[0] == elements.last?.points.last) { line(to: p[0]) }
            case .addCurveToPoint: curve(to: p[2], controlPoint1: p[0], controlPoint2: p[1])
            case .closeSubpath: close()
            case .addQuadCurveToPoint: break    // none of the shapes built here has one
            @unknown default: break
            }
        }
    }
}
