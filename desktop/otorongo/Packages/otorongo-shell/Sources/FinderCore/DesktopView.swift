// SPDX-License-Identifier: BSD-2-Clause
//
// The desktop (PHASE4 S5.6, D4): the picture behind everything, with the
// disks and what is in ~/Desktop as icons down its right side.
//
// The startup disk's place is `empty`'s: its picture's middle 73 points in
// from the right and 59 down, its name below. **Unverified,** no reference
// having a second icon: the 80 points from one down to the next, the columns
// that go leftward, and how a selected one looks. The picture itself is the
// theme's own `wallpaper`, not Jaguar's.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

@MainActor
package protocol DesktopDelegate: AnyObject {
    /// A press on the desktop, on an icon or not.
    func desktopPressed()
    func desktopOpen(_ entries: [Entry])
    func desktopRename(_ file: FilePath, to name: String)
    /// What a drop of `files` would do onto the folder `entry`, or with nil
    /// onto the desktop.
    func desktopDrop(_ files: [FilePath], onto entry: Entry?,
        allowing allowed: NSDragOperation) -> DropAction?
    /// The folder whose things may be moved about here.
    var desktopFolder: FilePath { get }
    func desktopPlaced(_ places: [(FilePath, IconPlace)])
    func desktopAcceptDrop(_ files: [FilePath], onto entry: Entry?, at place: IconPlace?,
        allowing allowed: NSDragOperation) -> Bool
}

@MainActor
package final class DesktopView: NSView, NSDraggingSource {
    package weak var owner: (any DesktopDelegate)?
    package private(set) var entries: [Entry] = []
    package private(set) var selection = IndexSet() { didSet { if selection != oldValue { needsDisplay = true } } }
    private var images: [String: NSImage] = [:]
    /// Each picture's middle, as arranged for `arrangedSize`.
    private var middles: [NSPoint] = []
    private var arrangedSize = NSSize.zero
    /// Where the drag going out began.
    private var dragFrom: NSPoint?
    private var press: NSPoint?
    private var dropIndex: Int? { didSet { if dropIndex != oldValue { needsDisplay = true } } }
    package private(set) var nameEditor: NameEditor?

    package override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        registerForDraggedTypes([.fileURL])
    }

    package required init?(coder: NSCoder) { nil }
    package override var acceptsFirstResponder: Bool { true }

    package var selectedEntries: [Entry] { selection.compactMap { $0 < entries.count ? entries[$0] : nil } }

    package func deselect() { selection = [] }

    package func select(files: [FilePath]) {
        let wanted = Set(files)
        selection = IndexSet(entries.indices.filter { entries[$0].item.map { wanted.contains($0.path) } == true })
    }

    /// Edit the name of `file` under its picture.
    package func rename(_ file: FilePath) {
        guard let i = entries.firstIndex(where: { $0.changeable == file }) else { return }
        nameEditor?.abandon()
        let picture = picture(i)
        nameEditor = NameEditor.begin(
            entries[i].name, in: NSRect(x: picture.midX - 60, y: picture.midY + Self.nameBelow - 13,
                                        width: 120, height: 19), of: self) { [weak self] name in
            self?.nameEditor = nil
            if let name { self?.owner?.desktopRename(file, to: name) }
        }
    }

    package override func keyDown(with event: NSEvent) {
        if event.charactersIgnoringModifiers == "\r", selection.count == 1,
           let file = selectedEntries.first?.changeable {
            rename(file)
            return
        }
        super.keyDown(with: event)
    }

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

    package override func mouseUp(with event: NSEvent) { press = nil }

    package func draggingSession(_ session: NSDraggingSession,
                                 sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        [.copy, .move, .generic]
    }

    // MARK: Dropped on

    private func drop(_ sender: any NSDraggingInfo) -> (index: Int?, files: [FilePath], action: DropAction?) {
        let files = DraggedFiles.of(sender)
        let at = index(at: convert(sender.draggingLocation, from: nil))
        let own = sender.draggingSource as AnyObject === self
        let onto = at.flatMap { i -> Int? in
            if case .volume = entries[i].target { return i }
            return entries[i].item?.kind.isBrowsable == true && !(own && selection.contains(i)) ? i : nil
        }
        let action = owner?.desktopDrop(files, onto: onto.map { entries[$0] },
                                      allowing: sender.draggingSourceOperationMask) ?? nil
        return (onto, files, action)
    }

    package override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        draggingUpdated(sender)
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
            owner?.desktopPlaced(moved)
            return true
        }
        let (index, files, action) = drop(sender)
        dropIndex = nil
        guard action != nil else { return false }
        let at = index == nil && files.count == 1 ? place(middle: convert(sender.draggingLocation, from: nil)) : nil
        return owner?.desktopAcceptDrop(files, onto: index.map { entries[$0] }, at: at,
                                  allowing: sender.draggingSourceOperationMask) ?? false
    }

    package static let icon: CGFloat = 48
    /// From the display's right to the first column's middle, and from its
    /// top to the first picture's.
    package static let right: CGFloat = 73
    package static let top: CGFloat = 59
    package static let pitch = NSSize(width: 100, height: 80)
    /// What is left clear at the bottom, where the Dock is.
    package static let bottomMargin: CGFloat = 80
    private static let nameSize: CGFloat = 12
    /// From the picture's middle to the name's baseline.
    private static let nameBelow: CGFloat = 37

    package override var isFlipped: Bool { true }
    package override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    package func show(_ entries: [Entry]) {
        guard entries != self.entries else { return }
        nameEditor?.abandon()
        nameEditor = nil
        let chosen = selection.map { self.entries[$0] }
        self.entries = entries
        arrangedSize = .zero
        selection = IndexSet(entries.indices.filter { i in chosen.contains { $0.isSame(as: entries[i]) } })
        needsDisplay = true
    }

    private var rows: Int {
        max(1, Int((bounds.height - Self.top - Self.bottomMargin) / Self.pitch.height) + 1)
    }

    /// The grid's place `slot`: down the right side, then leftward.
    private func slot(_ slot: Int) -> NSPoint {
        NSPoint(x: bounds.width - Self.right - CGFloat(slot / rows) * Self.pitch.width,
                y: Self.top + CGFloat(slot % rows) * Self.pitch.height)
    }

    /// Each icon where it was put, kept on the display; the rest in the
    /// grid's places in turn, passing over those with something put there.
    private func arrange() {
        guard arrangedSize != bounds.size || middles.count != entries.count else { return }
        arrangedSize = bounds.size
        let half = Self.icon / 2
        let put: [NSPoint?] = entries.map { entry in
            entry.place.map {
                NSPoint(x: min(max(bounds.width - CGFloat($0.x), half), max(bounds.width - half, half)),
                        y: min(max(CGFloat($0.y), half), max(bounds.height - half, half)))
            }
        }
        var taken: Set<Int> = []
        for case let middle? in put {
            let column = Int(((bounds.width - Self.right - middle.x) / Self.pitch.width).rounded())
            let row = Int(((middle.y - Self.top) / Self.pitch.height).rounded())
            if column >= 0, row >= 0, row < rows { taken.insert(column * rows + row) }
        }
        var next = 0
        middles = put.map { middle in
            if let middle { return middle }
            while taken.contains(next) { next += 1 }
            next += 1
            return slot(next - 1)
        }
    }

    /// Where entry `i`'s picture is.
    package func picture(_ i: Int) -> NSRect {
        arrange()
        // Past the entries: the grid's place for it.
        let middle = i < middles.count ? middles[i] : slot(i)
        return NSRect(x: middle.x - Self.icon / 2, y: middle.y - Self.icon / 2, width: Self.icon, height: Self.icon)
    }

    private func place(middle: NSPoint) -> IconPlace {
        IconPlace(x: Int((bounds.width - middle.x).rounded()), y: Int(middle.y.rounded()))
    }

    /// Where our own drag, let go here, would move its icons; nil when it
    /// isn't one that moves them about.
    private func rearrangement(_ sender: any NSDraggingInfo) -> [(FilePath, IconPlace)]? {
        guard sender.draggingSource as AnyObject === self, let from = dragFrom, let folder = owner?.desktopFolder,
              sender.draggingSourceOperationMask.contains(.move), drop(sender).index == nil else { return nil }
        let to = convert(sender.draggingLocation, from: nil)
        let moved: [(FilePath, IconPlace)] = selection.compactMap { i in
            guard i < entries.count, let file = entries[i].changeable, file.parent == folder else { return nil }
            let picture = picture(i)
            return (file, place(middle: NSPoint(x: picture.midX + to.x - from.x, y: picture.midY + to.y - from.y)))
        }
        return moved.isEmpty ? nil : moved
    }

    private func name(_ i: Int) -> ShapedRun {
        var text = entries[i].name
        var run = Shaper.shape(text, size: Self.nameSize, fonts: Appearance.fonts(.interface, bold: true))
        // Cut at the end until it fits its column.
        if run.width > Self.pitch.width - 4 {
            var characters = Array(text.prefix(40))
            repeat {
                characters.removeLast()
                text = String(characters) + "\u{2026}"
                run = Shaper.shape(text, size: Self.nameSize, fonts: Appearance.fonts(.interface, bold: true))
            } while run.width > Self.pitch.width - 4 && !characters.isEmpty
        }
        return run
    }

    private func nameRect(_ i: Int) -> NSRect {
        let picture = picture(i), width = name(i).width.rounded(.up) + 6
        return NSRect(x: (picture.midX - width / 2).rounded(), y: picture.midY + Self.nameBelow - 11,
                      width: width, height: 15)
    }

    package func index(at point: NSPoint) -> Int? {
        entries.indices.first { picture($0).contains(point) || nameRect($0).contains(point) }
    }

    private func image(_ name: String) -> NSImage? {
        if let made = images[name] { return made }
        let image = NSImage(themeIcon: name, size: NSSize(width: Self.icon, height: Self.icon))
        images[name] = image
        return image
    }

    package override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        drawFinderPart("wallpaper", in: bounds, flipped: true)
        for i in entries.indices {
            let picture = picture(i), chosen = selection.contains(i) || dropIndex == i
            if chosen {
                c.setFillColor(CGColor(gray: 0, alpha: 0.2))
                c.fill(picture.insetBy(dx: -4, dy: -4))
            }
            image(entries[i].icon)?._draw(upright: picture, flipped: true)
            if chosen {
                c.setFillColor(CGColor(srgbRed: 0.22, green: 0.46, blue: 0.84, alpha: 1))
                c.fill(nameRect(i))
            }
            // White with a shadow below, to be read on any picture.
            let run = name(i)
            let at = CGPoint(x: (picture.midX - run.width / 2).rounded(), y: picture.midY + Self.nameBelow)
            for (offset, gray, alpha) in [(CGFloat(1), CGFloat(0), CGFloat(0.65)), (0, 1, 1)] {
                c.saveGState()
                c.translateBy(x: at.x, y: at.y + offset)
                c.scaleBy(x: 1, y: -1)
                c.setFillColor(CGColor(gray: gray, alpha: alpha))
                c.draw(run, at: .zero)
                c.restoreGState()
            }
        }
    }

    package override func mouseDown(with event: NSEvent) {
        owner?.desktopPressed()
        _ = window?.makeFirstResponder(self)
        press = event.clickCount == 1 ? convert(event.locationInWindow, from: nil) : nil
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
            owner?.desktopOpen(selection.compactMap { $0 < entries.count ? entries[$0] : nil })
        }
    }
}
