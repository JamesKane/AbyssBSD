// SPDX-License-Identifier: BSD-2-Clause
//
// NSText: the base of NSTextView (PHASE5 T1). Cocoa's NSText holds the
// settings every text object shares; the text itself, the fonts and the
// editing live in NSTextView here.

@_exported public import OtoUndo

/// The text delegate: the editing session's begin, change and end.
public protocol NSTextDelegate: AnyObject {
    @MainActor func textShouldBeginEditing(_ textObject: NSText) -> Bool
    @MainActor func textShouldEndEditing(_ textObject: NSText) -> Bool
    @MainActor func textDidBeginEditing(_ notification: Notification)
    @MainActor func textDidEndEditing(_ notification: Notification)
    @MainActor func textDidChange(_ notification: Notification)
}

@MainActor extension NSTextDelegate {
    public func textShouldBeginEditing(_ textObject: NSText) -> Bool { true }
    public func textShouldEndEditing(_ textObject: NSText) -> Bool { true }
    public func textDidBeginEditing(_ notification: Notification) {}
    public func textDidEndEditing(_ notification: Notification) {}
    public func textDidChange(_ notification: Notification) {}
}

#if OTO_OBJC
@objc(NSText) @objcMembers
#endif
@MainActor
open class NSText: NSView {
    public static let didBeginEditingNotification = Notification.Name("NSTextDidBeginEditingNotification")
    public static let didChangeNotification = Notification.Name("NSTextDidChangeNotification")
    public static let didEndEditingNotification = Notification.Name("NSTextDidEndEditingNotification")

    open weak var delegate: (any NSTextDelegate)?
    open var isEditable = true
    open var isSelectable = true
    open var isRichText = false
    open var importsGraphics = false
    open var isFieldEditor = false
    open var usesFontPanel = true
    open var drawsBackground = true
    open var backgroundColor: NSColor = .textBackgroundColor
    open var isHorizontallyResizable = false
    open var isVerticallyResizable = false
    open var minSize = NSSize(width: 0, height: 0)
    open var maxSize = NSSize(width: 10_000_000, height: 10_000_000)

    /// Overridden by NSTextView, which has the text.
    open var string: String { get { "" } set {} }
    open var font: NSFont? { get { nil } set {} }
    open var textColor: NSColor? { get { nil } set {} }
    open var alignment: NSTextAlignment { get { .left } set {} }
    open var selectedRange: NSRange { get { NSRange(location: 0, length: 0) } set {} }

    open func sizeToFit() {}
    open func scrollRangeToVisible(_ range: NSRange) {}
}
