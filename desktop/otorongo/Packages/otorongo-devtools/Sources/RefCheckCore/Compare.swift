// SPDX-License-Identifier: BSD-2-Clause
//
// The comparison engine (PHASE1 P1.16, REFERENCE-SCREENS §2 step 4):
//  - geometry: edges along chosen scan lines, in both images, paired, with
//    their pixel deltas;
//  - colour: OKLab ΔE at chosen sample points;
//  - extra or missing: connected regions of large difference;
//  - masks: rectangles (text, where the font is a substitute) left out of
//    the colour and region checks, and of edges that fall inside them.
// Units and bars are in refcheck/TOLERANCES.md.

import Foundation
@_spi(Otorongo) import CoreGraphics

// MARK: - OKLab

package struct OKLab: Equatable, Sendable {
    package var L: Double, a: Double, b: Double

    package init(_ c: RGB) {
        (L, a, b) = ColorMath.oklab(r: Double(c.r) / 255, g: Double(c.g) / 255, b: Double(c.b) / 255)
    }

    /// Euclidean distance in OKLab, ×100 (so 1.0 is about a just-noticeable
    /// difference, the scale TOLERANCES.md uses).
    package static func deltaE(_ x: RGB, _ y: RGB) -> Double {
        let p = OKLab(x), q = OKLab(y)
        return 100 * ((p.L - q.L) * (p.L - q.L) + (p.a - q.a) * (p.a - q.a) + (p.b - q.b) * (p.b - q.b)).squareRoot()
    }
}

// MARK: - Request and result

package struct Tolerances: Equatable, Sendable {
    /// ΔE (OKLab ×100) allowed at a flat-fill sample.
    package var fillDeltaE = 2.0
    /// ΔE allowed at a sample on a gradient.
    package var gradientDeltaE = 3.0
    /// Geometry must match exactly at 1×.
    package var geometryPixels = 0
    /// A luma step at least this large (0…255) between neighbours is an edge.
    package var edgeStep = 24.0
    /// Two edges pair up when they are at most this far apart.
    package var edgePairing = 3
    /// A pixel differs when any channel differs by more than this (0…255).
    package var regionThreshold = 48
    /// A region this many pixels or larger is extra or missing content.
    package var regionMinArea = 4
    package init() {}
}

package enum Axis: String, Sendable { case row, column }

/// A sample point and whether it lies on a gradient.
package struct Sample: Equatable, Sendable {
    package var x: Int, y: Int
    package var gradient: Bool
    package init(x: Int, y: Int, gradient: Bool = false) { self.x = x; self.y = y; self.gradient = gradient }
}

package struct ScanLine: Equatable, Sendable {
    package var axis: Axis
    package var index: Int
    package init(_ axis: Axis, _ index: Int) { self.axis = axis; self.index = index }
}

/// A region where differences have been reviewed and accepted as a recorded
/// deviation (REFERENCE-SCREENS §2 step 4–5): `record` names the refcheck
/// record whose Deviations section accepts it, `because` says what it is.
/// A difference counts as accepted only if it lies wholly inside the rect.
package struct Acceptance: Equatable, Sendable {
    package var rect: PixelRect
    package var record: String
    package var because: String
    package init(rect: PixelRect, record: String, because: String) {
        self.rect = rect; self.record = record; self.because = because
    }
}

package struct CompareRequest: Equatable, Sendable {
    package var scanLines: [ScanLine] = []
    package var samples: [Sample] = []
    package var masks: [PixelRect] = []
    package var accepted: [Acceptance] = []
    package var tolerances = Tolerances()
    package init(scanLines: [ScanLine] = [], samples: [Sample] = [], masks: [PixelRect] = [],
                tolerances: Tolerances = Tolerances()) {
        self.scanLines = scanLines; self.samples = samples; self.masks = masks; self.tolerances = tolerances
    }
}

package struct EdgeReport: Equatable, Sendable {
    package var line: ScanLine
    /// Paired edges: (position in the reference, position in the render).
    package var pairs: [(Int, Int)]
    /// Edges in the reference with no partner in the render, and vice versa.
    package var missing: [Int]
    package var extra: [Int]
    package var maxDelta: Int { pairs.map { abs($0.0 - $0.1) }.max() ?? 0 }

    package static func == (l: EdgeReport, r: EdgeReport) -> Bool {
        l.line == r.line && l.missing == r.missing && l.extra == r.extra
            && l.pairs.map { [$0.0, $0.1] } == r.pairs.map { [$0.0, $0.1] }
    }
}

package struct SampleReport: Equatable, Sendable {
    package var sample: Sample
    package var reference: RGB
    package var render: RGB
    package var deltaE: Double
}

package struct Region: Equatable, Sendable {
    package var bounds: PixelRect
    package var area: Int
}

package struct CompareResult: Sendable {
    package var width: Int, height: Int
    package var edges: [EdgeReport]
    package var samples: [SampleReport]
    package var regions: [Region]
    /// Fraction of unmasked pixels that differ beyond the region threshold.
    package var differingFraction: Double
    /// Differences that fail the bar.
    package var reasons: [String]
    /// Differences inside an accepted region, each with the record that accepts it.
    package var acceptedReasons: [String] = []
    /// No unaccepted difference remains.
    package var passed: Bool { reasons.isEmpty }
    /// Passed, and nothing needed accepting.
    package var exact: Bool { reasons.isEmpty && acceptedReasons.isEmpty }
}

// MARK: - Comparing

package enum Compare {
    package static func run(reference: Raster, render: Raster, _ req: CompareRequest) throws -> CompareResult {
        guard reference.width == render.width, reference.height == render.height else {
            throw RefCheckError.sizeMismatch("\(reference.width)×\(reference.height) vs \(render.width)×\(render.height)")
        }
        let t = req.tolerances
        func masked(_ x: Int, _ y: Int) -> Bool { req.masks.contains { $0.contains(x, y) } }
        var reasons: [String] = [], acceptedReasons: [String] = []
        /// The acceptance covering every point, if one does.
        func acceptance(_ pts: [(Int, Int)]) -> Acceptance? {
            req.accepted.first { a in pts.allSatisfy { a.rect.contains($0.0, $0.1) } }
        }
        func judge(_ text: String, _ pts: [(Int, Int)]) {
            if let a = acceptance(pts) { acceptedReasons.append("\(text) — accepted: \(a.because) [\(a.record)]") }
            else { reasons.append(text) }
        }

        // A sample or scan line off the image checks nothing; say so rather
        // than pass without looking.
        let w = reference.width, h = reference.height
        for line in req.scanLines where line.index < 0 || line.index >= (line.axis == .row ? h : w) {
            reasons.append("geometry: \(line.axis) \(line.index) is outside the \(w)×\(h) image")
        }
        for s in req.samples where !(s.x >= 0 && s.y >= 0 && s.x < w && s.y < h) {
            reasons.append("colour: sample (\(s.x),\(s.y)) is outside the \(w)×\(h) image")
        }

        // Geometry.
        var edges: [EdgeReport] = []
        for line in req.scanLines {
            let a = Self.edges(reference, line, step: t.edgeStep).filter { !maskedEdge(line, $0, masked) }
            let b = Self.edges(render, line, step: t.edgeStep).filter { !maskedEdge(line, $0, masked) }
            let r = pair(a, b, within: t.edgePairing, line: line)
            edges.append(r)
            let name = "\(line.axis) \(line.index)"
            func pt(_ pos: Int) -> (Int, Int) { line.axis == .row ? (pos, line.index) : (line.index, pos) }
            for p in r.pairs where abs(p.0 - p.1) > t.geometryPixels {
                judge("geometry: \(name): edge moved \(p.0)→\(p.1)", [pt(p.0), pt(p.1)])
            }
            for m in r.missing { judge("geometry: \(name): edge missing in the render at \(m)", [pt(m)]) }
            for e in r.extra { judge("geometry: \(name): extra edge in the render at \(e)", [pt(e)]) }
        }

        // Colour.
        var samples: [SampleReport] = []
        for s in req.samples where s.x >= 0 && s.y >= 0 && s.x < reference.width && s.y < reference.height {
            let a = reference[s.x, s.y], b = render[s.x, s.y]
            let d = OKLab.deltaE(a, b)
            samples.append(SampleReport(sample: s, reference: a, render: b, deltaE: d))
            if masked(s.x, s.y) { continue }
            let bar = s.gradient ? t.gradientDeltaE : t.fillDeltaE
            if d > bar {
                judge(String(format: "colour: (%d,%d) %@ vs %@, ΔE %.2f > %.1f%@", s.x, s.y,
                             a.hex, b.hex, d, bar, s.gradient ? " (gradient)" : ""), [(s.x, s.y)])
            }
        }

        // Extra or missing content.
        var differ = [Bool](repeating: false, count: reference.width * reference.height)
        var counted = 0, unmasked = 0
        for y in 0..<reference.height {
            for x in 0..<reference.width where !masked(x, y) {
                unmasked += 1
                let a = reference[x, y], b = render[x, y]
                let m = max(abs(Int(a.r) - Int(b.r)), abs(Int(a.g) - Int(b.g)), abs(Int(a.b) - Int(b.b)))
                if m > t.regionThreshold { differ[y * reference.width + x] = true; counted += 1 }
            }
        }
        let regions = components(differ, width: reference.width, height: reference.height)
            .filter { $0.area >= t.regionMinArea }
        for r in regions {
            let b = r.bounds
            judge("content: \(r.area) px differ in \(b) (extra or missing)",
                  [(b.x, b.y), (b.x + b.w - 1, b.y + b.h - 1)])
        }

        return CompareResult(width: reference.width, height: reference.height, edges: edges, samples: samples,
                             regions: regions, differingFraction: unmasked == 0 ? 0 : Double(counted) / Double(unmasked),
                             reasons: reasons, acceptedReasons: acceptedReasons)
    }

    static func maskedEdge(_ line: ScanLine, _ pos: Int, _ masked: (Int, Int) -> Bool) -> Bool {
        line.axis == .row ? masked(pos, line.index) : masked(line.index, pos)
    }

    /// Positions i where the luma steps by at least `step` between i-1 and i.
    package static func edges(_ r: Raster, _ line: ScanLine, step: Double) -> [Int] {
        let n = line.axis == .row ? r.width : r.height
        guard (line.axis == .row ? r.height : r.width) > line.index, line.index >= 0, n > 1 else { return [] }
        func at(_ i: Int) -> Double { line.axis == .row ? r[i, line.index].luma : r[line.index, i].luma }
        var out: [Int] = []
        var prev = at(0)
        for i in 1..<n {
            let v = at(i)
            if abs(v - prev) >= step { out.append(i) }
            prev = v
        }
        return out
    }

    /// Pair each reference edge with a render edge within `within`: edges at
    /// the same position first, then the nearest unused one. Pairing nearest
    /// in reference order alone let one missing edge in a dense run shift
    /// every later pairing by a pixel, reporting a cascade of "moved" edges
    /// for what is one missing edge.
    static func pair(_ a: [Int], _ b: [Int], within: Int, line: ScanLine) -> EdgeReport {
        var used = Set<Int>(), matched: [Int: Int] = [:]
        let exact = Dictionary(b.enumerated().map { ($0.element, $0.offset) }, uniquingKeysWith: { first, _ in first })
        for e in a { if let i = exact[e] { used.insert(i); matched[e] = e } }
        var pairs: [(Int, Int)] = [], missing: [Int] = []
        for e in a {
            if let m = matched[e] { pairs.append((e, m)); continue }
            let best = b.enumerated().filter { !used.contains($0.offset) && abs($0.element - e) <= within }
                .min { abs($0.element - e) < abs($1.element - e) }
            if let best { used.insert(best.offset); pairs.append((e, best.element)) } else { missing.append(e) }
        }
        let extra = b.enumerated().filter { !used.contains($0.offset) }.map(\.element)
        return EdgeReport(line: line, pairs: pairs, missing: missing, extra: extra)
    }

    /// 4-connected regions of `true`.
    static func components(_ m: [Bool], width: Int, height: Int) -> [Region] {
        var seen = [Bool](repeating: false, count: m.count)
        var out: [Region] = []
        var stack: [Int] = []
        for start in 0..<m.count where m[start] && !seen[start] {
            var minX = Int.max, minY = Int.max, maxX = -1, maxY = -1, area = 0
            stack.append(start); seen[start] = true
            while let i = stack.popLast() {
                let x = i % width, y = i / width
                area += 1
                minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
                for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                where nx >= 0 && ny >= 0 && nx < width && ny < height {
                    let j = ny * width + nx
                    if m[j] && !seen[j] { seen[j] = true; stack.append(j) }
                }
            }
            out.append(Region(bounds: PixelRect(x: minX, y: minY, w: maxX - minX + 1, h: maxY - minY + 1), area: area))
        }
        return out.sorted { $0.area > $1.area }
    }

    // MARK: - Pictures for people

    /// Black where equal, through red to yellow as the difference grows.
    package static func heatMap(_ a: Raster, _ b: Raster) -> Raster {
        var out = Raster(width: a.width, height: a.height, fill: .black)
        for y in 0..<min(a.height, b.height) {
            for x in 0..<min(a.width, b.width) {
                let p = a[x, y], q = b[x, y]
                let m = max(abs(Int(p.r) - Int(q.r)), abs(Int(p.g) - Int(q.g)), abs(Int(p.b) - Int(q.b)))
                let v = min(255, m * 2)
                out[x, y] = RGB(UInt8(v), UInt8(max(0, v - 128) * 2 > 255 ? 255 : max(0, v - 128) * 2), 0)
            }
        }
        return out
    }

    /// Reference, render and heat map side by side, 4 px apart on grey.
    package static func sideBySide(_ a: Raster, _ b: Raster) -> Raster {
        let gap = 4, h = max(a.height, b.height)
        let heat = heatMap(a, b)
        var out = Raster(width: a.width + b.width + heat.width + 2 * gap, height: h, fill: RGB(128, 128, 128))
        for (img, x0) in [(a, 0), (b, a.width + gap), (heat, a.width + b.width + 2 * gap)] {
            for y in 0..<img.height { for x in 0..<img.width { out[x0 + x, y] = img[x, y] } }
        }
        return out
    }

    /// Half reference, half render.
    package static func overlay(_ a: Raster, _ b: Raster) -> Raster {
        var out = a
        for y in 0..<min(a.height, b.height) {
            for x in 0..<min(a.width, b.width) {
                let p = a[x, y], q = b[x, y]
                out[x, y] = RGB(UInt8((Int(p.r) + Int(q.r)) / 2), UInt8((Int(p.g) + Int(q.g)) / 2),
                                UInt8((Int(p.b) + Int(q.b)) / 2))
            }
        }
        return out
    }
}
