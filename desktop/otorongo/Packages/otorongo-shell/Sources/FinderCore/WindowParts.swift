// SPDX-License-Identifier: BSD-2-Clause
//
// The pieces of a browser window that are the Finder's own: the round Back
// and Forward buttons, the view switch's pictures, and the status bar.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance

/// Draw a theme part over a view's bounds, the part's y running down.
@MainActor
func drawFinderPart(_ name: String, state: PartState = PartState(), in rect: NSRect, flipped: Bool) {
    guard let c = NSGraphicsContext.current?.cgContext else { return }
    c.saveGState()
    defer { c.restoreGState() }
    if flipped {
        c.translateBy(x: 0, y: rect.minY + rect.maxY)
        c.scaleBy(x: 1, y: -1)
    }
    try? Appearance.drawPart(name, state: state, in: rect, context: c)
}

/// Back, or Forward: a round button (filemanager-2).
@MainActor
package final class NavigationButton: NSControl {
    private let part: String
    private var pressed = false { didSet { if pressed != oldValue { needsDisplay = true } } }

    package init(forward: Bool, target: AnyObject, action: Selector) {
        part = forward ? "finder.forward" : "finder.back"
        super.init(frame: NSRect(x: 0, y: 0, width: 23, height: 24))
        self.target = target
        self.action = action
    }

    package required init?(coder: NSCoder) { nil }

    package override func draw(_ dirtyRect: NSRect) {
        var state: DrawState = []
        if !isEnabled { state.insert(.disabled) }
        if pressed { state.insert(.pressed) }
        drawFinderPart(part, state: PartState(state), in: bounds, flipped: true)
    }

    private func isOver(_ event: NSEvent) -> Bool { bounds.contains(convert(event.locationInWindow, from: nil)) }

    package override func mouseDown(with event: NSEvent) { pressed = isEnabled }
    package override func mouseDragged(with event: NSEvent) { pressed = isEnabled && isOver(event) }
    package override func mouseUp(with event: NSEvent) {
        let sends = pressed && isOver(event)
        pressed = false
        if sends { _ = sendAction(action, to: target) }
    }
}

/// The three views' pictures for the switch: a grid, lines, columns. (The
/// column view's segment is enabled now: PHASE5 T2 ends D13.)
@MainActor
package enum ViewGlyphs {
    package static var images: [NSImage] { [grid, lines, columns] }

    private static func picture(_ draw: (CGContext) -> Void) -> NSImage {
        let image = NSImage(size: NSSize(width: 13, height: 11))
        image.lockFocus()
        if let c = NSGraphicsContext.current?.cgContext {
            c.setFillColor(CGColor(gray: 0.13, alpha: 1))
            draw(c)
        }
        image.unlockFocus()
        return image
    }

    private static var grid: NSImage {
        picture { c in
            for x in [1.0, 7.0] { for y in [1.0, 6.0] { c.fill(CGRect(x: x, y: y, width: 5, height: 4)) } }
        }
    }

    private static var lines: NSImage {
        picture { c in
            for y in [1.0, 5.0, 9.0] { c.fill(CGRect(x: 1, y: y, width: 11, height: 1.5)) }
        }
    }

    private static var columns: NSImage {
        picture { c in
            c.fill(CGRect(x: 0, y: 1, width: 13, height: 9))
            c.setFillColor(CGColor(gray: 0.92, alpha: 1))
            for x in [1.0, 5.0, 9.0] { c.fill(CGRect(x: x, y: 2, width: 3, height: 7)) }
        }
    }
}

/// The 20-point bar under the toolbar, with its line (filemanager-2).
@MainActor
package final class StatusBar: NSView {
    package var text = "" { didSet { if text != oldValue { needsDisplay = true } } }
    package static let height: CGFloat = 20

    package override var isFlipped: Bool { true }

    package override func draw(_ dirtyRect: NSRect) {
        drawFinderPart("finder.status", state: PartState(label: text), in: bounds, flipped: true)
    }
}
