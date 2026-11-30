// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock as drawn, and a click on it. The shelf, the separator and the
// running mark are the theme's parts, each checked against `empty`.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics

package final class DockView: NSView {
    package var tiles: [DockTile] = [] { didSet { if tiles != oldValue { needsDisplay = true } } }
    package var layout = DockLayout(applications: 0, others: 1, displayWidth: 1024) {
        didSet { if layout != oldValue { needsDisplay = true } }
    }
    package var onClick: ((DockTile) -> Void)?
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
        try? Appearance.drawPart("dock.shelf", in: bounds, context: c)
        var separator = PartState()
        separator.parameters = ["x": Double(layout.separatorX)]
        try? Appearance.drawPart("dock.separator", state: separator, in: bounds, context: c)
        let inset = (DockLayout.iconInset * layout.tile / DockLayout.largestTile).rounded()
        for (i, (tile, frame)) in zip(tiles, layout.frames).enumerated() {
            if chosen == i { try? Appearance.drawPart("dock.chosen", in: frame, context: c) }
            // A pressed tile's icon is dimmed. (No reference shows it.)
            icon(of: tile)?.draw(in: frame.insetBy(dx: inset, dy: inset), from: .zero, operation: .sourceOver,
                                 fraction: pressed == i ? 0.6 : 1)
            guard tile.isRunning else { continue }
            try? Appearance.drawPart("dock.running", in: layout.mark(under: i), context: c)
        }
    }
}
