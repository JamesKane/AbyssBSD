// SPDX-License-Identifier: BSD-2-Clause
//
// NSTextView (PHASE5 T1): a view that edits styled text. It owns (or is
// given) the text network Cocoa has: an NSTextStorage, an NSLayoutManager and
// an NSTextContainer. It does the selection, the keys, the mouse, the
// clipboard, undo, find and drawing; the layout is the layout manager's.
//
// Deviations (docs/PHASE5.md §10): plain text goes on the clipboard (RTF
// waits for TextEdit); one container; the find panel is Phase 5's panels
// (the find actions work on the find pasteboard).

@_spi(Otorongo) internal import Appearance

/// The text view's delegate. Every method has a default.
public protocol NSTextViewDelegate: NSTextDelegate {
    @MainActor func textView(_ textView: NSTextView, shouldChangeTextIn affectedCharRange: NSRange, replacementString: String?) -> Bool
    @MainActor func textView(_ textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool
    @MainActor func textView(_ textView: NSTextView, willChangeSelectionFromCharacterRange oldSelectedCharRange: NSRange,
                             toCharacterRange newSelectedCharRange: NSRange) -> NSRange
    @MainActor func textViewDidChangeSelection(_ notification: Notification)
}

@MainActor extension NSTextViewDelegate {
    public func textView(_ textView: NSTextView, shouldChangeTextIn affectedCharRange: NSRange, replacementString: String?) -> Bool { true }
    public func textView(_ textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool { false }
    public func textView(_ textView: NSTextView, willChangeSelectionFromCharacterRange oldSelectedCharRange: NSRange,
                         toCharacterRange newSelectedCharRange: NSRange) -> NSRange { newSelectedCharRange }
    public func textViewDidChangeSelection(_ notification: Notification) {}
}

/// Cocoa's tags for the find menu items (`NSFindPanelAction`).
public enum NSFindPanelAction: Int, Sendable {
    case showFindPanel = 1, next, previous, replaceAll, replace, replaceAndFind, setFindString, replaceAllInSelection, selectAll
}

/// How a mouse selection grows.
public enum NSSelectionGranularity: Int, Sendable { case selectByCharacter, selectByWord, selectByParagraph }

#if OTO_OBJC
@objc(NSTextView) @objcMembers
#endif
enum _TextInputLimits { static let maxBytes = 4000 }

@Responder
@MainActor
open class NSTextView: NSText, NSMenuItemValidation, NSServicesMenuRequestor {
    public static let didChangeSelectionNotification = Notification.Name("NSTextViewDidChangeSelectionNotification")

    // MARK: The text network

    open private(set) var textStorage: NSTextStorage?
    open private(set) var layoutManager: NSLayoutManager?
    open private(set) var textContainer: NSTextContainer?

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        let storage = NSTextStorage()
        let lm = NSLayoutManager()
        let tc = NSTextContainer(size: NSSize(width: frameRect.width, height: NSTextContainer.unboundedSize))
        tc.widthTracksTextView = true
        lm.addTextContainer(tc)
        storage.addLayoutManager(lm)
        adopt(storage: storage, layoutManager: lm, container: tc)
        isVerticallyResizable = true
        minSize = frameRect.size
        autoresizingMask = []
    }

    /// A text view on a container that is already part of a network.
    public init(frame frameRect: NSRect, textContainer container: NSTextContainer?) {
        super.init(frame: frameRect)
        if let c = container, let lm = c.layoutManager {
            adopt(storage: lm.textStorage, layoutManager: lm, container: c)
        }
        minSize = frameRect.size
    }

    private func adopt(storage: NSTextStorage?, layoutManager lm: NSLayoutManager, container: NSTextContainer) {
        textStorage = storage; layoutManager = lm; textContainer = container
        container.textView = self
        typingAttributes = [.font: NSFont.userFont(ofSize: 12) ?? NSFont.systemFont(ofSize: 12), .foregroundColor: NSColor.textColor]
        updateSize()
    }

    open override var isFlipped: Bool { true }

    /// A field editor draws inside its field: the field is redrawn with it.
    open override var needsDisplay: Bool {
        get { super.needsDisplay }
        set { super.needsDisplay = newValue; if newValue { fieldOwner?.needsDisplay = true } }
    }

    // MARK: Settings

    open var allowsUndo = false
    open var insertionPointColor: NSColor = .black
    open var selectedTextAttributes: [NSAttributedString.Key: Any] = [:]
    open var textContainerInset = NSSize(width: 0, height: 0) { didSet { updateSize(); needsDisplay = true } }
    open var textContainerOrigin: NSPoint { NSPoint(x: textContainerInset.width, y: textContainerInset.height) }
    open var typingAttributes: [NSAttributedString.Key: Any] = [:]
    open var smartInsertDeleteEnabled = false
    open var isAutomaticQuoteSubstitutionEnabled = false
    /// The selection's style when the text is plain: the whole text takes the font.
    open override var isRichText: Bool { didSet { if !isRichText { conformToPlainText() } } }
    open var allowsDocumentBackgroundColorChange = false
    /// A field editor, or any single-line use: Return, Tab and Backtab end editing.
    open override var isFieldEditor: Bool { didSet { needsDisplay = true } }
    /// Set by the field that borrows the view as its editor.
    weak var fieldOwner: NSTextField?

    open override var acceptsFirstResponder: Bool { isSelectable }

    open override var isEditable: Bool {
        didSet {
            if isEditable, isFirstResponder { startBlinking() } else if !isEditable { stopBlinking() }
            needsDisplay = true
        }
    }

    // MARK: The text

    open override var string: String {
        get { textStorage?.string ?? "" }
        set {
            guard let s = textStorage else { return }
            resetTyping()
            let old = _selection
            s.replaceCharacters(in: NSRange(location: 0, length: s.length), with: NSAttributedString(string: newValue, attributes: typingAttributes))
            undoManager?.removeAllActions(withTarget: self)
            _selection = clamp(old)
            anchor = _selection.location
            afterSelectionChange(scroll: false)
        }
    }

    open var attributedString: NSAttributedString { textStorage.map { $0.attributedSubstring(from: NSRange(location: 0, length: $0.length)) } ?? NSAttributedString(string: "") }

    /// Replace the whole text with styled text (not undoable, like `string`).
    open func setAttributedString(_ attributed: NSAttributedString) {
        guard let s = textStorage else { return }
        resetTyping()
        s.replaceCharacters(in: NSRange(location: 0, length: s.length), with: attributed)
        undoManager?.removeAllActions(withTarget: self)
        _selection = clamp(_selection)
        anchor = _selection.location
        afterSelectionChange(scroll: false)
    }

    open override var font: NSFont? {
        get {
            if let s = textStorage, s.length > 0 { return unsafe s.attribute(.font, at: 0, effectiveRange: nil) as? NSFont }
            return typingAttributes[.font] as? NSFont
        }
        set { if let f = newValue { setFont(f, range: NSRange(location: 0, length: textStorage?.length ?? 0)); typingAttributes[.font] = f } }
    }

    open override var textColor: NSColor? {
        get {
            if let s = textStorage, s.length > 0 { return unsafe s.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor }
            return typingAttributes[.foregroundColor] as? NSColor
        }
        set { if let c = newValue { setTextColor(c, range: NSRange(location: 0, length: textStorage?.length ?? 0)); typingAttributes[.foregroundColor] = c } }
    }

    open override var alignment: NSTextAlignment {
        get { ((unsafe textStorage?.attribute(.paragraphStyle, at: 0, effectiveRange: nil)) as? NSParagraphStyle)?.alignment ?? .left }
        set { setAlignment(newValue, range: NSRange(location: 0, length: textStorage?.length ?? 0)) }
    }

    open func setFont(_ font: NSFont, range: NSRange) {
        guard let s = textStorage else { return }
        let r = clamp(range)
        s.addAttribute(.font, value: font, range: r)
        needsDisplay = true
    }

    open func setTextColor(_ color: NSColor?, range: NSRange) {
        guard let s = textStorage else { return }
        let r = clamp(range)
        if let c = color { s.addAttribute(.foregroundColor, value: c, range: r) } else { s.removeAttribute(.foregroundColor, range: r) }
        needsDisplay = true
    }

    open func setAlignment(_ alignment: NSTextAlignment, range: NSRange) {
        guard let s = textStorage else { return }
        let whole = (s.string as NSString).paragraphRange(for: clamp(range))
        var at = whole.location
        while at < NSMaxRange(whole) {
            var eff = NSRange()
            let base = (unsafe s.attribute(.paragraphStyle, at: at, effectiveRange: &eff) as? NSParagraphStyle)
            let style = (base?.mutableCopy() as? NSMutableParagraphStyle) ?? NSMutableParagraphStyle()
            style.alignment = alignment
            let end = min(NSMaxRange(whole), NSMaxRange(eff))
            s.addAttribute(.paragraphStyle, value: style, range: NSRange(location: at, length: end - at))
            at = max(end, at + 1)
        }
        var d = typingAttributes
        let ts = (d[.paragraphStyle] as? NSParagraphStyle)?.mutableCopy() as? NSMutableParagraphStyle ?? NSMutableParagraphStyle()
        ts.alignment = alignment; d[.paragraphStyle] = ts
        typingAttributes = d
        needsDisplay = true
    }

    private func conformToPlainText() {
        guard let s = textStorage, s.length > 0 else { return }
        var attrs = typingAttributes
        if let f = font { attrs[.font] = f }
        s.setAttributes(attrs, range: NSRange(location: 0, length: s.length))
    }

    func clamp(_ r: NSRange) -> NSRange {
        let n = textStorage?.length ?? 0
        let loc = min(max(0, r.location == NSNotFound ? n : r.location), n)
        return NSRange(location: loc, length: min(max(0, r.length), n - loc))
    }

    // MARK: Selection

    private var _selection = NSRange(location: 0, length: 0)
    /// The fixed end of the selection while it is grown with Shift or the mouse.
    private var anchor = 0
    private var desiredX: CGFloat?
    open var selectionGranularity = NSSelectionGranularity.selectByCharacter

    open override var selectedRange: NSRange {
        get { _selection }
        set { setSelectedRange(newValue) }
    }

    open func setSelectedRange(_ range: NSRange) {
        guard isSelectable || !isEditable else { return }
        resetTyping()
        applySelection(range, keepAnchor: false, scroll: false)
    }

    /// Move the selection and tell the delegate; `head` is the end that moves.
    private func applySelection(_ range: NSRange, keepAnchor: Bool, scroll: Bool, keepDesiredX: Bool = false) {
        var new = clamp(range)
        if let d = delegate as? any NSTextViewDelegate {
            new = clamp(d.textView(self, willChangeSelectionFromCharacterRange: _selection, toCharacterRange: new))
        }
        let changed = new != _selection
        _selection = new
        if !keepAnchor { anchor = new.location }
        if !keepDesiredX { desiredX = nil }
        afterSelectionChange(scroll: scroll, notify: changed)
    }

    private func afterSelectionChange(scroll: Bool, notify: Bool = true) {
        defer { inputChanged() }
        refreshTypingAttributes()
        caretVisible = true
        needsDisplay = true
        if scroll { scrollRangeToVisible(_selection) }
        updateRulerMarkers()
        if notify {
            let n = Notification(name: Self.didChangeSelectionNotification, object: self)
            (delegate as? any NSTextViewDelegate)?.textViewDidChangeSelection(n)
            NotificationCenter.default.post(n)
        }
    }

    /// New text takes the style of the character before the caret (the first, at the start).
    private func refreshTypingAttributes() {
        guard let s = textStorage, s.length > 0, !typingFrozen else { return }
        let i = _selection.length == 0 ? max(0, _selection.location - 1) : _selection.location
        let a = unsafe s.attributes(at: min(i, s.length - 1), effectiveRange: nil)
        var t = typingAttributes
        for k in [NSAttributedString.Key.font, .foregroundColor, .paragraphStyle, .underlineStyle, .strikethroughStyle, .backgroundColor, .link, .kern, .baselineOffset] {
            if let v = a[k] { t[k] = v } else if k != .font && k != .foregroundColor { t.removeValue(forKey: k) }
        }
        if let m = markedRange, NSLocationInRange(max(0, _selection.location - 1), m) { t.removeValue(forKey: .underlineStyle) }
        typingAttributes = t
    }
    private var typingFrozen = false

    open override func scrollRangeToVisible(_ range: NSRange) {
        guard let lm = layoutManager, textContainer != nil else { return }
        let r = clamp(range)
        let o = textContainerOrigin
        var rect: NSRect
        if r.length == 0 {
            let p = lm.insertionPoint(forCharacterIndex: r.location)
            rect = NSRect(x: p.x - 1, y: p.line.minY, width: 3, height: p.line.height)
        } else if let tc = textContainer {
            rect = lm.boundingRect(forGlyphRange: r, in: tc)
        } else { return }
        rect = rect.offsetBy(dx: o.x, dy: o.y)
        scrollToVisible(rect.insetBy(dx: -2, dy: 0))
    }

    @IBAction open func selectAll(_ sender: Any?) {
        resetTyping()
        applySelection(NSRange(location: 0, length: textStorage?.length ?? 0), keepAnchor: false, scroll: false)
        anchor = 0
    }

    // MARK: Sizing

    private var inSizeUpdate = false

    open override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        if !inSizeUpdate { updateSize() }
    }

    func setNeedsDisplayForLayoutChange() {
        needsDisplay = true
        updateSize()
    }

    /// An edit made to the storage by someone else: keep the selection in the text.
    func _storageEdited(range: NSRange, delta: Int) {
        if !selfEditing {
            var s = _selection
            if range.location <= s.location - (delta < 0 ? 0 : 0) {
                if NSMaxRange(range) - max(delta, 0) <= s.location { s.location = max(range.location, s.location + delta) }
            }
            _selection = clamp(s)
            anchor = min(anchor, textStorage?.length ?? 0)
            resetTyping()
        }
    }

    /// Fit the frame to the text, within `minSize` and `maxSize`, and keep the
    /// container as wide as the view when it follows it.
    func updateSize() {
        guard !inSizeUpdate, let lm = layoutManager, let tc = textContainer else { return }
        inSizeUpdate = true
        defer { inSizeUpdate = false }
        let inset = textContainerInset
        if tc.widthTracksTextView {
            let w = max(0, frame.width - 2 * inset.width)
            if tc.size.width != w { tc.size = NSSize(width: w, height: tc.size.height) }
        }
        if tc.heightTracksTextView {
            let h = max(0, frame.height - 2 * inset.height)
            if tc.size.height != h { tc.size = NSSize(width: tc.size.width, height: h) }
        }
        let used = lm.usedRect(for: tc)
        var size = frame.size
        if isVerticallyResizable {
            let want = ceil(used.maxY) + 2 * inset.height
            size.height = min(max(want, minSize.height, _enclosingClipView?.bounds.height ?? 0), max(maxSize.height, minSize.height))
        }
        if isHorizontallyResizable {
            let want = ceil(used.maxX + tc.lineFragmentPadding) + 2 * inset.width
            size.width = min(max(want, minSize.width, _enclosingClipView?.bounds.width ?? 0), max(maxSize.width, minSize.width))
        }
        if size != frame.size { setFrameSize(size) }
    }

    open override func sizeToFit() { updateSize() }

    open override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil { stopBlinking() }
        updateSize()
    }

    // MARK: Changing the text

    private var selfEditing = false
    /// The edit session has begun (the first change since becoming first responder).
    private var began = false

    open func shouldChangeText(in affectedCharRange: NSRange, replacementString: String?) -> Bool {
        guard isEditable else { return false }
        if let d = delegate as? any NSTextViewDelegate, !d.textView(self, shouldChangeTextIn: affectedCharRange, replacementString: replacementString) { return false }
        if !began {
            if let d = delegate, !d.textShouldBeginEditing(self) { return false }
        }
        return true
    }

    open func didChangeText() {
        defer { inputChanged() }
        let post = {
            if !self.began {
                self.began = true
                let n = Notification(name: NSText.didBeginEditingNotification, object: self)
                self.delegate?.textDidBeginEditing(n)
                NotificationCenter.default.post(n)
            }
            let n = Notification(name: NSText.didChangeNotification, object: self)
            self.delegate?.textDidChange(n)
            NotificationCenter.default.post(n)
        }
        post()
        fieldOwner?.textViewDidChange(self)
    }

    /// The one way text changes: `range` becomes `attributed`, the caret
    /// goes after it (or `selecting`), the change is undoable, and the delegate hears.
    @discardableResult
    func replace(_ range: NSRange, with attributed: NSAttributedString, selecting: NSRange? = nil, actionName: String? = nil,
                 typing: Bool = false, undoable: Bool = true) -> Bool {
        guard let s = textStorage else { return false }
        let r = clamp(range)
        guard shouldChangeText(in: r, replacementString: attributed.string) else { return false }
        let oldSelection = _selection
        let old = s.attributedSubstring(from: r)
        let newLength = attributed.length
        selfEditing = true
        s.beginEditing()
        s.replaceCharacters(in: r, with: attributed)
        s.endEditing()
        selfEditing = false
        let after = NSRange(location: r.location + newLength, length: 0)

        if undoable, let um = undoManager, allowsUndo {
            let registered = registerUndo(um, range: NSRange(location: r.location, length: newLength), old: old, selection: oldSelection,
                                          typing: typing, inserted: newLength, removed: r.length)
            if registered, let n = actionName, !um.isUndoing, !um.isRedoing { um.setActionName(n) }
        } else { resetTyping() }

        typingFrozen = typing
        _selection = selecting.map(clamp) ?? after
        anchor = _selection.location
        desiredX = nil
        afterSelectionChange(scroll: true)
        typingFrozen = false
        didChangeText()
        return true
    }

    // Typing coalescing: typed characters one after another are one undo.
    private final class Run { var range: NSRange; init(_ r: NSRange) { range = r } }
    private var typingRun: Run?
    func resetTyping() { typingRun = nil }

    private func registerUndo(_ um: UndoManager, range: NSRange, old: NSAttributedString, selection: NSRange, typing: Bool,
                              inserted: Int, removed: Int) -> Bool {
        if typing, removed == 0, !um.isUndoing, !um.isRedoing, let run = typingRun, um.canUndo, NSMaxRange(run.range) == range.location {
            run.range.length += inserted
            return false
        }
        if typing, removed == 0, !um.isUndoing, !um.isRedoing {
            let run = Run(range)
            typingRun = run
            um.registerUndo(withTarget: self) { tv in tv.undoRun(run) }
            return true
        }
        resetTyping()
        um.registerUndo(withTarget: self) { tv in tv.undoReplace(range, with: old, selection: selection) }
        return true
    }

    private func undoRun(_ run: Run) {
        let old = NSAttributedString(string: "")
        let range = run.range
        let sel = NSRange(location: range.location, length: 0)
        typingRun = nil
        undoReplace(range, with: old, selection: sel)
    }

    private func undoReplace(_ range: NSRange, with old: NSAttributedString, selection: NSRange) {
        replace(range, with: old, selecting: selection.length > 0 || true ? selectionAfterUndo(old, range, selection) : nil)
    }

    /// After an undo the restored text is selected when it replaced a selection.
    private func selectionAfterUndo(_ old: NSAttributedString, _ range: NSRange, _ selection: NSRange) -> NSRange {
        selection.length > 0 ? NSRange(location: range.location, length: old.length) : NSRange(location: range.location + old.length, length: 0)
    }

    /// Cocoa's `insertText(_:replacementRange:)`: a `String` or an `NSAttributedString`.
    open func insertText(_ string: Any, replacementRange: NSRange) {
        let attributed: NSAttributedString
        if let a = string as? NSAttributedString { attributed = a }
        else if var t = string as? String {
            if isFieldEditor { t = t.replacingOccurrences(of: "\r\n", with: " ").replacingOccurrences(of: "\n", with: " ").replacingOccurrences(of: "\r", with: " ") }
            attributed = NSAttributedString(string: t, attributes: typingAttributes)
        }
        else { return }
        var range = replacementRange.location == NSNotFound ? _selection : replacementRange
        let wasMarked = markedRange
        if let m = wasMarked {
            // What was being composed is replaced, not undone: it was never in the undo history.
            markedRange = nil
            replace(clamp(m), with: NSAttributedString(string: ""), undoable: false)
            if replacementRange.location == NSNotFound { range = NSRange(location: min(m.location, textStorage?.length ?? 0), length: 0) }
        }
        range = clamp(range)
        let simpleTyping = wasMarked == nil && replacementRange.location == NSNotFound && range.length == 0 && !attributed.string.contains("\n")
        replace(range, with: attributed, actionName: "Typing", typing: simpleTyping)
    }

    open func insertText(_ string: Any) { insertText(string, replacementRange: NSRange(location: NSNotFound, length: 0)) }

    // MARK: Marked text (input methods)

    open private(set) var markedRange: NSRange?
    open var hasMarkedText: Bool { markedRange != nil }

    /// Show text being composed (underlined) in place of the marked text or the selection.
    open func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        let text = (string as? NSAttributedString)?.string ?? (string as? String) ?? ""
        var range: NSRange
        if let m = markedRange, replacementRange.location == NSNotFound { range = m }
        else if replacementRange.location != NSNotFound { range = replacementRange }
        else {
            // Composing over a selection takes the selected text away first (undoably).
            if _selection.length > 0 { replace(_selection, with: NSAttributedString(string: ""), actionName: "Delete") }
            range = NSRange(location: _selection.location, length: 0)
        }
        range = clamp(range)
        var attrs = typingAttributes
        attrs[.underlineStyle] = NSUnderlineStyle.single.rawValue
        let attributed = NSAttributedString(string: text, attributes: attrs)
        let inner = NSRange(location: range.location + min(max(0, selectedRange.location), attributed.length),
                            length: min(max(0, selectedRange.length), attributed.length))
        let was = markedRange
        if replace(range, with: attributed, selecting: inner, undoable: false) {
            markedRange = text.isEmpty ? nil : NSRange(location: range.location, length: attributed.length)
        } else { markedRange = was }
    }

    open func unmarkText() {
        guard let m = markedRange, let s = textStorage else { return }
        markedRange = nil
        let r = clamp(m)
        s.removeAttribute(.underlineStyle, range: r)
        needsDisplay = true
    }

    /// The input method asks to delete text around the caret (UTF-8 bytes in the wire, characters here).
    open func deleteSurrounding(before: Int, after: Int) {
        let r = _selection
        let start = max(0, r.location - before)
        let end = min(textStorage?.length ?? 0, NSMaxRange(r) + after)
        replace(NSRange(location: start, length: end - start), with: NSAttributedString(string: ""), actionName: "Delete")
    }

    /// Where the input method puts its candidate window: the caret's rectangle, in view coordinates.
    open func firstRect(forCharacterRange range: NSRange) -> NSRect {
        guard let lm = layoutManager else { return .zero }
        let p = lm.insertionPoint(forCharacterIndex: clamp(range).location)
        let o = textContainerOrigin
        return NSRect(x: p.x + o.x, y: p.line.minY + o.y, width: 1, height: p.line.height)
    }

    // MARK: Input methods (text-input v3)

    /// Whether the window is telling an input method about this view (or its field).
    override var _textInputClient: NSTextView? { self }

    private func inputChanged() {
        let w = fieldOwner?.window ?? window
        if w?.firstResponder?._textInputClient === self { w?._syncTextInput() }
    }

    /// What to tell an input method: up to 4000 bytes of text around the caret.
    func _textInputRequest(in window: NSWindow) -> _TextInputRequest {
        let s = textStorage?.string ?? ""
        let ns = s as NSString
        let sel = _selection
        var lo = max(0, sel.location - 1000), hi = min(ns.length, NSMaxRange(sel) + 1000)
        if lo > 0 { lo = ns.rangeOfComposedCharacterSequence(at: lo).location }
        if hi < ns.length { hi = NSMaxRange(ns.rangeOfComposedCharacterSequence(at: hi)) }
        var text = ns.substring(with: NSRange(location: lo, length: hi - lo))
        while text.utf8.count > _TextInputLimits.maxBytes, hi > NSMaxRange(sel) { hi -= 1; text = ns.substring(with: NSRange(location: lo, length: max(0, hi - lo))) }
        func bytes(_ loc: Int) -> Int {
            let i = String.Index(utf16Offset: max(0, min(loc - lo, text.utf16.count)), in: text)
            return text.utf8.distance(from: text.utf8.startIndex, to: i)
        }
        let h = head, t = h == sel.location ? NSMaxRange(sel) : sel.location
        let rect: NSRect
        if let f = fieldOwner { rect = f.convert(f.bounds, to: nil) }
        else if let c = caretRect() { rect = convert(c, to: nil) } else { rect = .zero }
        let purpose: _TextInputRequest.Purpose = (layoutManager?.secure ?? false) ? .password : (isFieldEditor ? .normal : .multiline)
        return _TextInputRequest(surrounding: text, cursor: bytes(h), anchor: bytes(t), cursorRect: rect, purpose: purpose)
    }

    /// Apply what an input method asked for, in the protocol's order.
    func _applyTextInput(_ b: _TextInputBatch) {
        guard isEditable else { return }
        if let m = markedRange {
            markedRange = nil
            replace(clamp(m), with: NSAttributedString(string: ""), undoable: false)
        }
        if b.isCurrent, b.deleteBefore > 0 || b.deleteAfter > 0 { _deleteSurrounding(utf8Before: b.deleteBefore, after: b.deleteAfter) }
        if let c = b.commit, !c.isEmpty { insertText(c) }
        if let p = b.preedit, !p.isEmpty {
            func u16(_ byte: Int) -> Int {
                let u8 = p.utf8
                let i = u8.index(u8.startIndex, offsetBy: max(0, min(byte, u8.count)))
                return i.utf16Offset(in: p)
            }
            let sel = b.cursorBegin < 0 ? NSRange(location: p.utf16.count, length: 0)
                : NSRange(location: u16(b.cursorBegin), length: max(0, u16(b.cursorEnd) - u16(b.cursorBegin)))
            setMarkedText(p, selectedRange: sel, replacementRange: NSRange(location: NSNotFound, length: 0))
        }
    }

    /// Delete around the caret by UTF-8 bytes (the protocol's measure).
    func _deleteSurrounding(utf8Before before: Int, after: Int) {
        let s = string
        let u8 = s.utf8
        let caret = u8.distance(from: u8.startIndex, to: String.Index(utf16Offset: min(head, s.utf16.count), in: s))
        let lo = u8.index(u8.startIndex, offsetBy: max(0, caret - before))
        let hi = u8.index(u8.startIndex, offsetBy: min(u8.count, caret + after))
        let a = lo.utf16Offset(in: s), z = hi.utf16Offset(in: s)
        if z > a { replace(NSRange(location: a, length: z - a), with: NSAttributedString(string: ""), actionName: "Delete") }
    }

    // MARK: Fonts

    /// The font manager asks the first responder to convert the fonts of the selection.
    @IBAction open func changeFont(_ sender: Any?) {
        let fm = (sender as? NSFontManager) ?? NSFontManager.shared()
        guard isEditable, let s = textStorage else { return }
        let base = font ?? NSFont.systemFont(ofSize: 12)
        if _selection.length == 0 {
            typingAttributes[.font] = fm.convert((typingAttributes[.font] as? NSFont) ?? base)
            return
        }
        let range = _selection
        let piece = NSMutableAttributedString(attributedString: s.attributedSubstring(from: range))
        var at = 0
        while at < piece.length {
            var eff = NSRange()
            let f = (unsafe piece.attribute(.font, at: at, effectiveRange: &eff) as? NSFont) ?? base
            piece.addAttribute(.font, value: fm.convert(f), range: eff)
            at = max(NSMaxRange(eff), at + 1)
        }
        replace(range, with: piece, selecting: range, actionName: "Set Font")
        typingAttributes[.font] = fm.convert((typingAttributes[.font] as? NSFont) ?? base)
    }

    // MARK: The ruler (PHASE5 T4)

    /// Whether the ruler above the text is showing.
    open var isRulerVisible: Bool { enclosingScrollView?.rulersVisible ?? false }

    /// Format ▸ Show Ruler: makes the scroll view's ruler the first time, then shows and hides it.
    @IBAction open func toggleRuler(_ sender: Any?) {
        guard let scroll = enclosingScrollView else { return }
        if scroll.horizontalRulerView == nil {
            let r = NSRulerView(scrollView: scroll, orientation: .horizontal)
            r.clientView = self
            scroll.horizontalRulerView = r
        }
        scroll.horizontalRulerView?.clientView = self
        scroll.hasHorizontalRuler = true
        scroll.rulersVisible.toggle()
        updateRulerMarkers()
    }

    /// The markers for the paragraph the selection starts in: its indents and tab stops.
    func updateRulerMarkers() {
        guard let ruler = enclosingScrollView?.horizontalRulerView, enclosingScrollView?.rulersVisible == true,
              let s = textStorage, let tc = textContainer else { return }
        let at = min(_selection.location, max(0, s.length - 1))
        let style = s.length > 0 ? (unsafe s.attribute(.paragraphStyle, at: at, effectiveRange: nil)) as? NSParagraphStyle : nil
        let st = style ?? (typingAttributes[.paragraphStyle] as? NSParagraphStyle) ?? NSParagraphStyle.default
        var markers: [NSRulerMarker] = []
        func add(_ x: CGFloat, _ shape: NSRulerMarker.Shape) { markers.append(NSRulerMarker(rulerView: ruler, markerLocation: x, shape: shape)) }
        add(st.firstLineHeadIndent, .firstLineIndent)
        if st.headIndent != st.firstLineHeadIndent { add(st.headIndent, .leftIndent) }
        for t in st.tabStops {
            add(t.location, t.tabStopType == .rightTabStopType ? .rightTab : t.tabStopType == .centerTabStopType ? .centerTab
                : t.tabStopType == .decimalTabStopType ? .decimalTab : .leftTab)
        }
        ruler.setMarkers(markers)
        let width = tc.size.width - 2 * tc.lineFragmentPadding
        ruler.rightIndentLocation = st.tailIndent > 0 ? st.tailIndent : width + st.tailIndent
    }

    // MARK: Format menu actions (PHASE5 T4)

    /// Changes the attributes of what is selected, run by run, as one undoable
    /// edit; with no selection, the typing attributes change instead.
    /// `paragraphs` widens the range to whole paragraphs, for paragraph styles.
    func modifyAttributes(named actionName: String, paragraphs: Bool = false,
                          _ change: (inout [NSAttributedString.Key: Any]) -> Void) {
        guard isEditable, let s = textStorage else { return }
        var range = _selection
        if paragraphs { range = (s.string as NSString).paragraphRange(for: range) }
        if range.length == 0 {
            var t = typingAttributes
            change(&t)
            typingAttributes = t
            if !paragraphs { return }
            // An empty paragraph: nothing to change in the text yet.
            return
        }
        let piece = NSTextStorage(attributedString: s.attributedSubstring(from: range))
        var at = 0
        while at < piece.length {
            var eff = NSRange()
            var a = unsafe piece.attributes(at: at, effectiveRange: &eff)
            change(&a)
            piece.setAttributes(a, range: eff)
            at = max(NSMaxRange(eff), at + 1)
        }
        let keep = _selection
        replace(range, with: piece, selecting: keep, actionName: actionName)
        var t = typingAttributes
        change(&t)
        typingAttributes = t
    }

    private func align(_ a: NSTextAlignment) {
        modifyAttributes(named: "Alignment", paragraphs: true) { attrs in
            let style = (attrs[.paragraphStyle] as? NSParagraphStyle)?.mutableCopy() as? NSMutableParagraphStyle ?? NSMutableParagraphStyle()
            style.alignment = a
            attrs[.paragraphStyle] = style
        }
    }
    @IBAction open func alignLeft(_ sender: Any?) { align(.left) }
    @IBAction open func alignCenter(_ sender: Any?) { align(.center) }
    @IBAction open func alignRight(_ sender: Any?) { align(.right) }
    @IBAction open func alignJustified(_ sender: Any?) { align(.justified) }

    // MARK: Writing direction

    private func setBase(_ d: NSWritingDirection) {
        modifyAttributes(named: "Writing Direction", paragraphs: true) { attrs in
            let style = (attrs[.paragraphStyle] as? NSParagraphStyle)?.mutableCopy() as? NSMutableParagraphStyle ?? NSMutableParagraphStyle()
            style.baseWritingDirection = d
            attrs[.paragraphStyle] = style
        }
    }
    /// The paragraphs the selection touches: natural (the first strong letter decides), left to right, right to left.
    @IBAction open func makeBaseWritingDirectionNatural(_ sender: Any?) { setBase(.natural) }
    @IBAction open func makeBaseWritingDirectionLeftToRight(_ sender: Any?) { setBase(.leftToRight) }
    @IBAction open func makeBaseWritingDirectionRightToLeft(_ sender: Any?) { setBase(.rightToLeft) }

    private func setText(_ value: Int?) {
        modifyAttributes(named: "Writing Direction") { attrs in
            if let value { attrs[.writingDirection] = value } else { attrs.removeValue(forKey: .writingDirection) }
        }
    }
    /// The selected characters: no embedding or override (natural), a left-to-right embedding, a right-to-left one.
    @IBAction open func makeTextWritingDirectionNatural(_ sender: Any?) { setText(nil) }
    @IBAction open func makeTextWritingDirectionLeftToRight(_ sender: Any?) { setText(0) }
    @IBAction open func makeTextWritingDirectionRightToLeft(_ sender: Any?) { setText(1) }

    /// The base direction all the paragraphs the selection touches share, or nil when they differ.
    private func commonBaseDirection() -> NSWritingDirection? {
        guard let s = textStorage, s.length > 0 else {
            return (typingAttributes[.paragraphStyle] as? NSParagraphStyle)?.baseWritingDirection ?? .natural
        }
        let range = (s.string as NSString).paragraphRange(for: _selection)
        var at = min(range.location, s.length - 1), found: NSWritingDirection?
        repeat {
            var eff = NSRange()
            let d = (unsafe s.attribute(.paragraphStyle, at: at, effectiveRange: &eff) as? NSParagraphStyle)?.baseWritingDirection ?? .natural
            if let f = found, f != d { return nil }
            found = d
            at = max(NSMaxRange(eff), at + 1)
        } while at < NSMaxRange(range) && at < s.length
        return found
    }

    private static func directionNumber(_ v: Any?) -> Int {
        guard let v else { return -1 }
        return v as? Int ?? (v as? Double).map(Int.init) ?? (v as? NSNumber)?.intValue ?? -1
    }

    /// The writing-direction number (`.writingDirection`) all of the selection, or the typing attributes, have; -1 for none.
    private func commonTextDirection() -> Int? {
        guard let s = textStorage, _selection.length > 0 else { return Self.directionNumber(typingAttributes[.writingDirection]) }
        var at = _selection.location, found: Int?
        while at < NSMaxRange(_selection) {
            var eff = NSRange()
            let v = Self.directionNumber(unsafe s.attribute(.writingDirection, at: at, effectiveRange: &eff))
            if let f = found, f != v { return nil }
            found = v
            at = max(NSMaxRange(eff), at + 1)
        }
        return found
    }

    /// Underlines what is selected, or takes the underline off if all of it has one.
    @IBAction open func underline(_ sender: Any?) {
        guard let s = textStorage else { return }
        var all = _selection.length > 0
        if _selection.length > 0 {
            var at = _selection.location
            while at < NSMaxRange(_selection) {
                var eff = NSRange()
                let u = (unsafe s.attribute(.underlineStyle, at: at, effectiveRange: &eff) as? Int) ?? 0
                if u == 0 { all = false; break }
                at = max(NSMaxRange(eff), at + 1)
            }
        } else {
            all = ((typingAttributes[.underlineStyle] as? Int) ?? 0) != 0
        }
        modifyAttributes(named: "Underline") { attrs in
            if all { attrs.removeValue(forKey: .underlineStyle) } else { attrs[.underlineStyle] = NSUnderlineStyle.single.rawValue }
        }
    }

    /// The colour panel's colour becomes the text colour of the selection.
    @IBAction open func changeColor(_ sender: Any?) {
        guard let c = (sender as? NSColorPanel)?.color else { return }
        modifyAttributes(named: "Set Color") { $0[.foregroundColor] = c }
    }

    // MARK: Undo

    /// A field editor is not in a view tree: its field's chain is its own.
    open override var undoManager: UndoManager? { fieldOwner?.undoManager ?? super.undoManager }

    @IBAction open func undo(_ sender: Any?) { resetTyping(); undoManager?.undo() }
    @IBAction open func redo(_ sender: Any?) { resetTyping(); undoManager?.redo() }

    // MARK: Words and characters (UTF-16)

    private func units() -> [UInt16] { Array((textStorage?.string ?? "").utf16) }

    private enum Class { case word, space, newline, other }
    private func classOf(_ u: UInt16) -> Class {
        if u == 0x0A || u == 0x0D || u == 0x2028 || u == 0x2029 { return .newline }
        guard let sc = Unicode.Scalar(u) else { return .word }
        if sc.properties.isWhitespace { return .space }
        if sc.properties.isAlphabetic || sc.properties.numericType != nil || u == 0x5F || u >= 0x80 && !sc.properties.isWhitespace && sc.properties.generalCategory != .otherPunctuation { return .word }
        return .other
    }

    /// The word, run of spaces, or punctuation at `index` (UAX #29 lite).
    func wordRange(at index: Int) -> NSRange {
        let u = units()
        guard !u.isEmpty else { return NSRange(location: 0, length: 0) }
        var i = min(index, u.count - 1)
        if index >= u.count { i = u.count - 1 }
        let c = classOf(u[i])
        if c == .newline { return NSRange(location: i, length: 1) }
        var a = i, b = i + 1
        while a > 0, classOf(u[a - 1]) == c { a -= 1 }
        while b < u.count, classOf(u[b]) == c { b += 1 }
        return NSRange(location: a, length: b - a)
    }

    private func wordEnd(from i: Int) -> Int {
        let u = units(); var j = i
        while j < u.count, classOf(u[j]) != .word { if classOf(u[j]) == .newline && j > i { return j }; j += 1 }
        while j < u.count, classOf(u[j]) == .word { j += 1 }
        return j
    }
    private func wordStart(from i: Int) -> Int {
        let u = units(); var j = i
        while j > 0, classOf(u[j - 1]) != .word { if classOf(u[j - 1]) == .newline && j < i { return j }; j -= 1 }
        while j > 0, classOf(u[j - 1]) == .word { j -= 1 }
        return j
    }

    private func charLeft(_ i: Int) -> Int {
        guard i > 0, let s = textStorage?.string else { return 0 }
        return (s as NSString).rangeOfComposedCharacterSequence(at: i - 1).location
    }
    private func charRight(_ i: Int) -> Int {
        guard let s = textStorage?.string, i < (s as NSString).length else { return textStorage?.length ?? 0 }
        return NSMaxRange((s as NSString).rangeOfComposedCharacterSequence(at: i))
    }

    private func lineStart(_ i: Int) -> Int { layoutManager?.lineRange(containing: i).location ?? 0 }
    private func lineEnd(_ i: Int) -> Int {
        guard let lm = layoutManager, let s = textStorage else { return 0 }
        let r = lm.lineRange(containing: i)
        let end = NSMaxRange(r)
        guard end > r.location, end <= s.length else { return end }
        let last = (s.string as NSString).character(at: end - 1)
        return (last == 0x0A || last == 0x0D || last == 0x20) ? end - 1 : end
    }

    // MARK: Moving (the head is the end that moves; the anchor stays when extending)

    private var head: Int { _selection.location == anchor ? NSMaxRange(_selection) : _selection.location }

    private func move(to index: Int, extend: Bool, keepX: Bool = false) {
        resetTyping()
        let i = min(max(0, index), textStorage?.length ?? 0)
        if extend {
            let a = min(anchor, i), b = max(anchor, i)
            applySelection(NSRange(location: a, length: b - a), keepAnchor: true, scroll: true, keepDesiredX: keepX)
        } else {
            applySelection(NSRange(location: i, length: 0), keepAnchor: false, scroll: true, keepDesiredX: keepX)
        }
    }

    private func moveHorizontally(left: Bool, extend: Bool, by unit: Int) {
        // 0: character, 1: word, 2: line (logical start or end), 3: the line's left or right end on the screen
        if !extend, _selection.length > 0, unit == 0 {
            // A selection with right-to-left text collapses to the end the screen's Left or Right says.
            if let v = layoutManager?.visualCollapse(of: _selection, left: left) { move(to: v, extend: false); return }
            move(to: left ? _selection.location : NSMaxRange(_selection), extend: false); return
        }
        let h = extend ? head : (left ? _selection.location : NSMaxRange(_selection))
        if unit == 1, let lm = layoutManager {
            // On a line with right-to-left text a word is the next one on the screen in that direction.
            let u = units()
            switch lm.visualWordMove(from: h, left: left, isWord: { $0 < u.count && classOf(u[$0]) == .word }) {
            case .to(let i): move(to: i, extend: extend); return
            case .pastEnd(let forward, let at): move(to: forward ? at : charLeft(at), extend: extend); return
            case .logical: break
            }
        }
        if unit == 3, let i = layoutManager?.visualLineEnd(from: h, left: left) { move(to: i, extend: extend); return }
        // Where a line has right-to-left text, left and right are the screen's.
        if unit == 0, let lm = layoutManager {
            switch lm.visualMove(from: h, left: left) {
            case .to(let i): move(to: i, extend: extend); return
            case .pastEnd(let forward, let at): move(to: forward ? at : charLeft(at), extend: extend); return
            case .logical: break
            }
        }
        let to: Int
        switch (unit, left) {
        case (0, true): to = charLeft(h)
        case (0, false): to = charRight(h)
        case (1, true): to = wordStart(from: h)
        case (1, false): to = wordEnd(from: h)
        case (_, true): to = lineStart(h)
        default: to = lineEnd(h)
        }
        move(to: to, extend: extend)
    }

    private func moveVertically(lines: Int, extend: Bool) {
        guard let lm = layoutManager else { return }
        let h = extend ? head : (lines < 0 ? _selection.location : NSMaxRange(_selection))
        let x = desiredX ?? lm.insertionPoint(forCharacterIndex: h).x
        let target: Int
        if let t = lm.characterIndex(from: h, lines: lines, x: x) { target = t } else { target = lines < 0 ? 0 : (textStorage?.length ?? 0) }
        move(to: target, extend: extend, keepX: true)
        desiredX = x
    }

    private var visibleLines: Int {
        guard let lm = layoutManager else { return 1 }
        let h = _enclosingClipView?.bounds.height ?? bounds.height
        let lh = max(1, lm.defaultLineHeight(for: font ?? NSFont.systemFont(ofSize: 12)))
        return max(1, Int(h / lh) - 1)
    }

    // MARK: Commands (Cocoa's names)

    open func moveLeft(_ sender: Any?) { moveHorizontally(left: true, extend: false, by: 0) }
    open func moveRight(_ sender: Any?) { moveHorizontally(left: false, extend: false, by: 0) }
    open func moveLeftAndModifySelection(_ sender: Any?) { moveHorizontally(left: true, extend: true, by: 0) }
    open func moveRightAndModifySelection(_ sender: Any?) { moveHorizontally(left: false, extend: true, by: 0) }
    open func moveWordLeft(_ sender: Any?) { moveHorizontally(left: true, extend: false, by: 1) }
    open func moveWordRight(_ sender: Any?) { moveHorizontally(left: false, extend: false, by: 1) }
    open func moveWordLeftAndModifySelection(_ sender: Any?) { moveHorizontally(left: true, extend: true, by: 1) }
    open func moveWordRightAndModifySelection(_ sender: Any?) { moveHorizontally(left: false, extend: true, by: 1) }
    open func moveToBeginningOfLine(_ sender: Any?) { moveHorizontally(left: true, extend: false, by: 2) }
    open func moveToEndOfLine(_ sender: Any?) { moveHorizontally(left: false, extend: false, by: 2) }
    open func moveToBeginningOfLineAndModifySelection(_ sender: Any?) { moveHorizontally(left: true, extend: true, by: 2) }
    open func moveToEndOfLineAndModifySelection(_ sender: Any?) { moveHorizontally(left: false, extend: true, by: 2) }
    /// Command-Left and Command-Right: the end of the line on the screen's left or right (the logical start or end of a left-to-right line).
    open func moveToLeftEndOfLine(_ sender: Any?) { moveHorizontally(left: true, extend: false, by: 3) }
    open func moveToRightEndOfLine(_ sender: Any?) { moveHorizontally(left: false, extend: false, by: 3) }
    open func moveToLeftEndOfLineAndModifySelection(_ sender: Any?) { moveHorizontally(left: true, extend: true, by: 3) }
    open func moveToRightEndOfLineAndModifySelection(_ sender: Any?) { moveHorizontally(left: false, extend: true, by: 3) }
    open func moveToBeginningOfParagraph(_ sender: Any?) { move(to: paragraph(at: head).location, extend: false) }
    open func moveToEndOfParagraph(_ sender: Any?) { move(to: paragraphEnd(head), extend: false) }
    open func moveUp(_ sender: Any?) { moveVertically(lines: -1, extend: false) }
    open func moveDown(_ sender: Any?) { moveVertically(lines: 1, extend: false) }
    open func moveUpAndModifySelection(_ sender: Any?) { moveVertically(lines: -1, extend: true) }
    open func moveDownAndModifySelection(_ sender: Any?) { moveVertically(lines: 1, extend: true) }
    open func pageUp(_ sender: Any?) { moveVertically(lines: -visibleLines, extend: false) }
    open func pageDown(_ sender: Any?) { moveVertically(lines: visibleLines, extend: false) }
    open func pageUpAndModifySelection(_ sender: Any?) { moveVertically(lines: -visibleLines, extend: true) }
    open func pageDownAndModifySelection(_ sender: Any?) { moveVertically(lines: visibleLines, extend: true) }
    open func moveToBeginningOfDocument(_ sender: Any?) { move(to: 0, extend: false) }
    open func moveToEndOfDocument(_ sender: Any?) { move(to: textStorage?.length ?? 0, extend: false) }
    open func moveToBeginningOfDocumentAndModifySelection(_ sender: Any?) { move(to: 0, extend: true) }
    open func moveToEndOfDocumentAndModifySelection(_ sender: Any?) { move(to: textStorage?.length ?? 0, extend: true) }

    private func paragraph(at i: Int) -> NSRange { ((textStorage?.string ?? "") as NSString).paragraphRange(for: NSRange(location: min(i, textStorage?.length ?? 0), length: 0)) }
    private func paragraphEnd(_ i: Int) -> Int {
        let r = paragraph(at: i), s = (textStorage?.string ?? "") as NSString
        var e = NSMaxRange(r)
        while e > r.location, [0x0A, 0x0D].contains(s.character(at: e - 1)) { e -= 1 }
        return e
    }

    private func delete(_ range: NSRange, name: String = "Delete") {
        guard isEditable, range.length > 0 else { return }
        replace(range, with: NSAttributedString(string: ""), actionName: name)
    }

    open func deleteBackward(_ sender: Any?) {
        if _selection.length > 0 { delete(_selection); return }
        let i = _selection.location
        delete(NSRange(location: charLeft(i), length: i - charLeft(i)))
    }
    open func deleteForward(_ sender: Any?) {
        if _selection.length > 0 { delete(_selection); return }
        let i = _selection.location
        delete(NSRange(location: i, length: charRight(i) - i))
    }
    open func deleteWordBackward(_ sender: Any?) {
        if _selection.length > 0 { delete(_selection); return }
        let i = _selection.location, a = wordStart(from: i)
        delete(NSRange(location: a, length: i - a))
    }
    open func deleteWordForward(_ sender: Any?) {
        if _selection.length > 0 { delete(_selection); return }
        let i = _selection.location
        delete(NSRange(location: i, length: wordEnd(from: i) - i))
    }
    open func deleteToBeginningOfLine(_ sender: Any?) {
        let i = _selection.location, a = lineStart(i)
        delete(_selection.length > 0 ? _selection : NSRange(location: a, length: i - a))
    }
    open func deleteToEndOfLine(_ sender: Any?) {
        let i = NSMaxRange(_selection), e = lineEnd(i)
        delete(_selection.length > 0 ? _selection : NSRange(location: i, length: max(0, e - i)))
    }
    @IBAction open func delete(_ sender: Any?) { delete(_selection) }

    open func insertNewline(_ sender: Any?) {
        if isFieldEditor { endEditing(movement: .return); return }
        insertText("\n")
    }
    open func insertTab(_ sender: Any?) {
        if isFieldEditor { endEditing(movement: .tab); return }
        insertText("\t")
    }
    open func insertBacktab(_ sender: Any?) {
        if isFieldEditor { endEditing(movement: .backtab); return }
    }
    open func insertNewlineIgnoringFieldEditor(_ sender: Any?) { insertText("\n") }
    open func insertTabIgnoringFieldEditor(_ sender: Any?) { insertText("\t") }

    /// What the field editor's owner does with Return, Tab and Backtab.
    func endEditing(movement: NSTextMovement) {
        if let f = fieldOwner { f.textViewEnded(self, movement: movement); return }
        let n = Notification(name: NSText.didEndEditingNotification, object: self, userInfo: ["NSTextMovement": movement.rawValue])
        delegate?.textDidEndEditing(n)
        NotificationCenter.default.post(n)
    }

    /// Run a command by its selector: the delegate first, then this view.
    open func doCommand(by selector: Selector) {
        if let d = delegate as? any NSTextViewDelegate, d.textView(self, doCommandBy: selector) { return }
        switch selector.name {
        case "moveLeft:": moveLeft(nil)
        case "moveRight:": moveRight(nil)
        case "moveLeftAndModifySelection:": moveLeftAndModifySelection(nil)
        case "moveRightAndModifySelection:": moveRightAndModifySelection(nil)
        case "moveWordLeft:": moveWordLeft(nil)
        case "moveWordRight:": moveWordRight(nil)
        case "moveWordLeftAndModifySelection:": moveWordLeftAndModifySelection(nil)
        case "moveWordRightAndModifySelection:": moveWordRightAndModifySelection(nil)
        case "moveToBeginningOfLine:": moveToBeginningOfLine(nil)
        case "moveToEndOfLine:": moveToEndOfLine(nil)
        case "moveToBeginningOfLineAndModifySelection:": moveToBeginningOfLineAndModifySelection(nil)
        case "moveToEndOfLineAndModifySelection:": moveToEndOfLineAndModifySelection(nil)
        case "moveToLeftEndOfLine:": moveToLeftEndOfLine(nil)
        case "moveToRightEndOfLine:": moveToRightEndOfLine(nil)
        case "moveToLeftEndOfLineAndModifySelection:": moveToLeftEndOfLineAndModifySelection(nil)
        case "moveToRightEndOfLineAndModifySelection:": moveToRightEndOfLineAndModifySelection(nil)
        case "moveToBeginningOfParagraph:": moveToBeginningOfParagraph(nil)
        case "moveToEndOfParagraph:": moveToEndOfParagraph(nil)
        case "moveUp:": moveUp(nil)
        case "moveDown:": moveDown(nil)
        case "moveUpAndModifySelection:": moveUpAndModifySelection(nil)
        case "moveDownAndModifySelection:": moveDownAndModifySelection(nil)
        case "pageUp:": pageUp(nil)
        case "pageDown:": pageDown(nil)
        case "pageUpAndModifySelection:": pageUpAndModifySelection(nil)
        case "pageDownAndModifySelection:": pageDownAndModifySelection(nil)
        case "moveToBeginningOfDocument:": moveToBeginningOfDocument(nil)
        case "moveToEndOfDocument:": moveToEndOfDocument(nil)
        case "moveToBeginningOfDocumentAndModifySelection:": moveToBeginningOfDocumentAndModifySelection(nil)
        case "moveToEndOfDocumentAndModifySelection:": moveToEndOfDocumentAndModifySelection(nil)
        case "deleteBackward:": deleteBackward(nil)
        case "deleteForward:": deleteForward(nil)
        case "deleteWordBackward:": deleteWordBackward(nil)
        case "deleteWordForward:": deleteWordForward(nil)
        case "deleteToBeginningOfLine:": deleteToBeginningOfLine(nil)
        case "deleteToEndOfLine:": deleteToEndOfLine(nil)
        case "insertNewline:": insertNewline(nil)
        case "insertTab:": insertTab(nil)
        case "insertBacktab:": insertBacktab(nil)
        case "insertNewlineIgnoringFieldEditor:": insertNewlineIgnoringFieldEditor(nil)
        case "insertTabIgnoringFieldEditor:": insertTabIgnoringFieldEditor(nil)
        default:
            if Actions.deliver(selector, to: self, from: nil) != .performed { NSApplication.shared._beep() }
        }
    }

    // MARK: Keys

    static func command(for event: NSEvent) -> Selector? {
        let chars = event.charactersIgnoringModifiers ?? ""
        let f = event.modifierFlags
        let shift = f.contains(.shift), option = f.contains(.option), command = f.contains(.command), control = f.contains(.control)
        func pick(_ plain: Selector, _ select: Selector, word: Selector? = nil, wordSelect: Selector? = nil,
                  line: Selector? = nil, lineSelect: Selector? = nil) -> Selector {
            if command, let l = line, let ls = lineSelect { return shift ? ls : l }
            if option, let w = word, let ws = wordSelect { return shift ? ws : w }
            return shift ? select : plain
        }
        switch chars {
        case "\r", "\u{3}": return option ? "insertNewlineIgnoringFieldEditor:" : "insertNewline:"
        case "\t": return shift ? "insertBacktab:" : (option ? "insertTabIgnoringFieldEditor:" : "insertTab:")
        case "\u{19}": return "insertBacktab:"
        case "\u{7f}", "\u{8}":
            if command { return "deleteToBeginningOfLine:" }
            return option ? "deleteWordBackward:" : "deleteBackward:"
        case "\u{f728}": return option ? "deleteWordForward:" : "deleteForward:"
        case "\u{f702}": return pick("moveLeft:", "moveLeftAndModifySelection:", word: "moveWordLeft:", wordSelect: "moveWordLeftAndModifySelection:",
                                     line: "moveToLeftEndOfLine:", lineSelect: "moveToLeftEndOfLineAndModifySelection:")
        case "\u{f703}": return pick("moveRight:", "moveRightAndModifySelection:", word: "moveWordRight:", wordSelect: "moveWordRightAndModifySelection:",
                                     line: "moveToRightEndOfLine:", lineSelect: "moveToRightEndOfLineAndModifySelection:")
        case "\u{f700}": return pick("moveUp:", "moveUpAndModifySelection:", line: "moveToBeginningOfDocument:", lineSelect: "moveToBeginningOfDocumentAndModifySelection:")
        case "\u{f701}": return pick("moveDown:", "moveDownAndModifySelection:", line: "moveToEndOfDocument:", lineSelect: "moveToEndOfDocumentAndModifySelection:")
        case "\u{f729}": return shift ? "moveToBeginningOfDocumentAndModifySelection:" : "moveToBeginningOfDocument:"
        case "\u{f72b}": return shift ? "moveToEndOfDocumentAndModifySelection:" : "moveToEndOfDocument:"
        case "\u{f72c}": return shift ? "pageUpAndModifySelection:" : "pageUp:"
        case "\u{f72d}": return shift ? "pageDownAndModifySelection:" : "pageDown:"
        default: break
        }
        if control {
            switch chars {
            case "a": return shift ? "moveToBeginningOfLineAndModifySelection:" : "moveToBeginningOfLine:"
            case "e": return shift ? "moveToEndOfLineAndModifySelection:" : "moveToEndOfLine:"
            case "b": return "moveLeft:"
            case "f": return "moveRight:"
            case "p": return "moveUp:"
            case "n": return "moveDown:"
            case "d": return "deleteForward:"
            case "h": return "deleteBackward:"
            case "k": return "deleteToEndOfLine:"
            default: break
            }
        }
        return nil
    }

    open override func keyDown(with event: NSEvent) {
        let chars = event.charactersIgnoringModifiers ?? ""
        let flags = event.modifierFlags
        if chars == "\u{1b}" { super.keyDown(with: event); return }
        if flags.contains(.command) {
            switch chars.lowercased() {
            case "a": selectAll(nil); return
            case "c": copy(nil); return
            case "x": cut(nil); return
            case "v": paste(nil); return
            case "z": if flags.contains(.shift) { redo(nil) } else { undo(nil) }; return
            case "f": _ = performFind(FindTag(.showFindPanel)); return
            case "g": _ = performFind(FindTag(flags.contains(.shift) ? .previous : .next)); return
            case "e": _ = performFind(FindTag(.setFindString)); return
            default: break
            }
            if let c = Self.command(for: event) { doCommand(by: c); return }
            super.keyDown(with: event); return
        }
        if let c = Self.command(for: event) { doCommand(by: c); return }
        let typed = (event.characters ?? "").unicodeScalars.filter { $0.value >= 0x20 && !(0xF700...0xF8FF).contains($0.value) && $0.value != 0x7F }
        guard !typed.isEmpty, !flags.contains(.control) else { super.keyDown(with: event); return }
        guard isEditable else { NSApplication.shared._beep(); return }
        insertText(String(String.UnicodeScalarView(typed)))
    }

    // MARK: The clipboard

    @IBAction open func copy(_ sender: Any?) {
        guard _selection.length > 0, let s = textStorage else { return }
        let text = (s.string as NSString).substring(with: _selection)
        NSPasteboard.general.clearContents()
        _ = NSPasteboard.general.setString(text, forType: .string)
    }

    // MARK: Services

    /// This view, for the plain text it can give from its selection and take
    /// back into it (editable views only).
    open override func validRequestor(forSendType sendType: NSPasteboard.PasteboardType?,
                                      returnType: NSPasteboard.PasteboardType?) -> Any? {
        let text = NSPasteboard.PasteboardType.string
        let sends = sendType == nil || (sendType == text && _selection.length > 0)
        let returns = returnType == nil || (returnType == text && isEditable)
        return sends && returns ? self : super.validRequestor(forSendType: sendType, returnType: returnType)
    }

    open func writeSelection(to pboard: NSPasteboard, types: [NSPasteboard.PasteboardType]) -> Bool {
        guard types.contains(.string), _selection.length > 0, let s = textStorage else { return false }
        return pboard.setString((s.string as NSString).substring(with: _selection), forType: .string)
    }

    open func readSelection(from pboard: NSPasteboard) -> Bool {
        guard isEditable, let text = pboard.string(forType: .string) else { return false }
        replace(_selection, with: NSAttributedString(string: text), actionName: "Services")
        return true
    }

    @IBAction open func cut(_ sender: Any?) {
        guard isEditable, _selection.length > 0 else { return }
        copy(sender)
        replace(_selection, with: NSAttributedString(string: ""), actionName: "Cut")
    }

    @IBAction open func paste(_ sender: Any?) {
        guard isEditable, var t = NSPasteboard.general.string(forType: .string) else { return }
        if isFieldEditor { t = t.replacingOccurrences(of: "\r\n", with: " ").replacingOccurrences(of: "\n", with: " ").replacingOccurrences(of: "\r", with: " ") }
        replace(_selection, with: NSAttributedString(string: t, attributes: typingAttributes), actionName: "Paste")
    }

    @IBAction open func pasteAsPlainText(_ sender: Any?) { paste(sender) }

    // MARK: Find

    /// What the Replace commands put in (the find panel's replace field).
    @_spi(Otorongo) public static var replacementString = ""
    open var findCaseSensitive = false

    public static var findString: String {
        get { NSPasteboard(name: .find).string(forType: .string) ?? "" }
        set { let p = NSPasteboard(name: .find); p.clearContents(); _ = p.setString(newValue, forType: .string) }
    }

    /// The next (or previous) occurrence of `string` from the selection, wrapping round.
    open func find(_ string: String, backwards: Bool = false, wrap: Bool = true) -> NSRange? {
        guard !string.isEmpty, let s = textStorage?.string else { return nil }
        let ns = s as NSString
        var opts: NSString.CompareOptions = findCaseSensitive ? [] : [.caseInsensitive]
        if backwards { opts.insert(.backwards) }
        let sel = _selection
        let from = backwards ? NSRange(location: 0, length: sel.location) : NSRange(location: NSMaxRange(sel), length: ns.length - NSMaxRange(sel))
        var r = ns.range(of: string, options: opts, range: from)
        if r.location == NSNotFound, wrap { r = ns.range(of: string, options: opts, range: NSRange(location: 0, length: ns.length)) }
        return r.location == NSNotFound ? nil : r
    }

    /// Select the next match and show it. False when there is none.
    @discardableResult
    open func findNext(_ string: String, backwards: Bool = false) -> Bool {
        guard let r = find(string, backwards: backwards) else { NSApplication.shared._beep(); return false }
        resetTyping()
        applySelection(r, keepAnchor: false, scroll: true)
        return true
    }

    /// Replace every match in `range` (the whole text by default) as one undoable change; the count.
    @discardableResult
    open func replaceAll(_ find: String, with replacement: String, in range: NSRange? = nil) -> Int {
        guard isEditable, !find.isEmpty, let s = textStorage else { return 0 }
        let ns = s.string as NSString
        let scope = clamp(range ?? NSRange(location: 0, length: ns.length))
        let opts: NSString.CompareOptions = findCaseSensitive ? [] : [.caseInsensitive]
        var hits: [NSRange] = []
        var at = scope.location
        while at < NSMaxRange(scope) {
            let r = ns.range(of: find, options: opts, range: NSRange(location: at, length: NSMaxRange(scope) - at))
            if r.location == NSNotFound { break }
            hits.append(r); at = NSMaxRange(r)
        }
        guard !hits.isEmpty else { return 0 }
        guard let um = undoManager, allowsUndo else {
            for r in hits.reversed() { replace(r, with: NSAttributedString(string: replacement, attributes: attributesForReplacement(at: r.location)), actionName: "Replace") }
            return hits.count
        }
        um.beginUndoGrouping()
        for r in hits.reversed() { replace(r, with: NSAttributedString(string: replacement, attributes: attributesForReplacement(at: r.location)), actionName: "Replace All") }
        um.endUndoGrouping()
        um.setActionName("Replace All")
        return hits.count
    }

    private func attributesForReplacement(at i: Int) -> [NSAttributedString.Key: Any] {
        guard let s = textStorage, s.length > 0 else { return typingAttributes }
        return unsafe s.attributes(at: min(i, s.length - 1), effectiveRange: nil)
    }

    /// Cocoa's find menu: the item's tag is an `NSFindPanelAction`.
    @IBAction open func performFindPanelAction(_ sender: Any?) { _ = performFind(sender) }

    /// `performFindPanelAction(_:)`, saying whether it did something.
    @discardableResult
    func performFind(_ sender: Any?) -> Bool {
        let tag = (sender as? NSMenuItem)?.tag ?? (sender as? NSControl)?.tag ?? (sender as? FindTag)?.tag ?? 0
        guard let action = NSFindPanelAction(rawValue: tag) else { return false }
        let needle = Self.findString
        switch action {
        case .showFindPanel: return false
        case .next: return findNext(needle)
        case .previous: return findNext(needle, backwards: true)
        case .setFindString:
            guard _selection.length > 0, let s = textStorage else { return false }
            Self.findString = (s.string as NSString).substring(with: _selection)
            return true
        case .replace:
            guard isEditable, _selection.length > 0 else { return false }
            return replace(_selection, with: NSAttributedString(string: Self.replacementString, attributes: attributesForReplacement(at: _selection.location)), actionName: "Replace")
        case .replaceAndFind:
            guard isEditable, _selection.length > 0 else { return false }
            replace(_selection, with: NSAttributedString(string: Self.replacementString, attributes: attributesForReplacement(at: _selection.location)), actionName: "Replace")
            return findNext(needle)
        case .replaceAll: return replaceAll(needle, with: Self.replacementString) > 0
        case .replaceAllInSelection: return replaceAll(needle, with: Self.replacementString, in: _selection) > 0
        case .selectAll:
            guard !needle.isEmpty, let s = textStorage else { return false }
            // The first match; Cocoa selects every one, a multiple selection this view has none of.
            let r = (s.string as NSString).range(of: needle, options: findCaseSensitive ? [] : [.caseInsensitive])
            if r.location == NSNotFound { return false }
            applySelection(r, keepAnchor: false, scroll: true); return true
        }
    }

    /// A stand-in sender carrying a find action's tag (keys that do what the menu does).
    private final class FindTag { let tag: Int; init(_ a: NSFindPanelAction) { tag = a.rawValue } }

    // MARK: Menu validation

    open func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        let hasSelection = _selection.length > 0
        switch menuItem.action?.name {
        case "copy:": return hasSelection
        case "cut:", "delete:": return hasSelection && isEditable
        case "paste:", "pasteAsPlainText:": return isEditable && NSPasteboard.general.availableType(from: [.string]) != nil
        case "selectAll:": return (textStorage?.length ?? 0) > 0 && isSelectable
        case "toggleRuler:":
            menuItem.title = isRulerVisible ? "Hide Ruler" : "Show Ruler"
            return isRichText && enclosingScrollView != nil
        case "makeBaseWritingDirectionNatural:", "makeBaseWritingDirectionLeftToRight:", "makeBaseWritingDirectionRightToLeft:":
            let mine: NSWritingDirection = menuItem.action?.name == "makeBaseWritingDirectionNatural:" ? .natural
                : menuItem.action?.name == "makeBaseWritingDirectionLeftToRight:" ? .leftToRight : .rightToLeft
            menuItem.state = commonBaseDirection() == mine ? .on : .off
            return isEditable && isRichText
        case "makeTextWritingDirectionNatural:", "makeTextWritingDirectionLeftToRight:", "makeTextWritingDirectionRightToLeft:":
            let mine = menuItem.action?.name == "makeTextWritingDirectionNatural:" ? -1
                : menuItem.action?.name == "makeTextWritingDirectionLeftToRight:" ? 0 : 1
            menuItem.state = commonTextDirection() == mine ? .on : .off
            return isEditable && isRichText
        case "undo:":
            menuItem.title = undoManager?.undoMenuItemTitle ?? "Undo"
            return undoManager?.canUndo ?? false
        case "redo:":
            menuItem.title = undoManager?.redoMenuItemTitle ?? "Redo"
            return undoManager?.canRedo ?? false
        case "performFindPanelAction:":
            switch NSFindPanelAction(rawValue: menuItem.tag) {
            case .next?, .previous?: return !Self.findString.isEmpty
            case .setFindString?: return hasSelection
            case .replace?, .replaceAndFind?: return isEditable && hasSelection
            case .replaceAll?, .replaceAllInSelection?: return isEditable && !Self.findString.isEmpty
            default: return true
            }
        default: return true
        }
    }

    // MARK: Mouse

    private var dragAnchor = NSRange(location: 0, length: 0)

    func characterIndex(for event: NSEvent) -> Int { characterIndex(atViewPoint: convert(event.locationInWindow, from: nil)) }

    /// The character boundary nearest `p` (view coordinates).
    open func characterIndex(atViewPoint p: NSPoint) -> Int {
        guard let lm = layoutManager, let tc = textContainer else { return 0 }
        let o = textContainerOrigin
        return lm.glyphIndex(for: NSPoint(x: p.x - o.x, y: p.y - o.y), in: tc)
    }

    private func unit(at i: Int, _ g: NSSelectionGranularity) -> NSRange {
        switch g {
        case .selectByCharacter: return NSRange(location: i, length: 0)
        case .selectByWord: return wordRange(at: i)
        case .selectByParagraph: return paragraph(at: i)
        }
    }

    open override func mouseDown(with event: NSEvent) {
        guard isSelectable else { super.mouseDown(with: event); return }
        if window?.firstResponder !== self { _ = window?.makeFirstResponder(self) }
        beginSelection(at: characterIndex(for: event), clickCount: event.clickCount, extend: event.modifierFlags.contains(.shift))
    }

    /// A press at character boundary `i`: a caret, a word (double click) or a paragraph (triple).
    func beginSelection(at i: Int, clickCount: Int, extend shift: Bool) {
        resetTyping()
        selectionGranularity = clickCount >= 3 ? .selectByParagraph : clickCount == 2 ? .selectByWord : .selectByCharacter
        let u = unit(at: i, selectionGranularity)
        if shift, selectionGranularity == .selectByCharacter {
            let a = anchor
            dragAnchor = NSRange(location: a, length: 0)
            let lo = min(a, i), hi = max(a, i)
            applySelection(NSRange(location: lo, length: hi - lo), keepAnchor: true, scroll: false)
        } else {
            dragAnchor = u
            applySelection(u, keepAnchor: false, scroll: false)
            anchor = u.location
        }
    }

    /// The pointer moved, button down, to boundary `i`.
    func dragSelection(to i: Int) {
        let u = unit(at: i, selectionGranularity)
        let lo = min(dragAnchor.location, u.location), hi = max(NSMaxRange(dragAnchor), NSMaxRange(u))
        // The anchor is the far end from the pointer.
        let forward = u.location >= dragAnchor.location
        applySelection(NSRange(location: lo, length: hi - lo), keepAnchor: true, scroll: false)
        anchor = forward ? lo : hi
    }

    open override func mouseDragged(with event: NSEvent) {
        guard isSelectable else { super.mouseDragged(with: event); return }
        let i = characterIndex(for: event)
        dragSelection(to: i)
        _ = autoscroll(with: event)
        scrollRangeToVisible(NSRange(location: i, length: 0))
    }

    open override func mouseUp(with event: NSEvent) {
        if !isSelectable { super.mouseUp(with: event) }
    }

    // MARK: Focus and the caret

    var caretVisible = true
    private var timer: Timer?
    var isBlinking: Bool { timer?.isValid == true }

    open override func becomeFirstResponder() -> Bool {
        guard isSelectable else { return false }
        began = false
        if isEditable { startBlinking() }
        needsDisplay = true
        return true
    }

    open override func resignFirstResponder() -> Bool {
        if let d = delegate, !d.textShouldEndEditing(self) { return false }
        stopBlinking()
        resetTyping()
        if hasMarkedText { unmarkText() }
        if began {
            began = false
            let n = Notification(name: NSText.didEndEditingNotification, object: self, userInfo: ["NSTextMovement": NSTextMovement.other.rawValue])
            delegate?.textDidEndEditing(n)
            NotificationCenter.default.post(n)
        }
        needsDisplay = true
        return true
    }

    func startBlinking() {
        stopBlinking()
        caretVisible = true
        // Not Timer(timeInterval:repeats:block:), which fires at once on this
        // Foundation (PHASE3 P3.1): Timer(fire:interval:repeats:block:).
        let t = Timer(fire: Date(timeIntervalSinceNow: Self.blinkInterval), interval: Self.blinkInterval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.blink() }
        }
        RunLoop.current.add(t, forMode: .common)
        timer = t
    }

    /// Jaguar's caret blink: on and off about twice a second. No reference
    /// shows motion; refcheck/caret-blink.md.
    static let blinkInterval: TimeInterval = 0.53

    /// One blink: show or hide the caret (only when nothing is selected).
    func blink() {
        caretVisible.toggle()
        if _selection.length == 0 { needsDisplay = true }
    }

    func stopBlinking() { timer?.invalidate(); timer = nil }

    var isFirstResponder: Bool { window?.firstResponder === self }

    // MARK: Drawing

    /// The rectangle of the caret (view coordinates).
    func caretRect() -> NSRect? {
        guard let lm = layoutManager else { return nil }
        let p = lm.insertionPoint(forCharacterIndex: _selection.location)
        let o = textContainerOrigin
        return NSRect(x: (p.x + o.x).rounded(.down), y: p.line.minY + o.y, width: 1, height: p.line.height)
    }

    open override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext, let lm = layoutManager, let tc = textContainer else { return }
        if drawsBackground {
            ctx.setFillColor(backgroundColor.cgColor)
            ctx.fill(dirtyRect)
        }
        let o = textContainerOrigin
        let n = textStorage?.length ?? 0
        // The lines the dirty rectangle touches.
        var visible = NSRange(location: 0, length: n)
        if n > 0 {
            let top = lm.glyphIndex(for: NSPoint(x: 0, y: dirtyRect.minY - o.y), in: tc)
            let bottom = lm.glyphIndex(for: NSPoint(x: 0, y: dirtyRect.maxY - o.y), in: tc)
            let a = lm.lineRange(containing: min(top, n - 1)).location
            let b = NSMaxRange(lm.lineRange(containing: min(max(bottom, top), n - 1)))
            visible = NSRange(location: a, length: max(0, b - a))
        }
        // The selection behind the text.
        if _selection.length > 0 {
            let key = window?.isKeyWindow ?? true
            let fill = key ? NSColor.selectedTextBackgroundColor : NSColor(calibratedWhite: 0.8, alpha: 1)
            lm.enumerateEnclosingRects(forGlyphRange: _selection) { r in
                let rect = r.offsetBy(dx: o.x, dy: o.y)
                guard rect.intersects(dirtyRect) else { return }
                if self.isFieldEditor, key {
                    drawPart("textfield.selection", in: rect, flipped: true, context: ctx)
                } else {
                    ctx.setFillColor(fill.cgColor)
                    ctx.fill(rect)
                }
            }
        }
        lm.drawBackground(forGlyphRange: visible, at: o)
        lm.drawGlyphs(forGlyphRange: visible, at: o)
        if _selection.length == 0, isEditable, isFirstResponder, caretVisible, let r = caretRect(), r.intersects(dirtyRect.insetBy(dx: -2, dy: 0)) {
            ctx.setFillColor(insertionPointColor.cgColor)
            ctx.fill(NSRect(x: r.minX, y: r.minY, width: 1, height: r.height))
            // Where the text changes direction, a second caret with a flag towards the way its text would run.
            if let lm = layoutManager {
                let p = lm.insertionPoints(forCharacterIndex: _selection.location), o = textContainerOrigin
                if let sx = p.secondaryX {
                    let x = (sx + o.x).rounded(.down)
                    ctx.fill(NSRect(x: x, y: r.minY, width: 1, height: r.height))
                    ctx.fill(NSRect(x: p.secondaryIsRightToLeft ? x - 3 : x + 1, y: r.minY, width: 3, height: 1))
                }
            }
        }
    }
}
