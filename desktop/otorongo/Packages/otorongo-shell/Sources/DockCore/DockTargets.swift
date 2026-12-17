// SPDX-License-Identifier: BSD-2-Clause
//
// Where each window's tile is, for the WindowServer (foreign-toplevel
// `set_rectangle`, ADR-0004): a minimise or restore flies to the real tile.
// A window that is not minimised has no tile yet; it is told where its tile
// will be, the slot a minimised window takes (after the applications and
// the windows already minimised, before the Trash), in the Dock as it will
// then be laid out. Pure, so the arithmetic has tests.

import Foundation
import WaylandClient

package enum DockTargets {
    /// A rectangle in the Dock surface's coordinates: from its top left, y
    /// down, in points, as `set_rectangle` takes it.
    package struct Rectangle: Equatable, Sendable {
        package var x: Int32, y: Int32, width: Int32, height: Int32
        package init(x: Int32, y: Int32, width: Int32, height: Int32) {
            self.x = x; self.y = y; self.width = width; self.height = height
        }
    }

    /// Tile `index` of `layout` on a surface `surfaceWidth` × `surfaceHeight`
    /// with the shelf centred on it (`DockView.origin`). The view draws with
    /// y up, so the surface's y is measured from its top. `surfaceWidth` and `surfaceHeight` are the
    /// surface's own; at a side of the display (`position`) the shelf runs along its height.
    package static func rectangle(layout: DockLayout, index: Int, surfaceWidth: CGFloat,
                                  surfaceHeight: CGFloat, position: DockPosition = .bottom) -> Rectangle? {
        guard layout.frames.indices.contains(index) else { return nil }
        let along = position.isVertical ? surfaceHeight : surfaceWidth
        let across = position.isVertical ? surfaceWidth : surfaceHeight
        let origin = CGFloat(Int(along) / 2 - Int(layout.width) / 2)
        let r = position.viewRect(layout.frames[index].offsetBy(dx: origin, dy: 0), along: along, across: across)
        return Rectangle(x: Int32(r.minX.rounded()), y: Int32((surfaceHeight - r.maxY).rounded()),
                         width: Int32(r.width.rounded()), height: Int32(r.height.rounded()))
    }

    /// Which shell window (`ShellWindow.id`) each foreign toplevel is: the
    /// standard protocol has no number for a window, so they are paired by
    /// application, title and whether minimised, in the order each side lists
    /// them. A key that both sides hold the same number of times pairs
    /// one-to-one in order (two windows with one title keep their order: the
    /// WindowServer announces both lists in the order the windows opened); a
    /// key they disagree about is left unpaired, never guessed, and its
    /// windows fly to the WindowServer's own estimate until the lists agree.
    package static func pair(foreign: [ForeignToplevelInfo], applications: [ShellApplication]) -> [UInt32: UInt32] {
        struct Key: Hashable { var appID: String; var title: String; var minimized: Bool }
        var shell: [Key: [UInt32]] = [:]
        for a in applications {
            for w in a.windows { shell[Key(appID: a.appID, title: w.title, minimized: w.isMinimized), default: []].append(w.id) }
        }
        var theirs: [Key: [UInt32]] = [:]
        for f in foreign { theirs[Key(appID: f.appID, title: f.title, minimized: f.isMinimized), default: []].append(f.id) }
        var out: [UInt32: UInt32] = [:]
        for (key, ids) in theirs {
            guard let mine = shell[key], mine.count == ids.count else { continue }
            for (f, w) in zip(ids, mine) { out[f] = w }
        }
        return out
    }
}
