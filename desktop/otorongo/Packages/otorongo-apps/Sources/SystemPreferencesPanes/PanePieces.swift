// SPDX-License-Identifier: BSD-2-Clause
//
// Small builders the composed panes share (My Account, Accounts, Login Items,
// Sound, Network, Sharing, Software Update, Startup Disk): a push button, an
// editable field, a table in a scroll view, and a note of several lines. They
// make verified controls only. A pane that uses them puts its canvas's origin
// at zero, so that the rectangles read in the pane's own pixels.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

/// A view whose origin is at the top left, as the panes' rectangles are.
@MainActor
final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

@MainActor
enum PanePieces {
    /// A canvas whose rectangles are the pane's own pixels (top left is 0, 0).
    static func canvas(height: CGFloat) -> PaneCanvas {
        let c = PaneCanvas(height: height)
        c.origin = .zero
        return c
    }

    @discardableResult
    static func button(_ c: PaneCanvas, _ title: String, _ r: [CGFloat], target: AnyObject?, action: String) -> NSButton {
        let b = NSButton(title: title, target: target, action: Selector(action))
        return c.place(b, r)
    }

    @discardableResult
    static func field(_ c: PaneCanvas, _ text: String, _ r: [CGFloat], editable: Bool, secure: Bool = false) -> NSTextField {
        let f: NSTextField = secure ? NSSecureTextField(frame: .zero) : NSTextField(frame: .zero)
        f.stringValue = text
        f.isEditable = editable
        f.isSelectable = true
        f.isBezeled = true
        f.font = NSFont.systemFont(ofSize: 13)
        return c.place(f, r)
    }

    /// Lines of small text, one label each (a label does not wrap).
    @discardableResult
    static func note(_ c: PaneCanvas, _ lines: [String], x: CGFloat, y: CGFloat, width: CGFloat,
                     alignment: NSTextAlignment = .left) -> [NSTextField] {
        lines.enumerated().map { i, s in
            c.label(s, [x, y + CGFloat(i) * 15, width, 14], size: 11, alignment: alignment)
        }
    }

    /// Lines of small text in any view (a tab's content, for one), top left at (x, y).
    @discardableResult
    static func lines(in v: NSView, _ lines: [String], x: CGFloat, y: CGFloat, width: CGFloat,
                      size: CGFloat = 11, alignment: NSTextAlignment = .left) -> [NSTextField] {
        lines.enumerated().map { i, s in
            let t = NSTextField(labelWithString: s)
            t.font = NSFont.systemFont(ofSize: size)
            t.alignment = alignment
            t.frame = NSRect(x: x, y: y + CGFloat(i) * (size + 4), width: width, height: size + 3)
            v.addSubview(t)
            return t
        }
    }

    /// A table with the given columns (identifier, title, width) in a scroll view with a bezel.
    static func table(_ c: PaneCanvas, columns: [(String, String, CGFloat)], _ r: [CGFloat],
                      dataSource: NSTableViewDataSource, delegate: NSTableViewDelegate) -> NSTableView {
        let scroll = NSScrollView(frame: .zero)
        c.place(scroll, r)   // sized before it has a document, as the table's tiling needs
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        let t = NSTableView(frame: .zero)
        t.rowHeight = 18
        t.intercellSpacing = NSSize(width: 0, height: 0)
        t.allowsMultipleSelection = false
        t.dataSource = dataSource
        t.delegate = delegate
        for (id, title, w) in columns {
            let col = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(id))
            col.title = title
            col.width = w
            col.minWidth = 40
            let cell = NSTextFieldCell(textCell: "")
            cell.font = NSFont.systemFont(ofSize: 13)
            col.dataCell = cell
            col.isEditable = false
            t.addTableColumn(col)
        }
        scroll.documentView = t
        return t
    }

    /// A tab view with the given labels, each tab's view the size of the content.
    static func tabs(_ c: PaneCanvas, _ labels: [String], _ r: [CGFloat]) -> (NSTabView, [NSView]) {
        let tv = NSTabView(frame: .zero)
        c.place(tv, r)
        var views: [NSView] = []
        for l in labels {
            let item = NSTabViewItem(identifier: l)
            item.label = l
            let v = FlippedView(frame: .zero)
            item.view = v
            tv.addTabViewItem(item)
            views.append(v)
        }
        return (tv, views)
    }
}
