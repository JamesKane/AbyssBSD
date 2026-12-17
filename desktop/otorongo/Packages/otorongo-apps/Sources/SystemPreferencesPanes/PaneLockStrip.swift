// SPDX-License-Identifier: BSD-2-Clause
//
// The padlock at the foot of a pane (`power-1`, `timedate-1`): a round lock
// and "Click the lock to prevent further changes." (open) or "...to make
// changes." (shut). A click asks the pane to toggle; authentication, when
// there is any, is the shell's. The lock's picture is drawn here (Otorongo's
// own, a silver disc and a padlock), not Apple's.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
final class PaneLockStrip: NSView {
    static let openText = "Click the lock to prevent further changes."
    static let shutText = "Click the lock to make changes."

    private let label = NSTextField(labelWithString: PaneLockStrip.openText)
    var onToggle: () -> Void = {}
    var isUnlocked = true {
        didSet {
            label.stringValue = isUnlocked ? Self.openText : Self.shutText
            needsDisplay = true
        }
    }
    var text: String { label.stringValue }

    override init(frame: NSRect) {
        super.init(frame: frame)
        label.font = NSFont.systemFont(ofSize: 13)
        addSubview(label)
        layoutLabel()
    }
    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    private func layoutLabel() { label.frame = NSRect(x: 33, y: 3, width: max(bounds.width - 33, 0), height: 17) }
    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        layoutLabel()
    }

    override func draw(_ dirtyRect: NSRect) {
        let disc = NSRect(x: 0, y: 2, width: 20, height: 20)
        NSColor(calibratedWhite: 0.93, alpha: 1).setFill()
        NSBezierPath(ovalIn: disc).fill()
        NSColor(calibratedWhite: 0.45, alpha: 1).setStroke()
        NSBezierPath(ovalIn: disc.insetBy(dx: 0.5, dy: 0.5)).stroke()
        // The shackle, lifted when open, and the body.
        NSColor(calibratedWhite: 0.25, alpha: 1).setStroke()
        let shackle = NSBezierPath()
        shackle.lineWidth = 1.5
        shackle.move(to: NSPoint(x: 7, y: 11))
        shackle.line(to: NSPoint(x: 7, y: isUnlocked ? 6 : 8))
        shackle.line(to: NSPoint(x: 13, y: isUnlocked ? 6 : 8))
        shackle.line(to: NSPoint(x: 13, y: 11))
        shackle.stroke()
        NSColor(calibratedWhite: 0.2, alpha: 1).setFill()
        NSRect(x: 5, y: 11, width: 10, height: 7).fill()
    }

    override func mouseDown(with event: NSEvent) {
        if convert(event.locationInWindow, from: nil).x < 24 { onToggle() }
    }
}
