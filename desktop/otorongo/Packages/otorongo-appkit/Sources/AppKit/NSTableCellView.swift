// SPDX-License-Identifier: BSD-2-Clause
//
// NSTableCellView (PHASE4 S5.6), from Apple's public documentation: a cell
// of a view-based table, with a picture and a text field. The table gives it
// the data source's object value, and says when its row is drawn selected,
// which it passes on as a background style: to the cell of each control in
// it (a text cell shows white text on the selection unless it was given a
// colour of its own, as the page for `NSCell.backgroundStyle` has a table
// do), and to any cell view in it, which does the same in turn.
//
// Apple's table gives the value to any view that responds to it:
// `NSTableCellValueReceiving` is that, here (every `NSControl` and
// `NSTableCellView` is one). Apple's `rowSizeStyle` and
// `draggingImageComponents` are here too: the first is kept (the layout of a
// cell view is its own), the second is what a drag of the row is made from.

/// A view that takes the row's value from its table, as one that responds to
/// `setObjectValue:` does on a Mac. Not set when the data source has none
/// for the cell (a view the delegate filled keeps what it was given).
@MainActor
public protocol NSTableCellValueReceiving: AnyObject {
    var objectValue: Any? { get set }
}

extension NSControl: NSTableCellValueReceiving {}

#if OTO_OBJC
@objc(NSTableCellView) @objcMembers
#endif
@MainActor
open class NSTableCellView: NSView, NSTableCellValueReceiving {
    open var objectValue: Any?
    /// Held weakly here (Apple's are unowned): the view that shows them is
    /// theirs.
    open weak var textField: NSTextField?
    open weak var imageView: NSImageView?

    /// What the row behind it looks like; set by the table. Passed to every
    /// control's cell and cell view below.
    open var backgroundStyle: NSView.BackgroundStyle = .normal {
        didSet { if backgroundStyle != oldValue { _forward(backgroundStyle, to: self) } }
    }

    private func _forward(_ style: NSView.BackgroundStyle, to view: NSView) {
        for child in view.subviews { child._receive(backgroundStyle: style) }
        needsDisplay = true
    }

    /// How the table sizes its rows, which the cell view lays itself out by
    /// (its own layout is its subclass's: none here). Set by the table, to its
    /// effective style. Apple: never `.default`.
    open var rowSizeStyle: NSTableView.RowSizeStyle = .custom

    /// The pictures a drag of the row is made of: up to two (Apple's page), the
    /// image view's picture (key `.icon`) and the text field's text (`.label`),
    /// each where it stands in the cell view, which is the frame of the item.
    /// A subclass may give others.
    open var draggingImageComponents: [NSDraggingImageComponent] {
        var parts: [NSDraggingImageComponent] = []
        if let imageView, let image = imageView.image, !imageView._imageRect.isEmpty {
            let part = NSDraggingImageComponent(key: .icon)
            part.contents = image
            part.frame = imageView._imageRect.offsetBy(dx: imageView.frame.minX, dy: imageView.frame.minY)
            // The image view's rectangle is y down; a cell view is y up.
            part.frame.origin.y = imageView.frame.minY + (imageView.isFlipped
                ? imageView.bounds.height - imageView._imageRect.maxY : imageView._imageRect.minY)
            parts.append(part)
        }
        if let textField, let label = textField.textCell?._labelImage(size: textField.bounds.size) {
            let part = NSDraggingImageComponent(key: .label)
            part.contents = label
            part.frame = textField.frame
            parts.append(part)
        }
        return parts
    }

    open override var isFlipped: Bool { false }
}

extension NSView {
    /// Told what is behind it: a cell view or a control's cell takes it, and
    /// any other view passes it down.
    func _receive(backgroundStyle style: NSView.BackgroundStyle) {
        if let cellView = self as? NSTableCellView {
            cellView.backgroundStyle = style
            return
        }
        if let control = self as? NSControl, let cell = control.cell {
            // The cell marks its control when the style changes, and only
            // then: this is asked at every draw, which must not redraw.
            if cell.backgroundStyle != style { cell.backgroundStyle = style }
        }
        for child in subviews { child._receive(backgroundStyle: style) }
    }
}
