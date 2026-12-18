// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock as drawn, and a click on it. The shelf, the separator and the
// running mark are the theme's parts, each checked against `empty`.

@_spi(Otorongo) import AppKit
import FinderCore
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

package final class DockView: NSView {
    package var tiles: [DockTile] = [] { didSet { if tiles != oldValue { needsDisplay = true } } }
    /// The Dock at rest.
    package var layout = DockLayout(applications: 0, others: 1, displayWidth: 1024) {
        didSet { if layout != oldValue { needsDisplay = true } }
    }
    /// Which edge of the display the Dock stands on. The shelf is laid out along it (`layout`) whichever it
    /// is; what is drawn and what the pointer does are mapped between the shelf's space and the view's.
    package var position = DockPosition.bottom {
        didSet {
            guard position != oldValue else { return }
            last = nil
            pointerX = nil
            needsDisplay = true
        }
    }
    /// The surface's length along the Dock's edge, and its depth from that edge, in points.
    private var alongExtent: CGFloat { position.isVertical ? bounds.height : bounds.width }
    private var acrossExtent: CGFloat { position.isVertical ? bounds.width : bounds.height }

    /// A rectangle of the shelf's space (already offset by `origin`) as the view has it.
    private func viewRect(_ r: CGRect) -> CGRect {
        position.viewRect(r, along: alongExtent, across: acrossExtent)
    }

    /// A point of the view as the shelf's space has it, along from the surface's start: take `origin` off the x.
    private func shelfPoint(_ p: CGPoint) -> CGPoint {
        position.shelfPoint(p, along: alongExtent, across: acrossExtent)
    }

    /// How far the Dock is slid off its edge by auto-hide: 0 in view, 1 out of sight.
    package var slide: CGFloat = 0 { didSet { if slide != oldValue { needsDisplay = true } } }
    /// Out of sight and staying so: only a strip at the edge takes the pointer.
    package var stripOnly = false

    /// The side a magnified tile grows to; nil with magnification off.
    package var largest: CGFloat? { didSet { if largest != oldValue { needsDisplay = true } } }
    /// Where the pointer is along the shelf at rest, while it is on the Dock.
    private var pointerX: CGFloat? { didSet { if pointerX != oldValue, largest != nil { magnificationChanged() } } }
    /// What the pointer takes, or the tiles, changed.
    package var onMagnify: (() -> Void)?

    private func magnificationChanged() {
        needsDisplay = true
        onMagnify?()
    }

    /// The shelf at rest within the view, centred as the compositor centres
    /// the surface.
    package var origin: CGFloat { CGFloat(Int(alongExtent) / 2 - Int(layout.width) / 2) }

    /// The Dock as it is shown: magnified under the pointer, and within the
    /// view.
    package var shown: DockLayout {
        guard let largest, let pointerX else { return layout }
        let asked = Magnification(at: pointerX, largest: largest, width: alongExtent, of: layout)
        // Worked out once for each place of the pointer: it is read several
        // times for one movement of it.
        if let last, last.asked == asked { return last.layout }
        let answer = layout.magnified(pointer: pointerX, largest: largest,
                                      within: -origin ... alongExtent - origin)
        last = (asked, answer)
        return answer
    }

    private struct Magnification: Equatable {
        let at, largest, width: CGFloat
        let of: DockLayout
    }
    private var last: (asked: Magnification, layout: DockLayout)?

    /// Tile `i` as shown, in the view's coordinates.
    package func frame(ofTile i: Int) -> CGRect { viewRect(shown.frames[i].offsetBy(dx: origin, dy: 0)) }

    /// What the surface takes the pointer in: the shelf at rest, and while
    /// magnified the shelf as spread and the room its tiles stand in.
    package var inputRect: CGRect {
        if stripOnly {
            // Out of sight: only a strip at the display's edge takes the pointer, so it can bring the Dock back.
            return viewRect(CGRect(x: 0, y: 0, width: alongExtent, height: DockAutoHide.triggerDepth))
        }
        guard largest != nil, pointerX != nil else {
            return viewRect(CGRect(x: origin, y: 0, width: layout.width, height: layout.height))
        }
        let m = shown
        let top = m.frames.map(\.maxY).max() ?? layout.height
        return viewRect(CGRect(x: origin + m.minX, y: 0, width: m.width, height: max(layout.height, top)))
    }
    package var onClick: ((DockTile) -> Void)?
    /// Files dropped on the Trash, by their paths.
    package var onThrownAway: (([FilePath]) -> Void)?
    /// The Trash holds something: its tile shows it.
    package var trashIsFull = false { didSet { if trashIsFull != oldValue { needsDisplay = true } } }
    /// A drag with files rests on the Trash.
    private var dropping = false { didSet { if dropping != oldValue { needsDisplay = true } } }

    /// The surface above the shelf, where a label shows.
    package static let labelRoom: CGFloat = 30
    /// The room beside a Dock at a side of the display, where a label shows: its name is beside the tile.
    package static let sideLabelRoom: CGFloat = 200
    /// The tile whose name shows: the one under the pointer.
    package private(set) var pointed: Int? { didSet { if pointed != oldValue { needsDisplay = true } } }
    /// The tile ⌘-Tab has come to.
    package var chosen: Int? { didSet { if chosen != oldValue { needsDisplay = true } } }
    /// A tile's menu is asked for, with where the tile is.
    package var onMenu: ((DockTile, NSRect) -> Void)?
    /// How long a button is held for the menu.
    package static let holdForMenu: TimeInterval = 0.5
    private var holding: Timer?
    /// The tile pressed, until the button comes up.
    private var pressed: Int?
    /// Where the button went down, and the tile being dragged to a new place with where its centre is now.
    private var pressedAt: CGFloat = 0
    private var dragged: (tile: Int, x: CGFloat)?
    /// How far the pointer goes before a press is a drag.
    package static let dragSlop: CGFloat = 6
    /// A kept application was dragged to the place of another: its identifier and the tile index it was let go on.
    package var onMove: ((String, Int) -> Void)?
    /// Applications being started, by the identifier of the tile, and when each began to bounce.
    private var bouncing: [String: Date] = [:]
    private var bounceTimer: Timer?
    /// How often a bouncing tile is drawn again.
    package static let bounceFrame = 1.0 / 30
    /// A line for each bounce begun and ended (the smoke run).
    package var onBounce: (String) -> Void = { _ in }
    /// Whether a tile hops while its application starts (Dock preferences: Animate opening applications).
    /// Off, the start and end are still said, and nothing moves.
    package var animatesLaunch = true

    package func startBouncing(_ identifier: String) {
        guard !identifier.isEmpty, bouncing[identifier] == nil else { return }
        bouncing[identifier] = Date()
        onBounce("bounce \(identifier)")
        guard bounceTimer == nil else { return }
        // `Timer(fire:interval:repeats:)` on the run loop, as the hold for a menu is (see below).
        let t = Timer(fire: Date(timeIntervalSinceNow: Self.bounceFrame), interval: Self.bounceFrame, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.bounceTick() }
        }
        RunLoop.current.add(t, forMode: .common)
        bounceTimer = t
    }

    package func stopBouncing(_ identifier: String) {
        guard bouncing.removeValue(forKey: identifier) != nil else { return }
        onBounce("bounce ends \(identifier)")
        needsDisplay = true
        if bouncing.isEmpty { bounceTimer?.invalidate(); bounceTimer = nil }
    }

    package var bouncingIdentifiers: Set<String> { Set(bouncing.keys) }

    private func bounceTick() {
        let now = Date()
        for (id, began) in bouncing where now.timeIntervalSince(began) >= DockBounce.giveUp { stopBouncing(id) }
        needsDisplay = true
    }
    /// Icons already read, by what names them.
    private var icons: [String: NSImage] = [:]
    /// Each icon drawn once at each size in pixels it is shown at: a theme's
    /// icon is a drawing, and 23 of them drawn afresh took 22 ms.
    private var bitmaps: [String: CGImage] = [:]
    /// Bitmaps made so far (tests).
    package private(set) var bitmapsMade = 0

    package override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    package override var acceptsFirstResponder: Bool { true }

    package override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        registerForDraggedTypes([.fileURL])
    }

    package required init?(coder: NSCoder) { nil }

    // MARK: Files dragged to the Trash

    private func files(_ info: any NSDraggingInfo) -> [FilePath] { DraggedFiles.of(info) }

    private func onTrash(_ info: any NSDraggingInfo) -> Bool {
        let p = shelfPoint(convert(info.draggingLocation, from: nil))
        guard let i = shown.tile(atX: p.x - origin, y: p.y), i < tiles.count else { return false }
        return tiles[i].kind == .trash
    }

    package override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        draggingUpdated(sender)
    }

    package override func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
        pointerCame(to: sender.draggingLocation)
        dropping = onTrash(sender) && !files(sender).isEmpty
        return dropping ? .move : []
    }

    package override func draggingExited(_ sender: (any NSDraggingInfo)?) {
        dropping = false
        pointerLeft()
    }

    package override func draggingEnded(_ sender: any NSDraggingInfo) { dropping = false }

    package override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        let thrown = onTrash(sender) ? files(sender) : []
        dropping = false
        guard !thrown.isEmpty else { return false }
        onThrownAway?(thrown)
        return true
    }

    private func follow(_ event: NSEvent) { pointerCame(to: event.locationInWindow) }

    /// The pointer is at `location` (the window's base coordinates).
    package func pointerCame(to location: NSPoint) {
        let p = shelfPoint(convert(location, from: nil))
        pointerX = p.x - origin
        pointed = shown.tile(atX: p.x - origin, y: p.y).flatMap { $0 < tiles.count ? $0 : nil }
    }

    package override func mouseMoved(with event: NSEvent) { follow(event) }

    package override func mouseDragged(with event: NSEvent) {
        follow(event)
        let x = shelfPoint(convert(event.locationInWindow, from: nil)).x - origin
        if dragged == nil, let i = pressed, i < tiles.count, tiles[i].kind == .application, tiles[i].isKept,
           tiles[i].identifier != finderIdentifier, abs(x - pressedAt) > Self.dragSlop {
            // A drag, not a click: no menu, and no click when it comes up.
            dragged = (i, x)
            holding?.invalidate(); holding = nil
        }
        if let d = dragged {
            dragged = (d.tile, x)
            needsDisplay = true
        }
    }

    /// The pointer left the Dock.
    package func pointerLeft() {
        pointerX = nil
        pointed = nil
    }

    /// The tile whose name is to show: the chosen one while switching.
    package var labelled: Int? { (chosen ?? pointed).flatMap { $0 < tiles.count ? $0 : nil } }

    private func tile(at event: NSEvent) -> Int? {
        let p = shelfPoint(convert(event.locationInWindow, from: nil))
        return shown.tile(atX: p.x - origin, y: p.y).flatMap { $0 < tiles.count ? $0 : nil }
    }

    package override func mouseDown(with event: NSEvent) {
        if event.modifierFlags.contains(.control) { return rightMouseDown(with: event) }
        pressed = tile(at: event)
        pressedAt = shelfPoint(convert(event.locationInWindow, from: nil)).x - origin
        needsDisplay = true
        holding?.invalidate()
        guard pressed != nil else { return }
        // `Timer(fire:interval:repeats:)`: on these toolchains the block
        // one with an interval fires at once.
        let timer = Timer(fire: Date(timeIntervalSinceNow: Self.holdForMenu), interval: 0, repeats: false) {
            [weak self] _ in MainActor.assumeIsolated { self?.held() }
        }
        RunLoop.current.add(timer, forMode: .common)
        holding = timer
    }

    /// The button has been down long enough: the menu, and no click.
    package func held() {
        holding?.invalidate()
        holding = nil
        guard let was = pressed else { return }
        pressed = nil
        needsDisplay = true
        showMenu(was)
    }

    package override func rightMouseDown(with event: NSEvent) {
        guard let i = tile(at: event) else { return }
        showMenu(i)
    }

    private func showMenu(_ i: Int) {
        guard i < tiles.count, i < layout.frames.count else { return }
        onMenu?(tiles[i], convert(frame(ofTile: i), to: nil))
    }

    package override func mouseUp(with event: NSEvent) {
        holding?.invalidate()
        holding = nil
        let was = pressed
        pressed = nil
        needsDisplay = true
        if let d = dragged {
            dragged = nil
            // Let go on a tile: the dragged one takes its place.
            if let over = tile(at: event), over != d.tile { onMove?(tiles[d.tile].identifier, over) }
            return
        }
        // Only a button that comes up on the tile it went down on.
        if let was, tile(at: event) == was { onClick?(tiles[was]) }
    }

    private func key(of tile: DockTile) -> String {
        // A minimised window shows its application's icon.
        tile.kind == .trash ? (trashIsFull || dropping ? "\u{1}trash full" : "\u{1}trash")
            : tile.icon.isEmpty ? tile.identifier : tile.icon
    }

    /// A file the icon names, else the theme's own icon for it.
    private func icon(of tile: DockTile) -> NSImage? {
        let side = NSSize(width: DockLayout.largestTile, height: DockLayout.largestTile)
        let key = key(of: tile)
        if let known = icons[key] { return known }
        // A full Trash is Tango's, there being no Dock picture of it in the
        // references to draw one by.
        let own = tile.kind == .trash ? (trashIsFull || dropping ? "icon.trash.full" : "dock.icon.trash")
            : tile.identifier == finderIdentifier ? "dock.icon.finder" : nil
        let image: NSImage? = own.map { NSImage(themeIcon: $0, size: side) }
            ?? (tile.icon.hasPrefix("/") ? Self.picture(at: tile.icon) : nil)
                ?? NSImage(themeIcon: "dock.icon.genericApp", size: side)
        icons[key] = image
        return image
    }

    /// The tile's icon as a bitmap `pixels` square.
    private func bitmap(of tile: DockTile, pixels: Int) -> CGImage? {
        let name = "\(pixels) \(key(of: tile))"
        if let known = bitmaps[name] { return known }
        guard pixels > 0, let image = icon(of: tile),
              let c = unsafe CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue) else { return nil }
        c.clear(CGRect(x: 0, y: 0, width: pixels, height: pixels))
        let previous = NSGraphicsContext.current
        NSGraphicsContext.current = NSGraphicsContext(cgContext: c, flipped: false)
        image.draw(in: NSRect(x: 0, y: 0, width: pixels, height: pixels), from: .zero, operation: .sourceOver,
                   fraction: 1)
        NSGraphicsContext.current = previous
        let made = c.makeImage()
        // Sizes go by as tiles shrink: what isn't shown any more goes too.
        if bitmaps.count >= 256 { bitmaps = [:] }
        bitmaps[name] = made
        bitmapsMade += 1
        return made
    }

    /// The largest icon file read: a port's icon is untrusted.
    package static let largestIconFile = 4 << 20

    private static func picture(at path: String) -> NSImage? {
        var info = stat()
        guard unsafe stat(path, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_size <= largestIconFile
        else { return nil }
        return NSImage(contentsOfFile: path)
    }

    package override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        if slide > 0 {
            // Slid off the edge it stands on: the whole drawing moves away from it.
            c.saveGState()
            let away = position.rise, depth = acrossExtent * slide
            c.translateBy(x: -away.dx * depth, y: -away.dy * depth)
        }
        defer { if slide > 0 { c.restoreGState() } }
        let m = shown, across = origin
        let (along, depth) = (alongExtent, acrossExtent)
        /// The shelf's parts are drawn in the shelf's space, turned to the edge the Dock stands on; the icons are not turned.
        func inShelfSpace(_ body: () -> Void) {
            c.saveGState()
            c.concatenate(position.transform(along: along, across: depth))
            body()
            c.restoreGState()
        }
        let shelf = CGRect(x: across + m.minX, y: 0, width: m.width, height: layout.height)
        inShelfSpace {
            try? Appearance.drawPart("dock.shelf", in: shelf, context: c)
            var separator = PartState()
            separator.parameters = ["x": Double(m.separatorX - m.minX)]
            try? Appearance.drawPart("dock.separator", state: separator, in: shelf, context: c)
        }
        let inset = (DockLayout.iconInset * layout.tile / DockLayout.largestTile).rounded()
        let now = Date()
        for (i, (tile, rest)) in zip(tiles, m.frames).enumerated() {
            let frame = rest.offsetBy(dx: across, dy: 0)
            if chosen == i { inShelfSpace { try? Appearance.drawPart("dock.chosen", in: frame, context: c) } }
            let grown = frame.width != layout.tile
            var box = frame.insetBy(dx: inset * frame.width / layout.tile, dy: inset * frame.width / layout.tile)
            if let d = dragged, d.tile == i { box = box.offsetBy(dx: d.x - frame.midX, dy: 6) }
            if animatesLaunch, let began = bouncing[tile.identifier] {
                box = box.offsetBy(dx: 0, dy: DockBounce.offset(after: now.timeIntervalSince(began)))
            }
            // The context says how many pixels a point is.
            // A tile that is growing takes the bitmap of the largest size,
            // scaled: one for every size on the way would be drawn each move.
            let side = grown ? (largest ?? box.width) - 2 * inset : box.width
            let pixels = Int((side * abs(c.ctm.a)).rounded())
            if let bitmap = bitmap(of: tile, pixels: pixels) {
                // A pressed tile's icon is dimmed. (No reference shows it.)
                c.saveGState()
                c.setAlpha(pressed == i ? 0.6 : 1)
                c.draw(bitmap, in: viewRect(box))
                c.restoreGState()
            }
            guard tile.isRunning else { continue }
            inShelfSpace { try? Appearance.drawPart("dock.running", in: m.mark(under: i).offsetBy(dx: across, dy: 0), context: c) }
        }
        // The large bitmaps are made before they are wanted: drawing them as
        // the pointer first arrived took 29 ms.
        if let largest {
            let side = largest - 2 * (DockLayout.iconInset * layout.tile / DockLayout.largestTile).rounded()
            for tile in tiles { _ = bitmap(of: tile, pixels: Int((side * abs(c.ctm.a)).rounded())) }
        }
        drawLabel(in: c)
    }

    /// Where the labelled tile's name goes: centred over it, within the
    /// surface. Composed from the `dock.label` part; no reference shows one
    /// (refcheck/dock-label.md).
    package static func labelRect(width text: CGFloat, over tile: CGRect, within width: CGFloat,
                                  shelfHeight: CGFloat) -> CGRect {
        // Above the shelf, or a tile that stands higher.
        let wide = min(width, (text + 16).rounded(.up))
        let x = min(max(0, (tile.midX - wide / 2).rounded()), width - wide)
        return CGRect(x: x, y: max(shelfHeight, tile.maxY) + 4, width: wide, height: 20)
    }

    private func drawLabel(in c: CGContext) {
        guard let i = labelled, i < layout.frames.count, acrossExtent > layout.height else { return }
        let run = Shaper.shape(tiles[i].name, size: 13, fonts: Appearance.fonts(.interface))
        let box: CGRect
        if position.isVertical {
            // Beside the tile, on the side away from the edge; the surface has room for it.
            let tile = frame(ofTile: i)
            let wide = min(Self.sideLabelRoom - 8, (run.width + 16).rounded(.up))
            let x = position == .left ? max(layout.height, tile.maxX) + 4 : min(bounds.width - layout.height, tile.minX) - 4 - wide
            box = CGRect(x: x, y: min(max(0, (tile.midY - 10).rounded()), bounds.height - 20), width: wide, height: 20)
        } else {
            box = Self.labelRect(width: run.width, over: frame(ofTile: i), within: bounds.width,
                                 shelfHeight: layout.height)
        }
        try? Appearance.drawPart("dock.label", in: box, context: c)
        c.saveGState()
        c.clip(to: box)
        c.setFillColor(CGColor(gray: 1, alpha: 1))
        c.draw(run, at: CGPoint(x: box.minX + 8, y: box.minY + 5))
        c.restoreGState()
    }
}
