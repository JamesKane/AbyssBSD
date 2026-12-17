// SPDX-License-Identifier: BSD-2-Clause
//
// Show All: the panes in their four groups, as the reference `menu-1` shows
// them. Each group has a bold heading and a row of icons with captions, and a
// hairline under it but the last. Icons are 32 points square on cells 81 wide.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

/// One pane's icon and caption.
@MainActor
final class PaneIconView: NSView {
    let descriptor: PaneDescriptor
    var onSelect: (PaneDescriptor) -> Void = { _ in }
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { false }

    init(_ d: PaneDescriptor, frame: NSRect) {
        descriptor = d
        super.init(frame: frame)
        let image = NSImageView(frame: NSRect(x: (frame.width - 32) / 2, y: 0, width: 32, height: 32))
        image.image = d.iconName.flatMap { NSImage(themeIcon: $0, size: NSSize(width: 32, height: 32)) }
        image.imageScaling = .scaleNone
        addSubview(image)
        let caption = NSTextField(labelWithString: d.title)
        caption.font = NSFont.systemFont(ofSize: 11)
        caption.alignment = .center
        caption.frame = NSRect(x: 7.5, y: 31, width: 66, height: 28)
        addSubview(caption)
    }
    required init?(coder: NSCoder) { nil }

    override func mouseDown(with event: NSEvent) { onSelect(descriptor) }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

@MainActor
public final class ShowAllView: NSView {
    public static let groupPitch: CGFloat = 96
    public static let cellWidth: CGFloat = 81
    public let registry: PaneRegistry
    public var onSelect: (PaneDescriptor) -> Void = { _ in }
    public private(set) var icons: [String: NSView] = [:]
    public override var isFlipped: Bool { true }

    public init(registry: PaneRegistry, width: CGFloat = 595) {
        self.registry = registry
        let groups = PaneGroup.allCases.count
        super.init(frame: NSRect(x: 0, y: 0, width: width, height: CGFloat(groups) * Self.groupPitch + 12))
        for g in PaneGroup.allCases {
            let top = CGFloat(g.rawValue) * Self.groupPitch
            let heading = NSTextField(labelWithString: g.title)
            heading.font = NSFont.boldSystemFont(ofSize: 13)
            heading.frame = NSRect(x: 14, y: top + 6, width: 300, height: 16)
            addSubview(heading)
            for (i, d) in registry.panes(in: g).enumerated() {
                let cell = PaneIconView(d, frame: NSRect(x: 6 + CGFloat(i) * Self.cellWidth, y: top + 27,
                                                         width: Self.cellWidth, height: 66))
                cell.onSelect = { [weak self] in self?.onSelect($0) }
                addSubview(cell)
                icons[d.id] = cell
            }
        }
    }
    public required init?(coder: NSCoder) { nil }

    public override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        // A hairline closes each group but the last.
        c.setFillColor(NSColor(calibratedWhite: 179.0 / 255, alpha: 1).cgColor)
        for g in 0 ..< PaneGroup.allCases.count - 1 {
            c.fill(NSRect(x: 15, y: CGFloat(g) * Self.groupPitch + Self.groupPitch, width: 565, height: 1))
        }
    }
}
