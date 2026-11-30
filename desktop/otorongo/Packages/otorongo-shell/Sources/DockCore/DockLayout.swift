// SPDX-License-Identifier: BSD-2-Clause
//
// Where the tiles are, measured from the 10.2 reference `empty`: the shelf
// is 874 × 75 at the bottom of the display, for eleven applications, the
// separator and two more. Tiles are 64 wide, their centres at 112, 176, …
// 752; the separator's line is at 800, in a space of 32; 5 pixels of shelf
// at each end.

import Foundation

package struct DockLayout: Equatable, Sendable {
    package static let shelfHeight: CGFloat = 75
    package static let largestTile: CGFloat = 64
    package static let endPadding: CGFloat = 5
    package static let separatorSpace: CGFloat = 32
    /// The icon within its tile, from the tile's edges and the display's
    /// bottom (the tile is square).
    package static let iconInset: CGFloat = 3
    package static let tileBottom: CGFloat = 6
    /// The running mark under a tile: 9 × 5, its top 13 above the bottom
    /// (x108–116, y762–766 of 768).
    package static let markSize = CGSize(width: 9, height: 5)
    package static let markBottom: CGFloat = 1

    /// The tiles' side: smaller when they don't fit the display.
    package let tile: CGFloat
    package let width: CGFloat
    /// In the shelf's coordinates, from its bottom left: applications, then
    /// those after the separator.
    package let frames: [CGRect]
    /// The separator's line.
    package let separatorX: CGFloat

    package init(applications: Int, others: Int, displayWidth: CGFloat) {
        let count = CGFloat(applications + others)
        let fixed = Self.endPadding * 2 + Self.separatorSpace
        let side = count == 0 ? Self.largestTile
            : min(Self.largestTile, max(1, ((displayWidth - fixed) / count).rounded(.down)))
        tile = side
        width = fixed + side * count
        let separator = Self.endPadding + side * CGFloat(applications) + Self.separatorSpace / 2
        separatorX = separator
        let lift = (Self.tileBottom * side / Self.largestTile).rounded()
        frames = (0..<(applications + others)).map { i in
            let before = Self.endPadding + side * CGFloat(i) + (i < applications ? 0 : Self.separatorSpace)
            return CGRect(x: before, y: lift, width: side, height: side)
        }
    }

    /// The tile at `x`, `y` (the shelf's coordinates): the whole height of
    /// the shelf over it.
    package func tile(atX x: CGFloat, y: CGFloat) -> Int? {
        guard y >= 0, y < Self.shelfHeight else { return nil }
        return frames.firstIndex { x >= $0.minX && x < $0.maxX }
    }
}
