// SPDX-License-Identifier: BSD-2-Clause
//
// The bar as drawn, and the pointer on it (PHASE4 S2.5).

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

package final class MenuBarView: NSView {
    private let bar: MenuBar

    package init(bar: MenuBar, frame: NSRect) {
        self.bar = bar
        super.init(frame: frame)
    }

    package required init?(coder: NSCoder) { nil }

    /// The bar's window can't be key, so every press is a first one.
    package override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    package override var acceptsFirstResponder: Bool { true }

    package override func mouseDown(with event: NSEvent) { bar.tracker.pointerDown(at: event.locationInWindow) }
    package override func mouseDragged(with event: NSEvent) { bar.tracker.pointerMoved(to: event.locationInWindow) }
    package override func mouseMoved(with event: NSEvent) { bar.tracker.pointerMoved(to: event.locationInWindow) }

    package override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let height = MenuBarMetrics.height
        // The bar's own coordinates run up; it sits at the view's bottom,
        // which is the window's.
        try? Appearance.drawPart("menubar", in: CGRect(x: 0, y: 0, width: bounds.width, height: height), context: c)
        let black = Appearance.theme.color("menuBarText") ?? CGColor(gray: 0, alpha: 1)
        let white = Appearance.theme.color("menuTextOnHighlight") ?? CGColor(gray: 1, alpha: 1)
        for (i, item) in bar.items.enumerated() {
            let open = bar.tracker.openIndex == i
            if open { try? Appearance.drawPart("menubar.highlight", in: item.frame, context: c) }
            let color = open ? white : black
            if item.isSystem {
                let mark = MenuBarMetrics.markRect
                let slot = CGRect(x: item.frame.minX + mark.minX, y: height - mark.maxY, width: mark.width, height: mark.height)
                if let picture = Appearance.mark(points: slot.height) {
                    // The panther's head, as wide as it is tall, in the slot's middle.
                    let side = min(slot.width, slot.height)
                    c.draw(picture, in: CGRect(x: slot.midX - side / 2, y: slot.midY - side / 2, width: side, height: side))
                } else {
                    try? Appearance.drawPart("menubar.system", state: PartState(open ? .selected : []), in: slot, context: c)
                }
            } else if let picture = item.picture {
                // In its item's middle; no wider than it.
                c.saveGState()
                c.clip(to: item.frame)
                c.draw(open ? picture.highlighted : picture.image,
                       in: CGRect(x: item.frame.minX + ((item.frame.width - picture.size.width) / 2).rounded(.down),
                                  y: height - MenuBarMetrics.extraImageTop - picture.size.height,
                                  width: picture.size.width, height: picture.size.height))
                c.restoreGState()
            } else {
                let run = Shaper.shape(item.text, size: MenuBarMetrics.fontSize,
                                       fonts: Appearance.fonts(.chrome, bold: item.isBold))
                c.setFillColor(color)
                let padding = item.isExtra ? MenuBarMetrics.extraTextPadding : MenuBarMetrics.titlePadding
                // An extra's words stay within the width it asked for.
                c.saveGState()
                if item.isExtra { c.clip(to: item.frame) }
                c.draw(run, at: CGPoint(x: item.frame.minX + padding, y: height - MenuBarMetrics.baseline))
                c.restoreGState()
            }
        }
    }
}
