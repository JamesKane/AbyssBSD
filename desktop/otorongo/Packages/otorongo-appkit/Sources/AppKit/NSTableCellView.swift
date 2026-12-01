// SPDX-License-Identifier: BSD-2-Clause
//
// NSTableCellView (PHASE4 S5.6), from Apple's public documentation: a cell
// of a view-based table, with a picture and a text field. The table gives it
// the data source's object value, and says when its row is drawn selected,
// which it passes to its text fields.

#if OTO_OBJC
@objc(NSTableCellView) @objcMembers
#endif
@MainActor
open class NSTableCellView: NSView {
    open var objectValue: Any?
    /// Held weakly here (Apple's are unowned): the view that shows them is
    /// theirs.
    open weak var textField: NSTextField?
    open weak var imageView: NSImageView?

    open var backgroundStyle: NSView.BackgroundStyle = .normal {
        didSet { if backgroundStyle != oldValue { _forward(backgroundStyle, to: self) } }
    }

    private func _forward(_ style: NSView.BackgroundStyle, to view: NSView) {
        for child in view.subviews {
            if let field = child as? NSTextField {
                field.textCell?._onEmphasis = style == .emphasized
                field.needsDisplay = true
            }
            _forward(style, to: child)
        }
        needsDisplay = true
    }

    open override var isFlipped: Bool { false }
}
