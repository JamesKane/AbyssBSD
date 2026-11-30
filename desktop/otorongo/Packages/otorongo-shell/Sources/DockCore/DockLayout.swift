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
    package let width: CGFloat
    package let height: CGFloat
    /// In the shelf's coordinates, from its bottom left: applications, then
    /// those after the separator.
    package let frames: [CGRect]
    /// The separator's line.
    package let separatorX: CGFloat

    package init(applications: Int, others: Int, displayWidth: CGFloat) {
        let count = CGFloat(applications + others)
        // The separator's space is half a tile, so it counts as half of
        // one.
        let ends = Self.endPadding
        let fitting = (displayWidth - Self.freeWidth - ends * 2) / (count + 0.5)
        let side = max(1, min(Self.largestTile, fitting))
        let space = side / 2
        tile = side
        width = (ends * 2 + space + side * count).rounded()
        // 11 more than a tile: 75 in `empty`, 53 in `full`.
        height = (side + 11).rounded()
        // The middle of the space: 800 in `empty`, 785.8 and the line at
        // 786 in `full`.
        separatorX = (ends + side * CGFloat(applications) + space / 2).rounded()
        let lift = (Self.tileBottom * side / Self.largestTile).rounded()
        frames = (0..<(applications + others)).map { i in
            let before = ends + side * CGFloat(i) + (i < applications ? 0 : space)
            return CGRect(x: before, y: lift, width: side, height: side)
        }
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
        guard y >= 0, y < height else { return nil }
        return frames.firstIndex { x >= $0.minX && x < $0.maxX }
    }
}
