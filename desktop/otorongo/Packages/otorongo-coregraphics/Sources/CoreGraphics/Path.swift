// SPDX-License-Identifier: BSD-2-Clause
//
// Paths. A path is a list of elements in its own coordinates. Arcs and
// ellipses are stored as cubic Béziers, as Quartz does.

import Foundation

@safe // a type tag plus `points`, which is unsafe-typed (valid only during the apply callback): every read of it is marked `unsafe`
public struct CGPathElement {
    public var type: CGPathElementType
    public var points: UnsafeMutablePointer<CGPoint>
}

/// Immutable once made, so safe to share. (`@unchecked`: `CGMutablePath`
/// inherits the storage as a `var`; mutating one while another thread reads
/// it is a data race, as in Quartz.)
public class CGPath: CustomStringConvertible, Equatable, @unchecked Sendable {
    enum Element: Equatable {
        case move(CGPoint), line(CGPoint), quad(CGPoint, CGPoint), curve(CGPoint, CGPoint, CGPoint), close
    }
    var elements: [Element] = []

    init(elements: [Element]) { self.elements = elements }

    public convenience init(rect: CGRect, transform: UnsafePointer<CGAffineTransform>?) {
        let m = CGMutablePath(); unsafe m.addRect(rect, transform: transform?.pointee ?? .identity)
        self.init(elements: m.elements)
    }
    public convenience init(ellipseIn rect: CGRect, transform: UnsafePointer<CGAffineTransform>?) {
        let m = CGMutablePath(); unsafe m.addEllipse(in: rect, transform: transform?.pointee ?? .identity)
        self.init(elements: m.elements)
    }
    public convenience init(roundedRect rect: CGRect, cornerWidth: CGFloat, cornerHeight: CGFloat,
                            transform: UnsafePointer<CGAffineTransform>?) {
        let m = CGMutablePath()
        unsafe m.addRoundedRect(in: rect, cornerWidth: cornerWidth, cornerHeight: cornerHeight,
                         transform: transform?.pointee ?? .identity)
        self.init(elements: m.elements)
    }

    public var isEmpty: Bool { elements.isEmpty }

    /// The end point of the last element, or .zero.
    public var currentPoint: CGPoint { Self.currentPoint(of: elements) }

    static func currentPoint(of elements: [Element]) -> CGPoint {
        var start = CGPoint.zero, cur = CGPoint.zero
        for e in elements {
            switch e {
            case .move(let p): start = p; cur = p
            case .line(let p), .quad(_, let p), .curve(_, _, let p): cur = p
            case .close: cur = start
            }
        }
        return cur
    }

    public func copy() -> CGPath? { CGPath(elements: elements) }
    public func copy(using transform: UnsafePointer<CGAffineTransform>?) -> CGPath? {
        unsafe CGPath(elements: Self.transform(elements, transform?.pointee ?? .identity))
    }
    public func mutableCopy() -> CGMutablePath? { CGMutablePath(elements: elements) }

    /// The box containing every point, control points included.
    public var boundingBox: CGRect {
        var pts: [CGPoint] = []
        for e in elements {
            switch e {
            case .move(let p), .line(let p): pts.append(p)
            case .quad(let c, let p): pts += [c, p]
            case .curve(let c1, let c2, let p): pts += [c1, c2, p]
            case .close: break
            }
        }
        return Self.bounds(pts)
    }

    /// The tightest box around the path's points and curves (control points
    /// excluded): each curve's extremes are solved for, not sampled.
    public var boundingBoxOfPath: CGRect {
        var pts: [CGPoint] = []
        var start = CGPoint.zero, last = CGPoint.zero
        for e in elements {
            switch e {
            case .move(let p): pts.append(p); start = p; last = p
            case .line(let p): pts += [last, p]; last = p
            case .quad(let c, let p):
                pts += [last, p]
                for t in Self.quadExtremes(last.x, c.x, p.x) + Self.quadExtremes(last.y, c.y, p.y) {
                    let u = 1 - t
                    pts.append(CGPoint(x: u * u * last.x + 2 * u * t * c.x + t * t * p.x,
                                       y: u * u * last.y + 2 * u * t * c.y + t * t * p.y))
                }
                last = p
            case .curve(let c1, let c2, let p):
                pts += [last, p]
                for t in Self.cubicExtremes(last.x, c1.x, c2.x, p.x) + Self.cubicExtremes(last.y, c1.y, c2.y, p.y) {
                    let u = 1 - t
                    let a = u * u * u, b = 3 * u * u * t, c = 3 * u * t * t, d = t * t * t
                    pts.append(CGPoint(x: a * last.x + b * c1.x + c * c2.x + d * p.x,
                                       y: a * last.y + b * c1.y + c * c2.y + d * p.y))
                }
                last = p
            case .close: last = start
            }
        }
        return Self.bounds(pts)
    }

    /// Where, strictly inside (0, 1), a quadratic Bézier's coordinate turns.
    static func quadExtremes(_ p0: CGFloat, _ p1: CGFloat, _ p2: CGFloat) -> [CGFloat] {
        let d = p0 - 2 * p1 + p2
        guard d != 0 else { return [] }
        let t = (p0 - p1) / d
        return t > 0 && t < 1 ? [t] : []
    }

    /// Where, strictly inside (0, 1), a cubic Bézier's coordinate turns: the
    /// roots of its derivative, a t² + b t + c.
    static func cubicExtremes(_ p0: CGFloat, _ p1: CGFloat, _ p2: CGFloat, _ p3: CGFloat) -> [CGFloat] {
        let a = -p0 + 3 * p1 - 3 * p2 + p3, b = 2 * (p0 - 2 * p1 + p2), c = p1 - p0
        var roots: [CGFloat] = []
        if abs(a) < 1e-12 {
            if b != 0 { roots = [-c / b] }
        } else {
            let disc = b * b - 4 * a * c
            if disc >= 0 {
                let r = disc.squareRoot()
                roots = [(-b + r) / (2 * a), (-b - r) / (2 * a)]
            }
        }
        return roots.filter { $0 > 0 && $0 < 1 }
    }

    public func contains(_ point: CGPoint, using rule: CGPathFillRule = .winding,
                         transform: CGAffineTransform = .identity) -> Bool {
        let p = point.applying(transform.inverted())
        var winding = 0, crossings = 0
        for poly in Self.flatten(elements) where poly.count > 1 {
            for i in 0..<poly.count {
                let a = poly[i], b = poly[(i + 1) % poly.count]
                if (a.y <= p.y) != (b.y <= p.y) {
                    let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)
                    if x > p.x { crossings += 1; winding += b.y > a.y ? 1 : -1 }
                }
            }
        }
        return rule == .winding ? winding != 0 : crossings % 2 == 1
    }

    public func applyWithBlock(_ block: (UnsafePointer<CGPathElement>) -> Void) {
        var pts = [CGPoint](repeating: .zero, count: 3)
        unsafe pts.withUnsafeMutableBufferPointer { buf in
            let base = buf.baseAddress!
            for e in elements {
                var el = unsafe CGPathElement(type: .closeSubpath, points: base)
                switch e {
                case .move(let p): el.type = .moveToPoint; unsafe base[0] = p
                case .line(let p): el.type = .addLineToPoint; unsafe base[0] = p
                case .quad(let c, let p): el.type = .addQuadCurveToPoint; unsafe base[0] = c; unsafe base[1] = p
                case .curve(let c1, let c2, let p): el.type = .addCurveToPoint; unsafe base[0] = c1; unsafe base[1] = c2; unsafe base[2] = p
                case .close: break
                }
                unsafe withUnsafePointer(to: &el) { unsafe block($0) }
            }
        }
    }

    public var description: String { "CGPath(\(elements.count) elements)" }

    public static func == (l: CGPath, r: CGPath) -> Bool { l.elements == r.elements }

    // MARK: helpers

    static func bounds(_ pts: [CGPoint]) -> CGRect {
        guard let f = pts.first else { return .null }
        var minX = f.x, maxX = f.x, minY = f.y, maxY = f.y
        for p in pts { minX = min(minX, p.x); maxX = max(maxX, p.x); minY = min(minY, p.y); maxY = max(maxY, p.y) }
        return CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY)
    }

    static func transform(_ els: [Element], _ t: CGAffineTransform) -> [Element] {
        if t.isIdentity { return els }
        return els.map {
            switch $0 {
            case .move(let p): return .move(p.applying(t))
            case .line(let p): return .line(p.applying(t))
            case .quad(let c, let p): return .quad(c.applying(t), p.applying(t))
            case .curve(let a, let b, let p): return .curve(a.applying(t), b.applying(t), p.applying(t))
            case .close: return .close
            }
        }
    }

    /// Each subpath as a polyline; curves subdivided into 16 steps.
    static func flatten(_ els: [Element]) -> [[CGPoint]] {
        var polys: [[CGPoint]] = [], cur: [CGPoint] = []
        var last = CGPoint.zero
        func flush() { if !cur.isEmpty { polys.append(cur) }; cur = [] }
        for e in els {
            switch e {
            case .move(let p): flush(); cur = [p]; last = p
            case .line(let p): if cur.isEmpty { cur = [last] }; cur.append(p); last = p
            case .quad(let c, let p):
                if cur.isEmpty { cur = [last] }
                let p0 = last
                for i in 1...16 {
                    let t = CGFloat(i) / 16, u = 1 - t
                    cur.append(CGPoint(x: u * u * p0.x + 2 * u * t * c.x + t * t * p.x,
                                       y: u * u * p0.y + 2 * u * t * c.y + t * t * p.y))
                }
                last = p
            case .curve(let c1, let c2, let p):
                if cur.isEmpty { cur = [last] }
                let p0 = last
                for i in 1...16 {
                    let t = CGFloat(i) / 16, u = 1 - t
                    let a = u * u * u, b = 3 * u * u * t, c = 3 * u * t * t, d = t * t * t
                    cur.append(CGPoint(x: a * p0.x + b * c1.x + c * c2.x + d * p.x,
                                       y: a * p0.y + b * c1.y + c * c2.y + d * p.y))
                }
                last = p
            case .close: if let f = cur.first { last = f }; flush()
            }
        }
        flush()
        return polys
    }
}

public final class CGMutablePath: CGPath, @unchecked Sendable {
    public init() { super.init(elements: []) }
    override init(elements: [Element]) { super.init(elements: elements) }

    public func move(to p: CGPoint, transform t: CGAffineTransform = .identity) {
        elements.append(.move(p.applying(t)))
    }
    public func addLine(to p: CGPoint, transform t: CGAffineTransform = .identity) {
        guard hasCurrentPoint("addLine") else { return }
        elements.append(.line(p.applying(t)))
    }
    public func addLines(between points: [CGPoint], transform t: CGAffineTransform = .identity) {
        guard let f = points.first else { return }
        move(to: f, transform: t)
        for p in points.dropFirst() { addLine(to: p, transform: t) }
    }
    public func addQuadCurve(to end: CGPoint, control: CGPoint, transform t: CGAffineTransform = .identity) {
        guard hasCurrentPoint("addQuadCurve") else { return }
        elements.append(.quad(control.applying(t), end.applying(t)))
    }
    public func addCurve(to end: CGPoint, control1: CGPoint, control2: CGPoint,
                         transform t: CGAffineTransform = .identity) {
        guard hasCurrentPoint("addCurve") else { return }
        elements.append(.curve(control1.applying(t), control2.applying(t), end.applying(t)))
    }
    public func closeSubpath() { if !elements.isEmpty { elements.append(.close) } }

    public func addRect(_ r: CGRect, transform t: CGAffineTransform = .identity) {
        let r = r.standardized
        move(to: CGPoint(x: r.minX, y: r.minY), transform: t)
        addLine(to: CGPoint(x: r.maxX, y: r.minY), transform: t)
        addLine(to: CGPoint(x: r.maxX, y: r.maxY), transform: t)
        addLine(to: CGPoint(x: r.minX, y: r.maxY), transform: t)
        closeSubpath()
    }
    public func addRects(_ rects: [CGRect], transform t: CGAffineTransform = .identity) {
        for r in rects { addRect(r, transform: t) }
    }

    public func addEllipse(in r: CGRect, transform t: CGAffineTransform = .identity) {
        let r = r.standardized
        let c = CGPoint(x: r.midX, y: r.midY)
        // A unit circle's arcs, scaled into the rect: counter-clockwise from 0, as Quartz.
        let scale = CGAffineTransform(a: r.width / 2, b: 0, c: 0, d: r.height / 2, tx: c.x, ty: c.y).concatenating(t)
        addArcElements(center: .zero, radius: 1, start: 0, end: 2 * .pi, clockwise: false,
                       transform: scale, moveFirst: true)
        closeSubpath()
    }

    public func addRoundedRect(in r: CGRect, cornerWidth cw: CGFloat, cornerHeight ch: CGFloat,
                               transform t: CGAffineTransform = .identity) {
        let r = r.standardized
        let w = min(max(cw, 0), r.width / 2), h = min(max(ch, 0), r.height / 2)
        if w == 0 || h == 0 { addRect(r, transform: t); return }
        func corner(_ cx: CGFloat, _ cy: CGFloat, _ start: CGFloat) {
            let m = CGAffineTransform(a: w, b: 0, c: 0, d: h, tx: cx, ty: cy).concatenating(t)
            addArcElements(center: .zero, radius: 1, start: start, end: start + .pi / 2,
                           clockwise: false, transform: m, moveFirst: false)
        }
        move(to: CGPoint(x: r.minX + w, y: r.minY), transform: t)
        addLine(to: CGPoint(x: r.maxX - w, y: r.minY), transform: t)
        corner(r.maxX - w, r.minY + h, -.pi / 2)
        addLine(to: CGPoint(x: r.maxX, y: r.maxY - h), transform: t)
        corner(r.maxX - w, r.maxY - h, 0)
        addLine(to: CGPoint(x: r.minX + w, y: r.maxY), transform: t)
        corner(r.minX + w, r.maxY - h, .pi / 2)
        addLine(to: CGPoint(x: r.minX, y: r.minY + h), transform: t)
        corner(r.minX + w, r.minY + h, .pi)
        closeSubpath()
    }

    /// Quartz's arc: angles in radians from the +x axis; `clockwise` as seen
    /// in a y-up coordinate system. A line joins the current point to the
    /// arc's start, unless the path is empty.
    public func addArc(center: CGPoint, radius: CGFloat, startAngle: CGFloat, endAngle: CGFloat,
                       clockwise: Bool, transform t: CGAffineTransform = .identity) {
        addArcElements(center: center, radius: radius, start: startAngle, end: endAngle,
                       clockwise: clockwise, transform: t, moveFirst: elements.isEmpty)
    }

    public func addRelativeArc(center: CGPoint, radius: CGFloat, startAngle: CGFloat, delta: CGFloat,
                               transform t: CGAffineTransform = .identity) {
        addArc(center: center, radius: radius, startAngle: startAngle, endAngle: startAngle + delta,
               clockwise: delta < 0, transform: t)
    }

    /// The arc tangent to the lines current→tangent1End and tangent1End→tangent2End.
    public func addArc(tangent1End p1: CGPoint, tangent2End p2: CGPoint, radius: CGFloat,
                       transform t: CGAffineTransform = .identity) {
        guard hasCurrentPoint("addArc(tangent1End:)") else { return }
        let tinv = t.inverted()
        let p0 = currentPoint.applying(tinv)
        guard let a = Self.tangentArc(from: p0, p1, p2, radius) else {
            addLine(to: p1, transform: t); return
        }
        // The arc itself starts with the line to its first point. Adding one
        // here as well made two, from two roundings of the same point.
        addArcElements(center: a.center, radius: radius, start: a.startAngle, end: a.endAngle,
                       clockwise: a.clockwise, transform: t, moveFirst: false)
    }

    public func addPath(_ path: CGPath, transform t: CGAffineTransform = .identity) {
        elements += CGPath.transform(path.elements, t)
    }

    // MARK: internals

    /// Quartz: a segment needs a current point; without one it is ignored
    /// (and Quartz logs it).
    private func hasCurrentPoint(_ what: String) -> Bool {
        if !elements.isEmpty { return true }
        Unsupported.note("\(what) on a path with no current point", instead: "ignored, as Quartz does")
        return false
    }

    func addArcElements(center: CGPoint, radius: CGFloat, start: CGFloat, end: CGFloat,
                        clockwise: Bool, transform t: CGAffineTransform, moveFirst: Bool) {
        for (i, seg) in Self.arcSegments(center: center, radius: radius, start: start, end: end,
                                         clockwise: clockwise).enumerated() {
            if i == 0 {
                if moveFirst { elements.append(.move(seg.0.applying(t))) }
                else { elements.append(.line(seg.0.applying(t))) }
            }
            if let c = seg.1 { elements.append(.curve(c.0.applying(t), c.1.applying(t), c.2.applying(t))) }
        }
    }

    /// Cubic segments (each at most 90°) for an arc. The first entry's
    /// curve may be nil for a zero-length arc.
    static func arcSegments(center c: CGPoint, radius r: CGFloat, start: CGFloat, end: CGFloat,
                            clockwise: Bool) -> [(CGPoint, (CGPoint, CGPoint, CGPoint)?)] {
        var sweep = end - start
        let twoPi = 2 * CGFloat.pi
        if clockwise {
            if sweep > 0 { sweep -= twoPi * (floor(sweep / twoPi) + 1) }
            if sweep < -twoPi { sweep = -twoPi }
        } else {
            if sweep < 0 { sweep += twoPi * (floor(-sweep / twoPi) + 1) }
            if sweep > twoPi { sweep = twoPi }
        }
        let p0 = CGPoint(x: c.x + r * cos(start), y: c.y + r * sin(start))
        if sweep == 0 || r == 0 { return [(p0, nil)] }
        let n = max(1, Int(ceil(abs(sweep) / (.pi / 2) - 1e-9)))
        let step = sweep / CGFloat(n)
        let k = 4.0 / 3.0 * tan(step / 4)
        var out: [(CGPoint, (CGPoint, CGPoint, CGPoint)?)] = []
        var a = start
        for _ in 0..<n {
            let b = a + step
            let s = CGPoint(x: c.x + r * cos(a), y: c.y + r * sin(a))
            let e = CGPoint(x: c.x + r * cos(b), y: c.y + r * sin(b))
            let c1 = CGPoint(x: s.x - k * r * sin(a), y: s.y + k * r * cos(a))
            let c2 = CGPoint(x: e.x + k * r * sin(b), y: e.y - k * r * cos(b))
            out.append((s, (c1, c2, e)))
            a = b
        }
        return out
    }

    static func tangentArc(from p0: CGPoint, _ p1: CGPoint, _ p2: CGPoint, _ r: CGFloat)
        -> (center: CGPoint, start: CGPoint, startAngle: CGFloat, endAngle: CGFloat, clockwise: Bool)? {
        let v1 = CGVector(dx: p0.x - p1.x, dy: p0.y - p1.y), v2 = CGVector(dx: p2.x - p1.x, dy: p2.y - p1.y)
        let l1 = hypot(v1.dx, v1.dy), l2 = hypot(v2.dx, v2.dy)
        guard l1 > 0, l2 > 0, r > 0 else { return nil }
        let u1 = CGVector(dx: v1.dx / l1, dy: v1.dy / l1), u2 = CGVector(dx: v2.dx / l2, dy: v2.dy / l2)
        let cosA = u1.dx * u2.dx + u1.dy * u2.dy
        let angle = acos(min(max(cosA, -1), 1))
        guard angle > 1e-6, angle < .pi - 1e-6 else { return nil }
        let d = r / tan(angle / 2)
        let t1 = CGPoint(x: p1.x + u1.dx * d, y: p1.y + u1.dy * d)
        let t2 = CGPoint(x: p1.x + u2.dx * d, y: p1.y + u2.dy * d)
        let bis = CGVector(dx: u1.dx + u2.dx, dy: u1.dy + u2.dy)
        let bl = hypot(bis.dx, bis.dy)
        let dc = r / sin(angle / 2)
        let center = CGPoint(x: p1.x + bis.dx / bl * dc, y: p1.y + bis.dy / bl * dc)
        let sa = atan2(t1.y - center.y, t1.x - center.x), ea = atan2(t2.y - center.y, t2.x - center.x)
        let cross = u1.dx * u2.dy - u1.dy * u2.dx
        return (center, t1, sa, ea, cross > 0)
    }
}
