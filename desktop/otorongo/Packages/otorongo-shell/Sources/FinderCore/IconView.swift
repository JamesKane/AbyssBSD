// SPDX-License-Identifier: BSD-2-Clause
//
// The icon view: a grid of pictures with their names under them, a view of
// the Finder's own (P4.0b). The grid is filemanager-2's: columns 160 points
// apart, rows 85.
//
// **Unverified** (no reference shows them): how a selected icon looks (a
// grey ground behind the picture, the name white on blue), dragging out a
// rectangle, and what the arrows do.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

package struct IconGrid: Equatable, Sendable {
    /// The picture's side.
    package var icon: CGFloat

    package static let column: CGFloat = 160
    package static let row: CGFloat = 85
    /// Where the pictures' middles are in the first row, and the names'
    /// baselines (filemanager-2; the computer's larger pictures sit lower,
    /// filemanager-1).
    package var pictureMiddle: CGFloat { icon > 48 ? 39 : 35 }
    package var nameBaseline: CGFloat { icon > 48 ? 84 : 69 }

    package static let small = IconGrid(icon: 48)
    package static let large = IconGrid(icon: 64)

    package func columns(in width: CGFloat) -> Int { max(1, Int(width / Self.column)) }

    /// The rows, the last one ending 4 short of a whole one (filemanager-2's
    /// scroll bar: 314 of 591 shows).
    package func height(count: Int, width: CGFloat) -> CGFloat {
        let columns = columns(in: width)
        let rows = (count + columns - 1) / columns
        return rows == 0 ? 0 : CGFloat(rows) * Self.row - 4
    }

    /// The cell of entry `index`.
    package func cell(_ index: Int, width: CGFloat) -> NSRect {
        let columns = columns(in: width)
        return NSRect(x: CGFloat(index % columns) * Self.column, y: CGFloat(index / columns) * Self.row,
                      width: Self.column, height: Self.row)
    }

    package func picture(_ index: Int, width: CGFloat) -> NSRect {
        let cell = cell(index, width: width)
        return NSRect(x: cell.midX - icon / 2, y: cell.minY + pictureMiddle - icon / 2, width: icon, height: icon)
    }
}

@MainActor
package protocol IconViewDelegate: AnyObject {
    func iconViewOpen(_ view: IconView, _ entries: [Entry])
    func iconViewSelectionDidChange(_ view: IconView)
}

@MainActor
package final class IconView: NSView {
    package weak var owner: (any IconViewDelegate)?
    package private(set) var entries: [Entry] = []
    package var grid = IconGrid.small { didSet { tile() } }
    package private(set) var selection = IndexSet() {
        didSet {
            guard selection != oldValue else { return }
            needsDisplay = true
            owner?.iconViewSelectionDidChange(self)
        }
    }
    private var images: [String: NSImage] = [:]

    package static let nameSize: CGFloat = 12

    package override var isFlipped: Bool { true }
    package override var acceptsFirstResponder: Bool { true }

    /// Show `entries`; what was selected and is still there stays so.
    package func show(_ entries: [Entry]) {
        let chosen = selection.map { self.entries[$0] }
        self.entries = entries
        selection = IndexSet(entries.indices.filter { i in chosen.contains { $0.isSame(as: entries[i]) } })
        tile()
    }

    /// Be as wide as what shows it and as tall as the rows.
    package func tile() {
        let visible = superview?.bounds.size ?? bounds.size
        let width = max(visible.width, IconGrid.column)
        setFrameSize(NSSize(width: width, height: max(visible.height, grid.height(count: entries.count, width: width))))
        needsDisplay = true
    }

    package var selectedEntries: [Entry] { selection.compactMap { $0 < entries.count ? entries[$0] : nil } }

    /// The entry whose picture or name is at `point`, or nil.
    package func index(at point: NSPoint) -> Int? {
        entries.indices.first { i in
            if grid.picture(i, width: bounds.width).contains(point) { return true }
            return nameRect(i).contains(point)
        }
    }

    private static func shape(_ text: String) -> ShapedRun {
        Shaper.shape(text, size: nameSize, fonts: Appearance.fonts(.interface))
    }

    /// The name of entry `i` as drawn, and its width.
    private func nameLine(_ i: Int) -> ShapedRun {
        let name = entries[i].name
        var run = Self.shape(name)
        // A long name is cut in the middle, so that its end still tells.
        let room = IconGrid.column - 8
        if run.width > room {
            let characters = Array(name.prefix(255))
            var fits = 0, over = characters.count
            func cut(_ n: Int) -> String {
                let head = (n + 1) / 2
                return String(characters.prefix(head)) + "\u{2026}" + String(characters.suffix(n - head))
            }
            while over - fits > 1 {
                let middle = (fits + over) / 2
                if Self.shape(cut(middle)).width <= room { fits = middle } else { over = middle }
            }
            run = Self.shape(cut(fits))
        }
        return run
    }

    private func nameRect(_ i: Int) -> NSRect {
        let cell = grid.cell(i, width: bounds.width)
        let width = nameLine(i).width.rounded(.up) + 6
        return NSRect(x: cell.midX - width / 2, y: cell.minY + grid.nameBaseline - 12, width: width, height: 16)
    }

    private func image(_ name: String) -> NSImage? {
        let key = "\(name)@\(grid.icon)"
        if let made = images[key] { return made }
        let image = NSImage(themeIcon: name, size: NSSize(width: grid.icon, height: grid.icon))
        images[key] = image
        return image
    }

    package override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        for i in entries.indices where grid.cell(i, width: bounds.width).intersects(dirtyRect) {
            let picture = grid.picture(i, width: bounds.width)
            let chosen = selection.contains(i)
            if chosen {
                c.setFillColor(CGColor(gray: 0, alpha: 0.12))
                c.fill(picture.insetBy(dx: -4, dy: -4))
            }
            image(entries[i].icon)?._draw(upright: picture, flipped: true,
                                          fraction: entries[i].item?.isDotFile == true ? 0.5 : 1)
            let run = nameLine(i)
            if chosen {
                c.setFillColor(CGColor(srgbRed: 0.22, green: 0.46, blue: 0.84, alpha: 1))
                c.fill(nameRect(i))
            }
            let cell = grid.cell(i, width: bounds.width)
            c.saveGState()
            c.translateBy(x: (cell.midX - run.width / 2).rounded(), y: cell.minY + grid.nameBaseline)
            c.scaleBy(x: 1, y: -1)
            c.setFillColor(CGColor(gray: chosen ? 1 : 0, alpha: 1))
            c.draw(run, at: .zero)
            c.restoreGState()
        }
    }

    // MARK: Choosing

    package func select(_ indexes: IndexSet) {
        selection = indexes.filteredIndexSet { $0 >= 0 && $0 < self.entries.count }
    }

    package override func mouseDown(with event: NSEvent) {
        _ = window?.makeFirstResponder(self)
        let hit = index(at: convert(event.locationInWindow, from: nil))
        let adds = !event.modifierFlags.intersection([.command, .shift]).isEmpty
        guard let hit else {
            if !adds { selection = [] }
            return
        }
        if adds {
            var next = selection
            if next.contains(hit) { next.remove(hit) } else { next.insert(hit) }
            selection = next
        } else if !selection.contains(hit) {
            selection = [hit]
        }
        if event.clickCount == 2 { owner?.iconViewOpen(self, selectedEntries) }
    }

    package override func keyDown(with event: NSEvent) {
        guard let key = event.charactersIgnoringModifiers?.unicodeScalars.first else { return super.keyDown(with: event) }
        let columns = grid.columns(in: bounds.width)
        let step: Int
        switch Int(key.value) {
        case NSLeftArrowFunctionKey: step = -1
        case NSRightArrowFunctionKey: step = 1
        case NSUpArrowFunctionKey: step = -columns
        case NSDownArrowFunctionKey: step = columns
        default: return super.keyDown(with: event)
        }
        guard !entries.isEmpty else { return }
        let from = (step > 0 ? selection.last : selection.first)
        let next = from.map { min(max($0 + step, 0), entries.count - 1) } ?? 0
        selection = [next]
        scrollToVisible(grid.cell(next, width: bounds.width))
    }
}
