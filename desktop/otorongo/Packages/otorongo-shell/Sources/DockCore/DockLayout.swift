// SPDX-License-Identifier: BSD-2-Clause
//
// Where the tiles are, measured from the 10.2 references `empty` and
// `full`. In `empty` the shelf is 874 × 75 at the bottom of the display, for
// eleven applications, the separator and two more: tiles 64 wide, their
// centres at 112, 176, … 752, the separator's line at 800 in a space of 32,
// 5 pixels of shelf at each end. `full` has eighteen and five, which don't
// fit: the whole Dock is smaller. Its shelf is x 12–1011 (1000 wide, 12
// free at each side) and 53 high, and its running marks (the same size) are
// at pixels 38, 80, … 754 and its separator at 786: tiles of 42.13, with the
// same 5 pixels at each end.

import Foundation

package struct DockLayout: Equatable, Sendable {
    package static let shelfHeight: CGFloat = 75
    package static let largestTile: CGFloat = 64
    package static let endPadding: CGFloat = 5
    /// The display a Dock that has had to shrink leaves free, both sides
    /// together.
    package static let freeWidth: CGFloat = 24
    /// The icon within its tile, from the tile's edges and the display's
    /// bottom (the tile is square), at full size.
    package static let iconInset: CGFloat = 3
    package static let tileBottom: CGFloat = 6
    /// The running mark under a tile: 9 × 5, its top 13 above the bottom
    /// (x108–116, y762–766 of 768).
    package static let markSize = CGSize(width: 9, height: 5)
    package static let markBottom: CGFloat = 1

    /// The tiles' side: smaller when they don't fit the display.
    package let tile: CGFloat
    package private(set) var width: CGFloat
    package let height: CGFloat
    /// In the shelf's coordinates, from its bottom left: applications, then
    /// those after the separator. Magnified, they stay in the coordinates of
    /// the shelf at rest.
    package private(set) var frames: [CGRect]
    /// The separator's line.
    package private(set) var separatorX: CGFloat
    /// The shelf's left edge: 0 at rest, further left when magnified.
    package private(set) var minX: CGFloat = 0
    /// How many frames stand before the separator.
    private let before: Int

    /// The shelf's height for tiles of at most `tile` points: 11 more than a tile.
    package static func shelfHeight(forTile tile: CGFloat) -> CGFloat { (tile + 11).rounded() }

    /// `along` is the display's length along the edge the Dock stands on; `largestTile` is the person's
    /// Dock Size (the references are at 64).
    package init(applications: Int, others: Int, displayWidth: CGFloat, largestTile: CGFloat = DockLayout.largestTile) {
        let count = CGFloat(applications + others)
        // The separator's space is half a tile, so it counts as half of
        // one.
        let ends = Self.endPadding
        let fitting = (displayWidth - Self.freeWidth - ends * 2) / (count + 0.5)
        let side = max(1, min(largestTile, fitting))
        let space = side / 2
        tile = side
        before = applications
        width = (ends * 2 + space + side * count).rounded()
        // 11 more than a tile: 75 in `empty`, 53 in `full`.
        height = (side + 11).rounded()
        // The middle of the space: 800 in `empty`, 785.8 and the line at
        // 786 in `full`.
        separatorX = (ends + side * CGFloat(applications) + space / 2).rounded()
        let lift = (Self.tileBottom * side / Self.largestTile).rounded()
        frames = (0..<(applications + others)).map { i in
            let left = ends + side * CGFloat(i) + (i < applications ? 0 : space)
            return CGRect(x: left, y: lift, width: side, height: side)
        }
    }

    // MARK: Magnification

    /// How far from the pointer tiles grow, in tiles. Jaguar's curve isn't
    /// measured: a raised cosine (refcheck/dock-magnification.md).
    static let reach: CGFloat = 3

    /// The Dock with the pointer at `x` (the shelf's coordinates at rest):
    /// the tile under it grown to `largest`, its neighbours less the further
    /// they are, all standing on the same line and none over another. What
    /// was under the pointer stays under it. The shelf spreads to hold them,
    /// as high as before.
    package func magnified(pointer x: CGFloat, largest: CGFloat) -> DockLayout {
        guard largest > tile, !frames.isEmpty else { return self }
        let sides = frames.map { frame -> CGFloat in
            let distance = min(1, abs(frame.midX - x) / (Self.reach * tile))
            return tile + (largest - tile) * (1 + cos(.pi * distance)) / 2
        }
        // The frame the pointer is over, else the nearest.
        let at = frames.indices.min { abs(frames[$0].midX - x) < abs(frames[$1].midX - x) }!
        // Past its edges the pointer keeps its distance.
        let into = (x - frames[at].minX) / tile
        let held = min(max(into, 0), 1)
        var left = x - held * sides[at] - (into - held) * tile
        let space = tile / 2
        for i in 0..<at { left -= sides[i] }
        if before <= at { left -= space }
        var out = self
        var next = left
        var line = next
        out.frames = frames.indices.map { i in
            if i == before { line = next + space / 2; next += space }
            let frame = CGRect(x: next, y: frames[i].minY, width: sides[i], height: sides[i])
            next += sides[i]
            return frame
        }
        if before >= frames.count { line = next + space / 2; next += space }
        out.separatorX = line.rounded()
        let ends = frames[0].minX - (before == 0 ? space : 0)
        out.minX = left - ends
        out.width = next + ends - out.minX
        return out
    }

    /// `magnified(pointer:largest:)`, kept within `span` (the display, in the
    /// shelf's coordinates at rest), with `x` where the pointer is seen.
    ///
    /// A busy Dock has no room to spread. One too wide for the span is made
    /// smaller all over, and one that would stand past an end is moved in;
    /// either would take the tiles from under the pointer, so the Dock is
    /// laid out for the point that comes to lie under it. That point is found
    /// by halving: where a point of the shelf is seen only moves one way as
    /// the point does.
    package func magnified(pointer x: CGFloat, largest: CGFloat, within span: ClosedRange<CGFloat>) -> DockLayout {
        guard largest > tile, !frames.isEmpty else { return self }
        func fitted(_ p: CGFloat) -> (layout: DockLayout, seenAt: CGFloat) {
            var m = magnified(pointer: p, largest: largest)
            let from = m.minX
            let scale = min(1, (span.upperBound - span.lowerBound) / m.width)
            let width = m.width * scale
            let left = min(max(p + (from - p) * scale, span.lowerBound), span.upperBound - width)
            func placed(_ v: CGFloat) -> CGFloat { left + (v - from) * scale }
            m.frames = m.frames.map {
                CGRect(x: placed($0.minX), y: $0.minY, width: $0.width * scale, height: $0.height * scale)
            }
            m.separatorX = placed(m.separatorX).rounded()
            m.minX = left
            m.width = width
            return (m, placed(p))
        }
        let direct = fitted(x)
        if abs(direct.seenAt - x) < 0.01 { return direct.layout }
        var low = span.lowerBound - largest * Self.reach, high = span.upperBound + largest * Self.reach
        // 24 halvings of two displays: under a ten-thousandth of a point.
        for _ in 0..<24 {
            let middle = (low + high) / 2
            if fitted(middle).seenAt < x { low = middle } else { high = middle }
        }
        return fitted((low + high) / 2).layout
    }

    /// How far past its shelf at rest, on one side or the other, a magnified
    /// Dock can reach.
    package func spread(largest: CGFloat) -> CGFloat {
        guard largest > tile, !frames.isEmpty else { return 0 }
        var most: CGFloat = 0
        for x in stride(from: 0, through: width, by: 2) {
            let m = magnified(pointer: x, largest: largest)
            most = max(most, -m.minX, m.minX + m.width - width)
        }
        return most.rounded(.up)
    }

    /// Where tile `i`'s running mark goes: centred on the pixel its middle
    /// is in.
    package func mark(under i: Int) -> CGRect {
        CGRect(x: frames[i].midX.rounded(.down) - (Self.markSize.width / 2).rounded(.down), y: Self.markBottom,
               width: Self.markSize.width, height: Self.markSize.height)
    }

    /// The tile at `x`, `y` (the shelf's coordinates): the whole height of
    /// the shelf over it.
    package func tile(atX x: CGFloat, y: CGFloat) -> Int? {
        // A magnified tile stands above the shelf.
        guard y >= 0 else { return nil }
        return frames.firstIndex { x >= $0.minX && x < $0.maxX && y < max(height, $0.maxY) }
    }
}


/// The hop of a tile whose application is starting (PHASE6 S5): it jumps and lands again and again until the
/// application is up, or `giveUp` seconds pass. Composed from memory of the behaviour, not from a reference.
package enum DockBounce {
    /// One hop, up and down.
    package static let period = 0.7
    /// The highest the tile rises, in points; the surface above the shelf is `DockView.labelRoom` high.
    package static let height: CGFloat = 20
    package static let giveUp = 12.0

    /// How far up the tile is `elapsed` seconds after the bounce began: 0 once it has given up.
    package static func offset(after elapsed: TimeInterval) -> CGFloat {
        guard elapsed >= 0, elapsed < giveUp else { return 0 }
        let phase = elapsed.truncatingRemainder(dividingBy: period) / period      // 0 ..< 1 through a hop
        // A parabola: up fast, hanging at the top, down and landed.
        return height * CGFloat(4 * phase * (1 - phase))
    }
}
