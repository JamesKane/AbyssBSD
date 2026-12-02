// SPDX-License-Identifier: BSD-2-Clause

import Foundation

public final class CGGradient: Sendable {
    let space: CGColorSpace
    /// (location, sRGB-encoded r, g, b, a) after conversion.
    let stops: [(Double, Double, Double, Double, Double)]

    public init?(colorsSpace space: CGColorSpace?, colors: [CGColor], locations: [CGFloat]?) {
        guard !colors.isEmpty, locations == nil || locations!.count == colors.count else { return nil }
        let sp = space ?? .sRGBSpace
        self.space = sp
        let locs = locations ?? colors.indices.map { colors.count == 1 ? 0 : CGFloat($0) / CGFloat(colors.count - 1) }
        var raw: [(Double, [CGFloat])] = []
        for (c, l) in zip(colors, locs) {
            let v = c.srgba
            raw.append((Double(l), [CGFloat(v.r), CGFloat(v.g), CGFloat(v.b), CGFloat(v.a)]))
        }
        stops = CGGradient.expand(raw, linearSpace: sp.transfer == .linear)
    }

    public convenience init?(colorSpace space: CGColorSpace, colorComponents: UnsafePointer<CGFloat>,
                 locations: UnsafePointer<CGFloat>?, count: Int) {
        guard count > 0 else { return nil }
        let n = space.numberOfComponents + 1
        var colors: [CGColor] = []
        for i in 0..<count {
            unsafe colors.append(CGColor(space: space, comps: Array(UnsafeBufferPointer(start: colorComponents + i * n, count: n))))
        }
        let locs = unsafe locations.map { unsafe Array(UnsafeBufferPointer(start: $0, count: count)) }
        self.init(colorsSpace: space, colors: colors, locations: locs)
    }

    /// A gradient defined in a linear space interpolates linearly in light,
    /// which the sRGB backend reproduces by adding intermediate stops.
    static func expand(_ raw: [(Double, [CGFloat])], linearSpace: Bool) -> [(Double, Double, Double, Double, Double)] {
        // Stops at one location keep their given order (a hard edge).
        let sorted = raw.enumerated().sorted { ($0.element.0, $0.offset) < ($1.element.0, $1.offset) }.map(\.element)
        func tuple(_ l: Double, _ c: [CGFloat]) -> (Double, Double, Double, Double, Double) {
            (l, Double(c[0]), Double(c[1]), Double(c[2]), Double(c[3]))
        }
        guard linearSpace, sorted.count > 1 else { return sorted.map { tuple($0.0, $0.1) } }
        var out: [(Double, Double, Double, Double, Double)] = []
        for i in 0..<(sorted.count - 1) {
            let (l0, c0) = sorted[i], (l1, c1) = sorted[i + 1]
            for k in 0..<16 {
                let t = CGFloat(k) / 16
                var c: [CGFloat] = []
                for j in 0..<3 { c.append(CGColorSpace.encode(CGColorSpace.decode(c0[j]) * (1 - t) + CGColorSpace.decode(c1[j]) * t)) }
                c.append(c0[3] * (1 - t) + c1[3] * t)
                out.append(tuple(l0 + (l1 - l0) * Double(t), c))
            }
        }
        out.append(tuple(sorted.last!.0, sorted.last!.1))
        return out
    }
}
