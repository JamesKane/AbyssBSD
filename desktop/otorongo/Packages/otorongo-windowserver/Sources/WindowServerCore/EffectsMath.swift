// SPDX-License-Identifier: BSD-2-Clause
//
// The arithmetic of the effects (PHASE6 S4): easing, a retargetable tween, the
// warps the scene applies to a window's nodes (scale to the Dock, genie, sheet
// slide) and Exposé's grid. All of it is pure values with no compositor, no
// clock and no allocation on the paths the frame calls, so the tests drive it
// with numbers. Exposé's grid is from ADE's Ebb (`EbbLayout`, behaviour
// only, relicensed BSD-2-Clause by the owner).
//
// Timing is injected everywhere: a tween is asked for its value at a time it
// is given, so nothing here reads a clock or sleeps.

// MARK: - Settings

/// How long each effect takes, in nanoseconds, and whether effects run at all.
///
/// `reduce` is the **reduce-effects** flag: every duration is zero, so an
/// effect is its end state at once and a test or a bench is deterministic.
/// It is set by the environment variable `OTO_REDUCE_EFFECTS` (any value but
/// `0` or empty) or by the WindowServer's `--reduce-effects` option.
package struct EffectSettings: Equatable, Sendable {
    package enum MinimiseStyle: String, Sendable { case scale, genie }

    package var reduce: Bool
    package var style: MinimiseStyle
    /// Jaguar's minimise takes about a quarter of a second.
    package var minimiseNs: UInt64 = 250_000_000
    package var sheetNs: UInt64 = 200_000_000
    package var menuFadeNs: UInt64 = 150_000_000
    package var exposeNs: UInt64 = 250_000_000

    package init(reduce: Bool = false, style: MinimiseStyle = .scale) {
        self.reduce = reduce; self.style = style
    }

    /// What the process was started with: `OTO_REDUCE_EFFECTS`, and
    /// `OTO_MINIMIZE_EFFECT=genie|scale`.
    package static func fromEnvironment(_ get: (String) -> String?) -> EffectSettings {
        var s = EffectSettings()
        if let v = get("OTO_REDUCE_EFFECTS"), !v.isEmpty, v != "0" { s.reduce = true }
        if let v = get("OTO_MINIMIZE_EFFECT"), let st = MinimiseStyle(rawValue: v) { s.style = st }
        return s
    }

    /// A duration as the flag leaves it.
    package func duration(_ ns: UInt64) -> UInt64 { reduce ? 0 : ns }
    package var minimise: UInt64 { duration(minimiseNs) }
    package var sheet: UInt64 { duration(sheetNs) }
    package var menuFade: UInt64 { duration(menuFadeNs) }
    package var expose: UInt64 { duration(exposeNs) }
}

// MARK: - Easing and the tween

package enum Easing {
    /// Smoothstep: slow, fast, slow; 0 at 0, 1 at 1, and monotonic.
    @inline(__always)
    package static func smooth(_ t: Float) -> Float {
        let c = min(max(t, 0), 1)
        return c * c * (3 - 2 * c)
    }
}

/// A value that moves from `from` to `to` over `duration`, and can be turned
/// round part way without a jump (Ebb's rule: Escape mid-way does not jump).
package struct Tween: Equatable, Sendable {
    package private(set) var from: Float
    package private(set) var to: Float
    package private(set) var start: UInt64
    package private(set) var duration: UInt64

    package init(from: Float, to: Float, start: UInt64, duration: UInt64) {
        self.from = from; self.to = to; self.start = start; self.duration = duration
    }

    /// The eased value at `now`. A zero duration is the end at once.
    package func value(at now: UInt64) -> Float {
        guard duration > 0 else { return to }
        guard now > start else { return from }
        let t = min(1, Float(Double(now &- start) / Double(duration)))
        return from + (to - from) * Easing.smooth(t)
    }

    package func finished(at now: UInt64) -> Bool { duration == 0 || now &- start >= duration }

    /// Run on from where it is now to `target`, over `duration`.
    package mutating func retarget(to target: Float, now: UInt64, duration d: UInt64) {
        from = value(at: now); to = target; start = now; duration = d
    }
}

// MARK: - Warps

/// One drawn piece of a rectangle: where it goes, and which rows of the
/// source it shows (`v0`…`v1`, fractions of the source's height, top down).
package struct WarpPiece: Equatable, Sendable {
    package var x: Int32, y: Int32, width: Int32, height: Int32
    package var v0: Float, v1: Float
}

/// What the scene does to a window's nodes while an effect runs. A value, so
/// a node carries one in its slot and the latch reads it without a call out.
///
/// The renderer draws axis-aligned rectangles only (a destination box and a
/// source crop), so the genie is **horizontal strips**: each strip of the
/// window is squeezed towards the Dock tile's width and centre, and the
/// strips follow the funnel's curve in y. It is the scanline approximation of
/// a mesh warp, at strip resolution (8 px), not a smooth shear.
package struct Warp: Equatable, Sendable {
    package enum Kind: UInt8, Sendable { case none, scale, genie, slide }

    package var kind: Kind = .none
    /// The window's box at home (frame included), and where it ends (a Dock
    /// tile, an Exposé slot). `t` is 0 at home and 1 at the end.
    package var from = Rect(x: 0, y: 0, width: 1, height: 1)
    package var to = Rect(x: 0, y: 0, width: 1, height: 1)
    package var t: Float = 0
    /// Slide: the layout y above which nothing is drawn, and how far the
    /// node is shifted (negative is up).
    package var clipY: Int32 = 0
    package var dy: Int32 = 0

    package static let none = Warp()

    package static func scale(from: Rect, to: Rect, t: Float) -> Warp {
        var w = Warp(); w.kind = .scale; w.from = from; w.to = to; w.t = t
        return w
    }

    package static func genie(from: Rect, to: Rect, t: Float) -> Warp {
        var w = Warp(); w.kind = .genie; w.from = from; w.to = to; w.t = t
        return w
    }

    /// A sheet that comes out of the title bar: drawn `dy` higher than it is,
    /// and clipped at `clipY` (the parent's content top).
    package static func slide(clipY: Int32, dy: Int32) -> Warp {
        var w = Warp(); w.kind = .slide; w.clipY = clipY; w.dy = dy
        return w
    }

    // MARK: Scale

    /// The box `from` has become at `t`: a straight blend of both rectangles.
    package var current: (x: Float, y: Float, w: Float, h: Float) {
        func l(_ a: Int32, _ b: Int32) -> Float { Float(a) + (Float(b) - Float(a)) * t }
        return (l(from.x, to.x), l(from.y, to.y), max(l(from.width, to.width), 0), max(l(from.height, to.height), 0))
    }

    /// `r`, a part of the window, where the scale puts it.
    package func scaled(_ r: Rect) -> WarpPiece {
        let c = current
        let sx = c.w / Float(max(from.width, 1)), sy = c.h / Float(max(from.height, 1))
        let x0 = c.x + Float(r.x - from.x) * sx, y0 = c.y + Float(r.y - from.y) * sy
        let x1 = x0 + Float(r.width) * sx, y1 = y0 + Float(r.height) * sy
        // Edges are rounded, not sizes, so pieces that touch still touch.
        let ix0 = Int32(x0.rounded()), iy0 = Int32(y0.rounded())
        return WarpPiece(x: ix0, y: iy0, width: Int32(x1.rounded()) - ix0, height: Int32(y1.rounded()) - iy0, v0: 0, v1: 1)
    }

    // MARK: Genie

    /// The Dock tile is below the window's middle (the usual: the Dock is at
    /// the bottom), so the window's bottom edge leads into it.
    private var towardsBottom: Bool { to.y + to.height / 2 >= from.y + from.height / 2 }

    /// Where the funnel is at a row of the window: `u` is 0 at the edge that
    /// leads into the tile and 1 at the far edge.
    private func funnel(u: Float) -> (y: Float, centre: Float, width: Float) {
        let tileY = Float(to.y) + Float(to.height) / 2
        let lead = Float(towardsBottom ? from.y + from.height : from.y)
        let trail = Float(towardsBottom ? from.y : from.y + from.height)
        // The leading edge goes first; the far one follows a quarter later.
        let yl = lead + (tileY - lead) * Easing.smooth(t / 0.75)
        let yt = trail + (tileY - trail) * Easing.smooth((t - 0.25) / 0.75)
        let y = yl + (yt - yl) * u
        // The squeeze runs ahead on the leading edge, so the window pours
        // into the tile rather than shrinking whole.
        let m = Easing.smooth(1.5 * t - 0.5 * u)
        let homeC = Float(from.x) + Float(from.width) / 2, tileC = Float(to.x) + Float(to.width) / 2
        return (y, homeC + (tileC - homeC) * m, Float(from.width) + (Float(to.width) - Float(from.width)) * m)
    }

    /// Row `ys` of the window, as the distance from the leading edge.
    private func u(ofRow ys: Float) -> Float {
        let v = (ys - Float(from.y)) / Float(max(from.height, 1))
        return towardsBottom ? 1 - v : v
    }

    /// How many strips `r` is drawn in: 8 px each, at most 48, and one when
    /// it is not a genie.
    package func pieceCount(of r: Rect) -> Int {
        guard kind == .genie else { return 1 }
        return min(48, max(1, Int(r.height) / 8))
    }

    /// Piece `k` of `r` drawn in `n` pieces; nil when it has no area (the
    /// window has run into the tile, or the slide has clipped it away).
    package func piece(of r: Rect, _ k: Int, of n: Int) -> WarpPiece? {
        switch kind {
        case .none:
            return WarpPiece(x: r.x, y: r.y, width: r.width, height: r.height, v0: 0, v1: 1)
        case .scale:
            let p = scaled(r)
            return p.width > 0 && p.height > 0 ? p : nil
        case .slide:
            let top = r.y + dy
            let cut = max(0, clipY - top)
            guard cut < r.height else { return nil }
            return WarpPiece(x: r.x, y: top + cut, width: r.width, height: r.height - cut,
                             v0: Float(cut) / Float(max(r.height, 1)), v1: 1)
        case .genie:
            let v0 = Float(k) / Float(n), v1 = Float(k + 1) / Float(n)
            let ys0 = Float(r.y) + v0 * Float(r.height), ys1 = Float(r.y) + v1 * Float(r.height)
            let f0 = funnel(u: u(ofRow: ys0)), f1 = funnel(u: u(ofRow: ys1))
            let mid = funnel(u: u(ofRow: (ys0 + ys1) / 2))
            let k = mid.width / Float(max(from.width, 1))
            let homeC = Float(from.x) + Float(from.width) / 2
            let xs = Float(r.x), xe = Float(r.x + r.width)
            let x0 = Int32((mid.centre + (xs - homeC) * k).rounded()), x1 = Int32((mid.centre + (xe - homeC) * k).rounded())
            let ya = Int32(min(f0.y, f1.y).rounded()), yb = Int32(max(f0.y, f1.y).rounded())
            guard x1 > x0, yb > ya else { return nil }
            return WarpPiece(x: x0, y: ya, width: x1 - x0, height: yb - ya, v0: v0, v1: v1)
        }
    }

    /// Whether any part of the window is still on screen at this `t`.
    package var isVisible: Bool {
        switch kind {
        case .none, .slide: true
        case .scale: current.w >= 1 && current.h >= 1
        case .genie: t < 1
        }
    }
}

// MARK: - The Dock tile a window goes to

/// A tile the Dock named: a rectangle in its surface.
struct MinimiseAnchor {
    weak var layer: LayerSurface?
    var x: Int32, y: Int32, width: Int32, height: Int32
}

package enum MinimiseTarget {
    /// Where a window's tile will be when no one has said: a tile-sized box
    /// at the middle of the Dock's surface, at its top edge (a Dock at the
    /// bottom of the display; on a side Dock, the middle of its edge). The
    /// Dock adds minimised tiles after its separator, so the real tile is
    /// further right; this is the honest estimate and is replaced by the
    /// Dock's own rectangle (foreign-toplevel `set_rectangle`) when it sends
    /// one.
    package static func estimate(dock: Rect?, display: Rect, tile: Int32 = 48) -> Rect {
        guard let d = dock, d.width > 0, d.height > 0 else {
            return Rect(x: display.x + display.width / 2 - tile / 2, y: display.y + display.height - tile,
                        width: tile, height: tile)
        }
        if d.width >= d.height {
            return Rect(x: d.x + d.width / 2 - tile / 2, y: d.y + d.height - tile - 6, width: tile, height: tile)
        }
        return Rect(x: d.x + d.width / 2 - tile / 2, y: d.y + d.height / 2 - tile / 2, width: tile, height: tile)
    }
}

// MARK: - Exposé's grid

/// Exposé's grid. Pure, so its promises have tests, and they are Ebb's:
/// - no two slots overlap, and every slot is inside the area;
/// - a window keeps its aspect and is never drawn larger than it is;
/// - **stable**: windows are placed in the order given, so a window's slot
///   does not jump about when another opens: it only shrinks.
package enum ExposeLayout {
    package struct Item: Equatable, Sendable {
        package let id: UInt32
        package let width: Int32, height: Int32
        package init(id: UInt32, width: Int32, height: Int32) { self.id = id; self.width = width; self.height = height }
    }

    package static func arrange(_ items: [Item], in area: Rect, gap: Int32 = 24) -> [UInt32: Rect] {
        let n = items.count
        guard n > 0, area.width > gap * 2, area.height > gap * 2 else { return [:] }
        // The column count that shows the windows largest, all told; on a
        // tie (small windows fit any grid whole), the grid whose cells are
        // most the windows' own shape, so three windows sit in a row, not a
        // tower.
        let shape = items.map { Double($0.width) / Double(max($0.height, 1)) }.reduce(0, +) / Double(n)
        var best = (cols: 1, score: -1.0, misfit: Double.infinity)
        for cols in 1...n {
            let rows = (n + cols - 1) / cols
            let cw = Double(area.width - gap * Int32(cols + 1)) / Double(cols)
            let ch = Double(area.height - gap * Int32(rows + 1)) / Double(rows)
            guard cw > 8, ch > 8 else { continue }
            var score = 0.0
            for it in items {
                let s = min(1, cw / Double(max(it.width, 1)), ch / Double(max(it.height, 1)))
                score += s * s * Double(it.width) * Double(it.height)
            }
            let misfit = abs(log((cw / ch) / shape))
            if score > best.score * 1.0001 || (score >= best.score * 0.9999 && misfit < best.misfit) {
                best = (cols, score, misfit)
            }
        }
        let cols = best.cols, rows = (n + cols - 1) / cols
        let cw = Double(area.width - gap * Int32(cols + 1)) / Double(cols)
        let ch = Double(area.height - gap * Int32(rows + 1)) / Double(rows)
        var out: [UInt32: Rect] = [:]
        for (i, it) in items.enumerated() {
            let row = i / cols, col = i % cols
            // A short last row is centred, as Exposé's was.
            let inRow = row == rows - 1 ? n - row * cols : cols
            let rowInset = Double(cols - inRow) * (cw + Double(gap)) / 2
            let s = min(1, cw / Double(max(it.width, 1)), ch / Double(max(it.height, 1)))
            let w = Double(it.width) * s, h = Double(it.height) * s
            let cx = Double(area.x) + Double(gap) + rowInset + Double(col) * (cw + Double(gap)) + (cw - w) / 2
            let cy = Double(area.y) + Double(gap) + Double(row) * (ch + Double(gap)) + (ch - h) / 2
            out[it.id] = Rect(x: Int32(cx.rounded()), y: Int32(cy.rounded()),
                              width: Int32(w.rounded(.down)), height: Int32(h.rounded(.down)))
        }
        return out
    }

    /// The topmost slot a point is in (the last of `slots` that holds it).
    package static func slot(at x: Double, _ y: Double, in slots: [(id: UInt32, rect: Rect)]) -> UInt32? {
        slots.last { s in
            x >= Double(s.rect.x) && x < Double(s.rect.x + s.rect.width)
                && y >= Double(s.rect.y) && y < Double(s.rect.y + s.rect.height)
        }?.id
    }
}

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif
