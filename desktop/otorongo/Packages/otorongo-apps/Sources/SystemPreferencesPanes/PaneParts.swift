// SPDX-License-Identifier: BSD-2-Clause
//
// What the tabbed panes (Screen Effects, Universal Access) share: a tab view
// whose pages are laid out in the reference's own pixels, a way for a scene to
// ask for a tab, and the Hot Corners picture of `screensaver-3`.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

/// A pane with tabs, so that a scene (`oto-prefsscene --scene id:N`) can show the Nth.
@MainActor
public protocol PaneTabSelecting: AnyObject {
    func selectTab(_ index: Int)
}

/// Where pages sit in a tab view: `NSTabView.contentRect` (5 px in, tabs and the band above).
@MainActor
func makeTabs(on canvas: PaneCanvas, frame r: [CGFloat], labels: [String]) -> (NSTabView, [PaneCanvas]) {
    let tv = NSTabView(frame: .zero)
    canvas.place(tv, r)
    var pages: [PaneCanvas] = []
    for label in labels {
        let item = NSTabViewItem(identifier: label)
        item.label = label
        let page = PaneCanvas(width: r[2] - 11, height: r[3] - 23 - 8 - 5)
        page.origin = NSPoint(x: r[0] + 5, y: r[1] + 23 + 8)
        item.view = page
        tv.addTabViewItem(item)
        pages.append(page)
    }
    tv.selectTabViewItem(at: 0)
    return (tv, pages)
}

/// One corner of the Hot Corners picture: empty, a check (start the effect here)
/// or a minus (never start it here). A click goes round the three.
@MainActor
final class CornerBox: NSView {
    var mode = 0 { didSet { needsDisplay = true } }
    var onChange: (Int) -> Void = { _ in }

    override var isFlipped: Bool { true }

    /// 14 by 13 with a shadow under it: a grey rim on the top and sides, a light
    /// gradient that darkens to the middle and whitens to the bottom (`screensaver-3`).
    private static let rows: [CGFloat] = [252, 244, 239, 237, 233, 229, 225, 231, 237, 246, 255, 255]

    private static let corner: [(CGFloat, CGFloat, CGFloat, CGFloat, CGFloat)] = [
        (0, 11, 148, 153, 159), (1, 11, 248, 248, 248), (0, 12, 84, 102, 123), (1, 12, 190, 192, 194),
        (0, 13, 60, 102, 152), (1, 13, 32, 54, 81), (2, 13, 18, 30, 45),
        (0, 14, 76, 130, 193), (1, 14, 69, 117, 174), (2, 14, 63, 107, 160),
    ]

    override func draw(_ dirtyRect: NSRect) {
        let w = bounds.width
        NSColor(calibratedWhite: 114 / 255, alpha: 1).setFill()
        NSRect(x: 1, y: 0, width: w - 2, height: 1).fill()
        NSColor(calibratedWhite: 161 / 255, alpha: 1).setFill()
        NSRect(x: 0, y: 1, width: 1, height: 12).fill()
        NSRect(x: w - 1, y: 1, width: 1, height: 12).fill()
        for (i, v) in Self.rows.enumerated() {
            NSColor(calibratedWhite: v / 255, alpha: 1).setFill()
            NSRect(x: 1, y: CGFloat(i + 1), width: w - 2, height: 1).fill()
        }
        NSColor(calibratedRed: 13 / 255, green: 22 / 255, blue: 32 / 255, alpha: 1).setFill()
        NSRect(x: 1, y: 13, width: w - 2, height: 1).fill()
        NSColor(calibratedRed: 59 / 255, green: 100 / 255, blue: 149 / 255, alpha: 1).setFill()
        NSRect(x: 1, y: 14, width: w - 2, height: 1).fill()
        // The bottom corners are round, their shadow following: (x, y, r, g, b), mirrored on the right.
        for (x, y, r, g, b) in Self.corner {
            NSColor(calibratedRed: r / 255, green: g / 255, blue: b / 255, alpha: 1).setFill()
            NSRect(x: x, y: y, width: 1, height: 1).fill()
            NSRect(x: w - 1 - x, y: y, width: 1, height: 1).fill()
        }
        NSColor.black.setStroke()
        let p = NSBezierPath()
        p.lineWidth = 1.5
        switch mode {
        case 1:
            p.move(to: NSPoint(x: 3, y: 6))
            p.line(to: NSPoint(x: 6, y: 10))
            p.line(to: NSPoint(x: 11, y: 3))
        case 2:
            p.move(to: NSPoint(x: 3, y: 6))
            p.line(to: NSPoint(x: 11, y: 6))
        default: return
        }
        p.stroke()
    }

    override func mouseDown(with event: NSEvent) {
        mode = (mode + 1) % 3
        onChange(mode)
    }
}

/// The blue desktop with its menu bar and the four corners.
@MainActor
final class HotCornersView: NSView {
    let boxes = (0..<4).map { _ in CornerBox(frame: NSRect(x: 0, y: 0, width: 14, height: 15)) }

    override init(frame: NSRect) {
        super.init(frame: frame)
        for b in boxes { addSubview(b) }
        let w = frame.width, h = frame.height
        boxes[0].frame.origin = NSPoint(x: 2, y: 0)
        boxes[1].frame.origin = NSPoint(x: w - 16, y: 0)
        boxes[2].frame.origin = NSPoint(x: 2, y: h - 16)
        boxes[3].frame.origin = NSPoint(x: w - 16, y: h - 16)
    }
    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    /// The picture is 289 by 217 with a one-pixel shadow outside each side.
    override func draw(_ dirtyRect: NSRect) {
        let w = bounds.width, h = bounds.height
        NSColor(calibratedRed: 178 / 255, green: 186 / 255, blue: 195 / 255, alpha: 1).setFill()
        NSRect(x: 0, y: 0, width: 1, height: h).fill()
        NSRect(x: w - 1, y: 0, width: 1, height: h).fill()
        NSColor(calibratedRed: 13 / 255, green: 22 / 255, blue: 33 / 255, alpha: 1).setFill()
        NSRect(x: 1, y: 0, width: w - 2, height: h).fill()
        NSColor.black.setFill()
        NSRect(x: 1, y: 0, width: w - 2, height: 1).fill()
        NSRect(x: 1, y: h - 1, width: w - 2, height: 1).fill()
        NSRect(x: 1, y: 8, width: w - 2, height: 1).fill()
        NSColor.white.setFill()
        NSRect(x: 2, y: 1, width: w - 4, height: 7).fill()
        NSColor(calibratedRed: 81 / 255, green: 137 / 255, blue: 204 / 255, alpha: 1).setFill()
        NSRect(x: 2, y: 9, width: w - 4, height: h - 10).fill()
    }
}

/// The tall square-cornered push button of Universal Access (`accessibility-1`):
/// a grey rim, a white line under the top edge and a light gradient. The theme
/// has no part for it (a bezel taller than 23 px is not a pill), so it is drawn
/// here, from what the reference shows.
@MainActor
final class BevelButton: NSButton {
    override var isFlipped: Bool { true }

    convenience init(title: String, font: NSFont, target: AnyObject?, action: Selector?) {
        self.init(frame: .zero)
        self.title = title
        self.font = font
        isBordered = false
        self.target = target
        self.action = action
    }

    override func draw(_ dirtyRect: NSRect) {
        let pressed = cell?.isHighlighted ?? false
        let b = bounds
        if !isEnabled {
            // Disabled: a pale rim round the desktop's own pinstripes, a veil within.
            NSColor(calibratedWhite: 185 / 255, alpha: 1).setFill()
            NSRect(x: 0, y: 0, width: b.width, height: 1).fill()
            NSRect(x: 0, y: b.height - 1, width: b.width, height: 1).fill()
            NSRect(x: 0, y: 1, width: 1, height: b.height - 2).fill()
            NSRect(x: b.width - 1, y: 1, width: 1, height: b.height - 2).fill()
            NSColor(calibratedWhite: 1, alpha: 0.2).setFill()
            b.insetBy(dx: 1, dy: 1).fill()
            NSColor(calibratedWhite: 0, alpha: 0.05).setFill()
            NSRect(x: 1, y: 1, width: 1, height: b.height - 2).fill()
            NSRect(x: b.width - 2, y: 1, width: 1, height: b.height - 2).fill()
            NSColor(calibratedWhite: 0, alpha: 0.02).setFill()
            NSRect(x: 2, y: 1, width: 1, height: b.height - 2).fill()
            NSRect(x: b.width - 3, y: 1, width: 1, height: b.height - 2).fill()
            super.draw(dirtyRect)
            return
        }
        NSColor(calibratedWhite: 130 / 255, alpha: 1).setFill()
        b.fill()
        let inner = b.insetBy(dx: 1, dy: 1)
        let rows = Int(inner.height)
        for i in 0..<rows {
            let t = rows > 1 ? CGFloat(i) / CGFloat(rows - 1) : 0
            var v: CGFloat = i == 0 ? 252 : 225 + 24 * t
            if pressed { v -= 40 }
            NSColor(calibratedWhite: v / 255, alpha: 1).setFill()
            NSRect(x: inner.minX, y: inner.minY + CGFloat(i), width: inner.width, height: 1).fill()
        }
        NSColor(calibratedWhite: pressed ? 0.7 : 0.84, alpha: 1).setFill()
        NSRect(x: inner.minX, y: inner.minY + 1, width: 1, height: inner.height - 1).fill()
        NSRect(x: inner.maxX - 1, y: inner.minY + 1, width: 1, height: inner.height - 1).fill()
        super.draw(dirtyRect)   // the title, as a button without a bezel draws it
    }
}
