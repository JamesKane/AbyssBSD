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

    /// Every entry's cell: where it was put, and for the rest the grid's
    /// places in turn, passing over those with something put there.
    package func cells(_ places: [IconPlace?], width: CGFloat) -> [NSRect] {
        let columns = columns(in: width)
        var taken: Set<Int> = []
        for case let place? in places {
            // The grid's place its middle is in.
            let column = Int((CGFloat(place.x) + Self.column / 2) / Self.column)
            let line = Int((CGFloat(place.y) + Self.row / 2) / Self.row)
            if column < columns { taken.insert(line * columns + column) }
        }
        var next = 0
        return places.map { place in
            if let place {
                return NSRect(x: CGFloat(place.x), y: CGFloat(place.y), width: Self.column, height: Self.row)
            }
            while taken.contains(next) { next += 1 }
            next += 1
            return cell(next - 1, width: width)
        }
    }

    /// The cell of the grid's place `index`.
    package func cell(_ index: Int, width: CGFloat) -> NSRect {
        let columns = columns(in: width)
        return NSRect(x: CGFloat(index % columns) * Self.column, y: CGFloat(index / columns) * Self.row,
                      width: Self.column, height: Self.row)
    }

    package func picture(in cell: NSRect) -> NSRect {
        NSRect(x: cell.midX - icon / 2, y: cell.minY + pictureMiddle - icon / 2, width: icon, height: icon)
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
    /// A press in the view, on a thing or not.
    func iconViewPressed(_ view: IconView)
    /// Icons were moved about in the view, to these places.
    func iconViewPlaced(_ view: IconView, _ places: [(FilePath, IconPlace)])
    /// Whether the view shows a folder, whose icons may be moved about.
    func iconViewFolder(_ view: IconView) -> FilePath?
    /// A name was asked to be edited (Return on one thing).
    func iconViewRename(_ view: IconView, _ file: FilePath)
    /// What a drop of `files` would do onto `entry`, or with nil onto what
    /// the view shows; nil for nothing.
    func iconViewDrop(_ view: IconView, _ files: [FilePath], onto entry: Entry?,
        allowing allowed: NSDragOperation) -> DropAction?
    func iconViewAcceptDrop(_ view: IconView, _ files: [FilePath], onto entry: Entry?, at place: IconPlace?,
        allowing allowed: NSDragOperation) -> Bool
}

@MainActor
package final class IconView: NSView, NSDraggingSource {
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
    /// Where each entry is shown.
    package private(set) var cells: [NSRect] = []
    private var images: [String: NSImage] = [:]
    /// Where the drag going out began.
    private var dragFrom: NSPoint?
    /// Where a press may become a drag from.
    private var press: NSPoint?
    /// The folder a drag rests on.
    private var dropIndex: Int? { didSet { if dropIndex != oldValue { needsDisplay = true } } }
    private var editor: NameEditor?
    private var renamed: ((FilePath, String) -> Void)?

    package override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        registerForDraggedTypes([.fileURL])
    }

    package required init?(coder: NSCoder) { nil }

    /// Edit the name of `file` where it is shown; `done` hears the new one.
    package func rename(_ file: FilePath, done: @escaping (FilePath, String) -> Void) {
        guard let i = entries.firstIndex(where: { $0.changeable == file }) else { return }
        editor?.abandon()
        let cell = cells[i]
        let frame = NSRect(x: cell.minX + 14, y: cell.minY + grid.nameBaseline - 14,
                           width: cell.width - 28, height: 19)
        scrollToVisible(frame)
        editor = NameEditor.begin(entries[i].name, in: frame, of: self) { [weak self] name in
            self?.editor = nil
            if let name { done(file, name) }
        }
    }

    package var nameEditor: NameEditor? { editor }

    package static let nameSize: CGFloat = 12

    package override var isFlipped: Bool { true }
    package override var acceptsFirstResponder: Bool { true }

    /// Show `entries`; what was selected and is still there stays so.
    package func show(_ entries: [Entry]) {
        if entries != self.entries {
            editor?.abandon()
            editor = nil
        }
        let chosen = selection.map { self.entries[$0] }
        self.entries = entries
        selection = IndexSet(entries.indices.filter { i in chosen.contains { $0.isSame(as: entries[i]) } })
        tile()
    }

    /// Be as large as what shows it, and larger where the icons reach.
    package func tile() {
        let visible = superview?.bounds.size ?? bounds.size
        let width = max(visible.width, IconGrid.column)
        cells = grid.cells(entries.map(\.place), width: width)
        // The lowest cell ends 4 short, as the grid's last row does.
        let reach = cells.reduce(NSSize.zero) {
            NSSize(width: max($0.width, $1.maxX), height: max($0.height, $1.maxY - 4))
        }
        let wide = entries.contains { $0.place != nil } ? max(width, reach.width) : width
        setFrameSize(NSSize(width: wide, height: max(visible.height, reach.height)))
        needsDisplay = true
    }

    private func picture(_ i: Int) -> NSRect { grid.picture(in: cells[i]) }

    package var selectedEntries: [Entry] { selection.compactMap { $0 < entries.count ? entries[$0] : nil } }

    /// The entry whose picture or name is at `point`, or nil.
    package func index(at point: NSPoint) -> Int? {
        entries.indices.first { i in
            if picture(i).contains(point) { return true }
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
        let cell = cells[i]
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
        for i in entries.indices where cells[i].intersects(dirtyRect) {
            let picture = picture(i)
            let chosen = selection.contains(i) || dropIndex == i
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
            let cell = cells[i]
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
        owner?.iconViewPressed(self)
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
        if event.clickCount == 2 {
            owner?.iconViewOpen(self, selectedEntries)
        } else {
            press = convert(event.locationInWindow, from: nil)
        }
    }

    package override func mouseUp(with event: NSEvent) { press = nil }

    // MARK: Dragging out

    package override func mouseDragged(with event: NSEvent) {
        guard let from = press else { return }
        let p = convert(event.locationInWindow, from: nil)
        guard abs(p.x - from.x) > 3 || abs(p.y - from.y) > 3 else { return }
        press = nil
        let items: [NSDraggingItem] = selection.compactMap { i in
            guard i < entries.count, let file = entries[i].changeable, let url = DraggedFiles.url(of: file) else {
                return nil
            }
            let item = NSDraggingItem(pasteboardWriter: url as NSURL)
            item.setDraggingFrame(picture(i), contents: image(entries[i].icon))
            return item
        }
        dragFrom = from
        if !items.isEmpty { beginDraggingSession(with: items, event: event, source: self) }
    }

    package func draggingSession(_ session: NSDraggingSession,
                                 sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        [.copy, .move, .generic]
    }

    // MARK: Dropped on

    /// The folder under a drag, and what a drop there would do.
    private func drop(_ sender: any NSDraggingInfo) -> (index: Int?, files: [FilePath], action: DropAction?) {
        let files = DraggedFiles.of(sender)
        let at = index(at: convert(sender.draggingLocation, from: nil))
        // Onto a folder (not one being dragged), else onto the window's own.
        let own = sender.draggingSource as AnyObject === self
        let onto = at.flatMap { entries[$0].item?.kind.isBrowsable == true && !(own && selection.contains($0)) ? $0 : nil }
        let action = owner?.iconViewDrop(self, files, onto: onto.map { entries[$0] },
                                      allowing: sender.draggingSourceOperationMask) ?? nil
        return (onto, files, action)
    }

    package override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        draggingUpdated(sender)
    }

    /// Where our own drag, let go here, would move its icons; nil when it
    /// isn't one that moves them about.
    private func rearrangement(_ sender: any NSDraggingInfo) -> [(FilePath, IconPlace)]? {
        guard sender.draggingSource as AnyObject === self, let from = dragFrom,
              sender.draggingSourceOperationMask.contains(.move), let folder = owner?.iconViewFolder(self),
              drop(sender).index == nil else { return nil }
        let to = convert(sender.draggingLocation, from: nil)
        let moved: [(FilePath, IconPlace)] = selection.compactMap { i in
            guard i < entries.count, let file = entries[i].changeable, file.parent == folder else { return nil }
            return (file, IconPlace(x: Int((cells[i].minX + to.x - from.x).rounded()),
                                    y: Int((cells[i].minY + to.y - from.y).rounded())))
        }
        return moved.isEmpty ? nil : moved
    }

    package override func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
        if rearrangement(sender) != nil {
            dropIndex = nil
            return .move
        }
        let (index, _, action) = drop(sender)
        dropIndex = action == nil ? nil : index
        return action?.operation ?? []
    }

    package override func draggingExited(_ sender: (any NSDraggingInfo)?) { dropIndex = nil }
    package override func draggingEnded(_ sender: any NSDraggingInfo) { dropIndex = nil }

    package override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        if let moved = rearrangement(sender) {
            dropIndex = nil
            owner?.iconViewPlaced(self, moved)
            return true
        }
        let (index, files, action) = drop(sender)
        dropIndex = nil
        guard action != nil else { return false }
        // One thing dropped on the view itself stays where it is let go.
        var at: IconPlace?
        if index == nil, files.count == 1 {
            let p = convert(sender.draggingLocation, from: nil)
            at = IconPlace(x: Int((p.x - IconGrid.column / 2).rounded()),
                           y: Int((p.y - grid.pictureMiddle).rounded()))
        }
        return owner?.iconViewAcceptDrop(self, files, onto: index.map { entries[$0] }, at: at,
                                  allowing: sender.draggingSourceOperationMask) ?? false
    }

    package override func keyDown(with event: NSEvent) {
        guard let key = event.charactersIgnoringModifiers?.unicodeScalars.first else { return super.keyDown(with: event) }
        owner?.iconViewPressed(self)
        if key == "\r", selection.count == 1, let file = selectedEntries.first?.changeable {
            owner?.iconViewRename(self, file)
            return
        }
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
        scrollToVisible(cells[next])
    }
}
