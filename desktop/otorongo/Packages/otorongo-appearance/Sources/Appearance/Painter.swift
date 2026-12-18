// SPDX-License-Identifier: BSD-2-Clause
//
// The draw-list runner, over CoreGraphics (PHASE1 P1.11). It replaces ADE's
// cairo runner and keeps its semantics:
//
//  - A list draws in the widget's own space: 0 0 is its top-left, y grows
//    down, `w` and `h` are its size. The runner gets there with a flip in the
//    CTM, so cairo-style arcs ("radians, clockwise from 3 o'clock") and
//    rotations keep their meaning. Text is drawn upright with a local flip.
//  - Non-solid paints fill by clipping to the shape. Non-solid strokes are
//    drawn as a solid stroke in a transparency layer, then painted with
//    `sourceIn`.
//  - `glow`, `shadow` and text `halo` are blurred copies, made with
//    CoreGraphics' `_drawBlurred` SPI.
//
// It cannot execute anything: a list is data (DrawList.swift).

import Foundation
import Synchronization
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

struct DrawContext {
    var rect: CGRect            // in the caller's user space (y up)
    var state: DrawState
    var label: String
    var placeholder: String
    var parameters: [String: Double]
    var colors: [String: Color]
}

struct Painter {
    let theme: Theme
    let fonts: FontSet
    let cg: CGContext
    let ctx: DrawContext

    /// What `push` and `layer` open, so each close undoes its own opening
    /// and the end of a list unwinds in order. (The parser already checks
    /// that a list's frames nest; this keeps the runner from trusting it.)
    private enum Frame { case push, layer }

    func run(_ list: DrawList) {
        cg.saveGState()
        cg.translateBy(x: ctx.rect.minX, y: ctx.rect.maxY)
        cg.scaleBy(x: 1, y: -1)
        var shape: Shape?, more: [Shape] = []
        var frames: [Frame] = []
        func close(_ f: Frame) {
            if f == .layer { cg.endTransparencyLayer() }
            cg.restoreGState()
        }
        for step in list.steps where step.runs(in: ctx.state) {
            if let g = step.group {
                switch g {
                case .layer(let sh):
                    cg.saveGState()
                    if let sh {
                        // Widget space (y down) → CG's base space (y up), through the CTM.
                        let off = CGSize(width: eval(sh.dx), height: eval(sh.dy)).applying(cg.ctm)
                        let t = cg.ctm, scale = sqrt(abs(t.a * t.d - t.b * t.c))
                        cg.setShadow(offset: off, blur: eval(sh.blur) * scale, color: resolve(sh.color).cg)
                    }
                    cg.beginTransparencyLayer()
                    frames.append(.layer)
                case .endLayer:
                    guard frames.last == .layer else { continue }
                    close(frames.removeLast())
                case .blend(let m): cg.setBlendMode(m)
                }
                continue
            }
            switch step.op {
            case .shape(let s): shape = s; more = []
            case .andShape(let s): if shape == nil { shape = s } else { more.append(s) }
            case .fill(let p):
                guard let s = shape else { continue }
                fill(path([s] + more), p, bounds(s), evenOdd: step.evenOdd)
            case .stroke(let p, let width, let round, let dash):
                guard let s = shape else { continue }
                stroke(path([s] + more), p, bounds(s), eval(width), round: round, dash: dash)
            case .bevel(let width, let hi, let lo):
                guard case .rect(let x, let y, let w, let h, _, _)? = shape else { continue }
                bevel(CGRect(x: eval(x), y: eval(y), width: eval(w), height: eval(h)), eval(width), resolve(hi), resolve(lo))
            case .innerShadow(let c, let size, let extent):
                // The shape and its `and` subpaths, as every other op takes it;
                // the shadow falls from the first shape's top.
                guard let s = shape else { continue }
                let b = bounds(s), col = resolve(c), sz = eval(size)
                cg.saveGState()
                cg.addPath(path([s] + more)); cg.clip()
                cg.clip(to: CGRect(x: b.minX, y: b.minY, width: b.width, height: extent.map(eval) ?? sz))
                gradient([(0, col), (1, col.with(a: 0))], from: CGPoint(x: 0, y: b.minY), to: CGPoint(x: 0, y: b.minY + sz))
                cg.restoreGState()
            case .glow(let c, let radius, let strength):
                // The shape and its `and` subpaths: a whole icon's silhouette glows as one.
                guard let s = shape else { continue }
                let col = resolve(c)
                blurred(path([s] + more), col.with(a: min(1, col.a * max(0, min(4, eval(strength))))), eval(radius), .zero)
            case .shadow(let c, let dx, let dy, let blur):
                guard let s = shape else { continue }
                blurred(path([s] + more), resolve(c), eval(blur), CGSize(width: eval(dx), height: eval(dy)))
            case .rules(let kind, let from, let every, let until, let p, let width):
                guard let s = shape else { continue }
                rules(kind, bounds(s), eval(from), eval(every), until.map(eval), p, eval(width))
            case .text(let t): text(t)
            case .move(let dx, let dy): cg.translateBy(x: eval(dx), y: eval(dy))
            case .rotate(let a): cg.rotate(by: eval(a))
            case .scale(let sx, let sy): cg.scaleBy(x: eval(sx), y: eval(sy))
            case .push: cg.saveGState(); frames.append(.push)
            case .pop:
                guard frames.last == .push else { continue }
                close(frames.removeLast())
            case .clip:
                guard let s = shape else { continue }
                cg.addPath(path([s] + more)); cg.clip(using: step.evenOdd ? .evenOdd : .winding)
            }
        }
        while let f = frames.popLast() { close(f) }
        cg.restoreGState()
    }

    // MARK: operands and colours

    func eval(_ o: Operand) -> CGFloat {
        switch o {
        case .number(let d): return CGFloat(d)
        case .width: return ctx.rect.width
        case .height: return ctx.rect.height
        case .metric(let k): return CGFloat(theme.metrics[k] ?? 0)
        case .parameter(let p): return CGFloat(ctx.parameters[p] ?? theme.parameters[p] ?? 0)
        case .textWidth(let size, let role):
            return Shaper.shape(ctx.label, size: eval(size), fonts: fonts.chain(role, bold: false)).width
        case .negate(let a): return -eval(a)
        case .minimum(let a, let b): return min(eval(a), eval(b))
        case .maximum(let a, let b): return max(eval(a), eval(b))
        case .floor(let a): return eval(a).rounded(.down)
        case .binary(let a, let op, let b):
            let l = eval(a), r = eval(b)
            switch op {
            case .add: return l + r
            case .subtract: return l - r
            case .multiply: return l * r
            case .divide: return r == 0 ? 0 : l / r
            }
        }
    }

    /// A Blue colour as the Graphite variant draws it, when the part is drawn in that state and the
    /// theme says how (`graphite.chroma`, `graphite.hueFrom`, `graphite.hueTo`, `graphite.feather`).
    func recoloured(_ c: Color) -> Color {
        guard ctx.state.contains(.graphite), let scale = theme.metrics["graphite.chroma"],
              let from = theme.metrics["graphite.hueFrom"], let to = theme.metrics["graphite.hueTo"] else { return c }
        return c.graphite(scale: scale, from: from, to: to, feather: theme.metrics["graphite.feather"] ?? 0)
    }

    func resolve(_ c: ColorRef) -> Color {
        switch c {
        case .literal(let col): return recoloured(col)
        case .token(let k):
            // Graphite: the theme's own `graphite.<token>` first, else the Blue colour recoloured.
            if ctx.state.contains(.graphite), let own = theme.colors["graphite." + k] { return own }
            return recoloured(theme.colors[k] ?? .clear)
        case .parameter(let p): return ctx.colors[p] ?? .clear
        case .alpha(let base, let a): return resolve(base).with(a: a)
        case .shift(let base, let d):
            let b = resolve(base)
            return d < 0 ? Color(max(0, b.r + d), max(0, b.g + d), max(0, b.b + d), b.a)
                         : Color(min(1, b.r + d), min(1, b.g + d), min(1, b.b + d), b.a)
        case .fade(let base, let p):
            let b = resolve(base)
            return b.with(a: b.a * (ctx.parameters[p] ?? theme.parameters[p] ?? 0))
        case .mix(let a, let b, let t): return Color.mixOKLCH(resolve(a), resolve(b), t)
        }
    }

    // MARK: shapes

    func path(_ shapes: [Shape]) -> CGMutablePath {
        let p = CGMutablePath()
        for s in shapes { add(s, to: p) }
        return p
    }

    private func arcStart(_ cx: CGFloat, _ cy: CGFloat, _ r: CGFloat, _ a: CGFloat) -> CGPoint {
        CGPoint(x: cx + r * cos(a), y: cy + r * sin(a))
    }

    func add(_ s: Shape, to p: CGMutablePath) {
        switch s {
        case .rect(let x, let y, let w, let h, let r, let corners):
            let rect = CGRect(x: eval(x), y: eval(y), width: eval(w), height: eval(h))
            let rad = min(r.map(eval) ?? 0, rect.width / 2, rect.height / 2)
            if rad <= 0 { p.addRect(rect); return }
            switch corners {
            case .all: p.addRoundedRect(in: rect, cornerWidth: rad, cornerHeight: rad)
            case .top, .bottom:
                // y grows down here: the top is minY.
                let top = corners == .top
                let (x0, x1, y0, y1) = (rect.minX, rect.maxX, rect.minY, rect.maxY)
                if top {
                    p.move(to: CGPoint(x: x0, y: y1))
                    p.addLine(to: CGPoint(x: x0, y: y0 + rad))
                    p.addArc(center: CGPoint(x: x0 + rad, y: y0 + rad), radius: rad, startAngle: .pi, endAngle: 1.5 * .pi, clockwise: false)
                    p.addLine(to: CGPoint(x: x1 - rad, y: y0))
                    p.addArc(center: CGPoint(x: x1 - rad, y: y0 + rad), radius: rad, startAngle: 1.5 * .pi, endAngle: 2 * .pi, clockwise: false)
                    p.addLine(to: CGPoint(x: x1, y: y1))
                } else {
                    p.move(to: CGPoint(x: x0, y: y0))
                    p.addLine(to: CGPoint(x: x1, y: y0))
                    p.addLine(to: CGPoint(x: x1, y: y1 - rad))
                    p.addArc(center: CGPoint(x: x1 - rad, y: y1 - rad), radius: rad, startAngle: 0, endAngle: 0.5 * .pi, clockwise: false)
                    p.addLine(to: CGPoint(x: x0 + rad, y: y1))
                    p.addArc(center: CGPoint(x: x0 + rad, y: y1 - rad), radius: rad, startAngle: 0.5 * .pi, endAngle: .pi, clockwise: false)
                }
                p.closeSubpath()
            }
        case .ellipse(let x, let y, let w, let h):
            let ew = eval(w), eh = eval(h)
            guard ew > 0, eh > 0 else { return }
            p.addEllipse(in: CGRect(x: eval(x), y: eval(y), width: ew, height: eh))
        case .circle(let cx, let cy, let r):
            let x = eval(cx), y = eval(cy), rr = eval(r)
            p.move(to: arcStart(x, y, rr, 0))
            p.addArc(center: CGPoint(x: x, y: y), radius: rr, startAngle: 0, endAngle: 2 * .pi, clockwise: false)
            p.closeSubpath()
        case .arc(let cx, let cy, let r, let a0, let a1):
            let x = eval(cx), y = eval(cy), rr = eval(r), s0 = eval(a0)
            p.move(to: arcStart(x, y, rr, s0))
            p.addArc(center: CGPoint(x: x, y: y), radius: rr, startAngle: s0, endAngle: eval(a1), clockwise: false)
        case .path(let segs, let closed):
            for seg in segs {
                switch seg {
                case .move(let x, let y): p.move(to: CGPoint(x: eval(x), y: eval(y)))
                case .line(let x, let y): p.addLine(to: CGPoint(x: eval(x), y: eval(y)))
                case .curve(let x1, let y1, let x2, let y2, let x, let y):
                    p.addCurve(to: CGPoint(x: eval(x), y: eval(y)), control1: CGPoint(x: eval(x1), y: eval(y1)),
                               control2: CGPoint(x: eval(x2), y: eval(y2)))
                case .arc(let cx, let cy, let r, let a0, let a1):
                    p.addArc(center: CGPoint(x: eval(cx), y: eval(cy)), radius: eval(r), startAngle: eval(a0),
                             endAngle: eval(a1), clockwise: false)
                }
            }
            if closed { p.closeSubpath() }
        }
    }

    /// The band a vertical gradient spans (ADE's rule: a circle's is cy - r for 2r).
    func bounds(_ s: Shape) -> CGRect {
        switch s {
        case .rect(let x, let y, let w, let h, _, _), .ellipse(let x, let y, let w, let h):
            return CGRect(x: eval(x), y: eval(y), width: eval(w), height: eval(h))
        case .circle(let cx, let cy, let r), .arc(let cx, let cy, let r, _, _):
            let rr = eval(r)
            return CGRect(x: eval(cx) - rr, y: eval(cy) - rr, width: rr * 2, height: rr * 2)
        case .path:
            let b = path([s]).boundingBox
            return b.isNull ? .zero : b
        }
    }

    // MARK: paints

    func fill(_ p: CGPath, _ paint: Paint, _ b: CGRect, evenOdd: Bool = false) {
        let rule: CGPathFillRule = evenOdd ? .evenOdd : .winding
        if case .solid(let c) = paint {
            cg.setFillColor(resolve(c).cg)
            cg.addPath(p)
            cg.fillPath(using: rule)
            return
        }
        cg.saveGState()
        cg.addPath(p); cg.clip(using: rule)
        cover(paint, b, area: p.boundingBox)
        cg.restoreGState()
    }

    func stroke(_ p: CGPath, _ paint: Paint, _ b: CGRect, _ width: CGFloat, round: Bool, dash: [Double]) {
        cg.saveGState()
        cg.setLineWidth(width)
        if !dash.isEmpty { cg.setLineDash(phase: 0, lengths: dash.map { CGFloat($0) }) }
        if round { cg.setLineCap(.round); cg.setLineJoin(.round) }
        if case .solid(let c) = paint {
            cg.setStrokeColor(resolve(c).cg)
            cg.addPath(p); cg.strokePath()
        } else {
            cg.beginTransparencyLayer()
            cg.setStrokeColor(CGColor(gray: 0, alpha: 1))
            cg.addPath(p); cg.strokePath()
            cg.setBlendMode(.sourceIn)
            let area = p.boundingBox.insetBy(dx: -width, dy: -width)
            cover(paint, b, area: area)
            cg.endTransparencyLayer()
        }
        cg.restoreGState()
    }

    func gradient(_ stops: [(Double, Color)], from a: CGPoint, to b: CGPoint) {
        guard let g = makeGradient(stops) else { return }
        cg.drawLinearGradient(g, start: a, end: b, options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    }

    func makeGradient(_ stops: [(Double, Color)]) -> CGGradient? {
        let sorted = stops.sorted { $0.0 < $1.0 }
        return CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: sorted.map { $0.1.cg },
                          locations: sorted.map { CGFloat($0.0) })
    }

    /// Paint `paint` over `area` (already clipped by the caller); `b` is the
    /// shape's band for vertical gradients.
    func cover(_ paint: Paint, _ b: CGRect, area: CGRect) {
        switch paint {
        case .solid(let c):
            cg.setFillColor(resolve(c).cg); cg.fill(area)
        case .vertical(let st):
            gradient(st.map { ($0.0, resolve($0.1)) }, from: CGPoint(x: 0, y: b.minY), to: CGPoint(x: 0, y: b.maxY))
        case .linear(let x0, let y0, let x1, let y1, let st):
            gradient(st.map { ($0.0, resolve($0.1)) }, from: CGPoint(x: eval(x0), y: eval(y0)), to: CGPoint(x: eval(x1), y: eval(y1)))
        case .radial(let x0, let y0, let r0, let x1, let y1, let r1, let st):
            guard let g = makeGradient(st.map { ($0.0, resolve($0.1)) }) else { return }
            cg.drawRadialGradient(g, startCenter: CGPoint(x: eval(x0), y: eval(y0)), startRadius: eval(r0),
                                  endCenter: CGPoint(x: eval(x1), y: eval(y1)), endRadius: eval(r1),
                                  options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        case .conic(let cx, let cy, let r, let st):
            conic(CGPoint(x: eval(cx), y: eval(cy)), eval(r), st.map { ($0.0, resolve($0.1)) })
        case .stripes(let angle, let w1, let c1, let w2, let c2):
            let a = max(1, eval(w1)), bb = max(1, eval(w2)), period = a + bb
            cg.saveGState()
            let across = angle.truncatingRemainder(dividingBy: 360) == 90
            if !across && angle.truncatingRemainder(dividingBy: 360) != 0 { cg.rotate(by: CGFloat(-angle * .pi / 180)) }
            let big = area.insetBy(dx: -max(area.width, area.height), dy: -max(area.width, area.height))
            let col1 = resolve(c1).cg, col2 = resolve(c2).cg
            if across {
                var y = floor(big.minY / period) * period
                while y < big.maxY {
                    cg.setFillColor(col1); cg.fill(CGRect(x: big.minX, y: y, width: big.width, height: a))
                    cg.setFillColor(col2); cg.fill(CGRect(x: big.minX, y: y + a, width: big.width, height: bb))
                    y += period
                }
            } else {
                var x = floor(big.minX / period) * period
                while x < big.maxX {
                    cg.setFillColor(col1); cg.fill(CGRect(x: x, y: big.minY, width: a, height: big.height))
                    cg.setFillColor(col2); cg.fill(CGRect(x: x + a, y: big.minY, width: bb, height: big.height))
                    x += period
                }
            }
            cg.restoreGState()
        case .noise(let seed, let alpha):
            guard let tile = Self.noiseTile(seed, alpha) else { return }
            var y = floor(area.minY / 128) * 128
            while y < area.maxY {
                var x = floor(area.minX / 128) * 128
                while x < area.maxX { cg.draw(tile, in: CGRect(x: x, y: y, width: 128, height: 128)); x += 128 }
                y += 128
            }
        case .dots(let spacing, let radius, let c):
            let sp = max(2, eval(spacing)), r = eval(radius)
            cg.setFillColor(resolve(c).cg)
            var y = floor(area.minY / sp) * sp
            while y < area.maxY {
                var x = floor(area.minX / sp) * sp
                while x < area.maxX {
                    cg.fillEllipse(in: CGRect(x: x + sp / 2 - r, y: y + sp / 2 - r, width: 2 * r, height: 2 * r))
                    x += sp
                }
                y += sp
            }
        }
    }

    /// A conic sweep as thin wedges (offsets are fractions of a turn from 3
    /// o'clock, clockwise on screen).
    func conic(_ c: CGPoint, _ r: CGFloat, _ stops: [(Double, Color)]) {
        var st = stops.sorted { $0.0 < $1.0 }
        guard let first = st.first, let last = st.last else { return }
        if first.0 > 0 { st.insert((0, first.1), at: 0) }
        if last.0 < 1 { st.append((1, last.1)) }
        func at(_ t: Double) -> Color {
            for i in 0..<(st.count - 1) where t <= st[i + 1].0 {
                let (o0, c0) = st[i], (o1, c1) = st[i + 1]
                let f = o1 > o0 ? (t - o0) / (o1 - o0) : 0
                return Color(c0.r + (c1.r - c0.r) * f, c0.g + (c1.g - c0.g) * f, c0.b + (c1.b - c0.b) * f, c0.a + (c1.a - c0.a) * f)
            }
            return st.last!.1
        }
        let n = 360
        for i in 0..<n {
            let t0 = Double(i) / Double(n), t1 = Double(i + 1) / Double(n)
            let a0 = CGFloat(t0 * 2 * .pi), a1 = CGFloat(t1 * 2 * .pi) + 0.004   // overlap: no seams
            let w = CGMutablePath()
            w.move(to: c)
            w.addLine(to: CGPoint(x: c.x + r * cos(a0), y: c.y + r * sin(a0)))
            w.addArc(center: c, radius: r, startAngle: a0, endAngle: a1, clockwise: false)
            w.closeSubpath()
            cg.setFillColor(at((t0 + t1) / 2).cg)
            cg.addPath(w); cg.fillPath()
        }
    }

    private struct NoiseKey: Hashable { let seed: UInt32, alpha: Double }
    private static let noiseTiles = Mutex<[NoiseKey: CGImage]>([:])

    /// A repeating 128×128 white-noise tile (xorshift; deterministic per seed).
    static func noiseTile(_ seed: UInt32, _ alpha: Double) -> CGImage? {
        let key = NoiseKey(seed: seed, alpha: alpha)
        if let t = noiseTiles.withLock({ $0[key] }) { return t }
        var s = seed == 0 ? 0x9e3779b9 : seed
        var bytes = [UInt8](repeating: 0, count: 128 * 128)
        let a = alpha * 255
        for i in bytes.indices {
            s ^= s << 13; s ^= s >> 17; s ^= s << 5
            bytes[i] = UInt8(Double(s & 0xff) / 255 * a)
        }
        guard let p = CGDataProvider(data: Data(bytes)),
              let img = CGImage(width: 128, height: 128, bitsPerComponent: 8, bitsPerPixel: 8, bytesPerRow: 128,
                                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGBitmapInfo(alphaInfo: .alphaOnly),
                                provider: p, decode: nil, shouldInterpolate: false, intent: .defaultIntent) else { return nil }
        // Two threads may both make it; the tiles are identical, and the first stays.
        return noiseTiles.withLock { tiles in
            if let t = tiles[key] { return t }
            tiles[key] = img
            return img
        }
    }

    // MARK: effects

    func bevel(_ r: CGRect, _ width: CGFloat, _ hi: Color, _ lo: Color) {
        guard width > 0 else { return }
        cg.setFillColor(hi.cg)
        cg.fill(CGRect(x: r.minX, y: r.minY, width: r.width, height: width))
        cg.fill(CGRect(x: r.minX, y: r.minY + width, width: width, height: r.height - width))
        cg.setFillColor(lo.cg)
        cg.fill(CGRect(x: r.minX + width, y: r.maxY - width, width: r.width - width, height: width))
        cg.fill(CGRect(x: r.maxX - width, y: r.minY + width, width: width, height: r.height - 2 * width))
    }

    func blurred(_ p: CGPath, _ c: Color, _ radius: CGFloat, _ offset: CGSize) {
        guard radius > 0 || offset != .zero else { return }
        cg._drawBlurred(blur: radius, color: c.cg, offset: offset) {
            cg.setFillColor(CGColor(gray: 0, alpha: 1))
            cg.addPath(p)
            cg.fillPath()
        }
    }

    func rules(_ kind: RuleKind, _ b: CGRect, _ from: CGFloat, _ every: CGFloat, _ until: CGFloat?, _ p: Paint, _ width: CGFloat) {
        guard every > 0 else { return }
        let lines = CGMutablePath()
        var n = 0
        switch kind {
        case .across:
            var y = b.minY + from
            while y < b.maxY, n < 10_000 {
                lines.move(to: CGPoint(x: b.minX, y: y)); lines.addLine(to: CGPoint(x: b.maxX, y: y))
                y += every; n += 1
            }
        case .slant:
            var x = from
            let limit = until ?? b.maxX
            while x < limit, n < 10_000 {
                lines.move(to: CGPoint(x: x, y: b.maxY)); lines.addLine(to: CGPoint(x: x + b.height, y: b.minY))
                x += every; n += 1
            }
        }
        stroke(lines, p, b, width, round: false, dash: [])
    }

    // MARK: text

    func text(_ t: TextOp) {
        var str: String
        switch t.content {
        case .label: str = ctx.label
        case .literal(let s): str = s
        }
        var col = resolve(t.color)
        if str.isEmpty, let ph = t.placeholder, !ctx.placeholder.isEmpty { str = ctx.placeholder; col = resolve(ph) }
        if t.upper { str = str.uppercased() }
        guard !str.isEmpty else { return }
        let size = t.size.map(eval) ?? CGFloat(theme.fontSize)
        let x = eval(t.x), y = eval(t.y)
        let chain = fonts.chain(t.role, bold: t.bold)
        // No face for the role and no fallback: nothing to draw with.
        guard let primary = chain.first else { return }

        func placed(_ s: String) -> (ShapedRun, CGPoint) {
            let run = Shaper.shape(s, size: size, fonts: chain).tracked(CGFloat(t.tracking))
            let m = primary.metrics(size: size)
            let baseline = t.baseline ? y : y + (m.ascent - m.descent) / 2
            let left: CGFloat = t.align == .left ? x : t.align == .center ? x - run.width / 2 : x - run.width
            return (run, CGPoint(x: left, y: baseline))
        }
        func draw(_ run: ShapedRun, at o: CGPoint, _ c: Color) {
            cg.saveGState()
            cg.translateBy(x: o.x, y: o.y)
            cg.scaleBy(x: 1, y: -1)          // upright glyphs in the y-down widget space
            cg.setFillColor(c.cg)
            cg.draw(run, at: .zero)
            cg.restoreGState()
        }

        if let halo = t.halo {
            let (run, o) = placed(str)
            cg._drawBlurred(blur: eval(t.haloRadius), color: resolve(halo).cg) { draw(run, at: o, Color(0, 0, 0)) }
        }
        if let g = t.ghost {
            let ghost: String
            switch g {
            // The ASCII digits of the text, each an 8 (an LCD's unlit segments).
            case .eights: ghost = String(decoding: str.utf8.map { $0 >= 0x30 && $0 <= 0x39 ? 0x38 : $0 }, as: UTF8.self)
            case .literal(let s): ghost = s
            }
            let (run, o) = placed(t.upper ? ghost.uppercased() : ghost)
            draw(run, at: o, col.with(a: col.a * t.ghostAlpha))
        }
        let (run, o) = placed(str)
        draw(run, at: o, col)
    }
}

/// The fonts a theme draws with: per role, regular and bold, plus fallbacks.
final class FontSet: Sendable {
    private struct Key: Hashable { let role: TextRole, bold: Bool }
    private let chains = Mutex<[Key: [Font]]>([:])
    let families: [TextRole: String]
    let fallback: [Font]

    init(families: [TextRole: String], fallback: [Font]) {
        self.families = families
        self.fallback = fallback
    }

    /// The role's face (or the interface face), then the fallbacks. Empty
    /// only when the theme names no face that exists and there is no fallback.
    func chain(_ role: TextRole, bold: Bool) -> [Font] {
        let key = Key(role: role, bold: bold)
        if let c = chains.withLock({ $0[key] }) { return c }
        var c: [Font] = []
        if let fam = families[role] ?? families[.interface],
           let f = Font.matching(family: fam, weight: bold ? .bold : .regular) {
            c.append(f)
        }
        c += fallback.filter { f in !c.contains(f) }
        return chains.withLock { chains in
            if let had = chains[key] { return had }
            chains[key] = c
            return c
        }
    }
}
