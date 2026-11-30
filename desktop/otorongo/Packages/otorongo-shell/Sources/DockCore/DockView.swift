// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock as drawn, and a click on it. The shelf, the separator and the
// running mark are the theme's parts, each checked against `empty`.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

package final class DockView: NSView {
    package var tiles: [DockTile] = [] { didSet { if tiles != oldValue { needsDisplay = true } } }
    package var layout = DockLayout(applications: 0, others: 1, displayWidth: 1024) {
        didSet { if layout != oldValue { needsDisplay = true } }
    }
    package var onClick: ((DockTile) -> Void)?
    /// The surface above the shelf, where a label shows.
    package static let labelRoom: CGFloat = 30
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
    /// Icons already read, by what names them.
    private var icons: [String: NSImage] = [:]

    package override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    package override var acceptsFirstResponder: Bool { true }

    package override func mouseMoved(with event: NSEvent) { pointed = tile(at: event) }

    /// The pointer left the Dock.
    package func pointerLeft() { pointed = nil }

    /// The tile whose name is to show: the chosen one while switching.
    package var labelled: Int? { (chosen ?? pointed).flatMap { $0 < tiles.count ? $0 : nil } }

    private func tile(at event: NSEvent) -> Int? {
        let p = convert(event.locationInWindow, from: nil)
        return layout.tile(atX: p.x, y: p.y).flatMap { $0 < tiles.count ? $0 : nil }
    }

    package override func mouseDown(with event: NSEvent) {
        if event.modifierFlags.contains(.control) { return rightMouseDown(with: event) }
        pressed = tile(at: event)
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
        onMenu?(tiles[i], convert(layout.frames[i], to: nil))
    }

    package override func mouseUp(with event: NSEvent) {
        holding?.invalidate()
        holding = nil
        let was = pressed
        pressed = nil
        needsDisplay = true
        // Only a button that comes up on the tile it went down on.
        if let was, tile(at: event) == was { onClick?(tiles[was]) }
    }

    /// A file the icon names, else the theme's own icon for it.
    private func icon(of tile: DockTile) -> NSImage? {
        let side = NSSize(width: DockLayout.largestTile, height: DockLayout.largestTile)
        if tile.kind == .trash { return NSImage(themeIcon: "dock.icon.trash", size: side) }
        // A minimised window shows its application's icon.
        let key = tile.icon.isEmpty ? tile.identifier : tile.icon
        if let known = icons[key] { return known }
        let image = (tile.icon.hasPrefix("/") ? Self.picture(at: tile.icon) : nil)
            ?? NSImage(themeIcon: "dock.icon.genericApp", size: side)
        icons[key] = image
        return image
    }

    /// The largest icon file read: a port's icon is untrusted.
    package static let largestIconFile = 4 << 20

    private static func picture(at path: String) -> NSImage? {
        var info = stat()
        guard stat(path, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_size <= largestIconFile
        else { return nil }
        return NSImage(contentsOfFile: path)
    }

    package override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let shelf = CGRect(x: 0, y: 0, width: bounds.width, height: layout.height)
        try? Appearance.drawPart("dock.shelf", in: shelf, context: c)
        var separator = PartState()
        separator.parameters = ["x": Double(layout.separatorX)]
        try? Appearance.drawPart("dock.separator", state: separator, in: shelf, context: c)
        let inset = (DockLayout.iconInset * layout.tile / DockLayout.largestTile).rounded()
        for (i, (tile, frame)) in zip(tiles, layout.frames).enumerated() {
            if chosen == i { try? Appearance.drawPart("dock.chosen", in: frame, context: c) }
            // A pressed tile's icon is dimmed. (No reference shows it.)
            icon(of: tile)?.draw(in: frame.insetBy(dx: inset, dy: inset), from: .zero, operation: .sourceOver,
                                 fraction: pressed == i ? 0.6 : 1)
            guard tile.isRunning else { continue }
            try? Appearance.drawPart("dock.running", in: layout.mark(under: i), context: c)
        }
        drawLabel(in: c)
    }

    /// Where the labelled tile's name goes: centred over it, within the
    /// surface. Composed from the `dock.label` part; no reference shows one
    /// (refcheck/dock-label.md).
    package static func labelRect(width text: CGFloat, over tile: CGRect, within width: CGFloat,
                                  shelfHeight: CGFloat) -> CGRect {
        let wide = min(width, (text + 16).rounded(.up))
        let x = min(max(0, (tile.midX - wide / 2).rounded()), width - wide)
        return CGRect(x: x, y: shelfHeight + 4, width: wide, height: 20)
    }

    private func drawLabel(in c: CGContext) {
        guard let i = labelled, i < layout.frames.count, bounds.height > layout.height else { return }
        let run = Shaper.shape(tiles[i].name, size: 13, fonts: Appearance.fonts(.interface))
        let box = Self.labelRect(width: run.width, over: layout.frames[i], within: bounds.width,
                                 shelfHeight: layout.height)
        try? Appearance.drawPart("dock.label", in: box, context: c)
        c.saveGState()
        c.clip(to: box)
        c.setFillColor(CGColor(gray: 1, alpha: 1))
        c.draw(run, at: CGPoint(x: box.minX + 8, y: box.minY + 5))
        c.restoreGState()
    }
}
