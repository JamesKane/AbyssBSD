// SPDX-License-Identifier: BSD-2-Clause
//
// NSTextField, NSTextFieldCell and NSSecureTextField (PHASE3 P3.5).
//
// Editing uses a field editor: an NSTextView (Phase 5 T1; Jaguar's is a
// shared one, here each editing session makes its own, and the field stays
// the first responder and forwards to it: PHASE5 §10). It is AppKit's
// own. The bezel is Appearance's `textfield` part, the
// selection `textfield.selection`, and the keyboard focus halo `focusring`,
// all verified in Phase 1 (keyboard-1, tasks-1, font-1); the caret is drawn
// where the part draws it (x 4.5 + the text before it, rows 3 to h-3).
//
// Keys while editing: typing replaces the selection; Delete and forward
// delete; ←/→ (⌥ by word, ⌘ to the ends, ⇧ to extend), ↑/↓ to the ends;
// ⌘A selects all. Return ends editing and sends the field's action, or,
// when it has none, offers Return to the window (the default button). Tab
// and Shift-Tab end editing and move along the key-view loop. Escape goes
// to the window (the cancel button).
//
// Cut, Copy and Paste use `NSPasteboard.general`: text only.

@_spi(Otorongo) internal import Appearance
internal import OtoTextModel

#if OTO_OBJC
@objc(NSTextFieldCell) @objcMembers
#endif
@MainActor
open class NSTextFieldCell: NSActionCell {
    open var placeholderString: String? { didSet { controlView?.needsDisplay = true } }
    open var drawsBackground = false { didSet { controlView?.needsDisplay = true } }
    /// The square bezel (dark top and left, light bottom and right) of Date & Time's time field (`timedate-1`), for a bezeled field.
    @_spi(Otorongo) open var usesSquareBezel = false { didSet { controlView?.needsDisplay = true } }
    open var backgroundColor: NSColor? = .textBackgroundColor
    open var textColor: NSColor? = .controlTextColor
    /// Whether the text takes the colour that shows on a dark background:
    /// only the default colour does, one the program chose is its own.
    /// (Black set by hand can't be told from the default.)
    var _textColorIsDefault: Bool { textColor == nil || textColor == NSColor.controlTextColor }

    /// Apple's page for `interiorBackgroundStyle`: a cell with a bezel of its
    /// own draws its contents on that, not on what is behind the cell. So a
    /// bezelled field, or one that fills its own background, is on a light
    /// ground whatever row it stands in (white text would be on white).
    open override var interiorBackgroundStyle: NSView.BackgroundStyle {
        isBezeled || drawsBackground ? .normal : backgroundStyle
    }

    /// The colour the text is drawn in (not while it is edited, which is on
    /// the field's own ground).
    var _shownTextColor: NSColor {
        if !isEnabled { return .disabledControlTextColor }
        if interiorBackgroundStyle == .dark && _textColorIsDefault { return .white }
        return textColor ?? .controlTextColor
    }
    /// How far in from the sides edited text is.
    var _textInset: CGFloat { isBezeled ? 4 : 2 }

    public required init() {
        super.init()
        objectValue = ""
    }

    public override init(textCell string: String) {
        super.init(textCell: string)
    }

    /// The text as drawn (bullets in a secure field).
    func displayText(_ s: String) -> String { s }

    open override var cellSize: NSSize {
        let f = font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let w = TextLine(displayText(stringValue), font: f).width.rounded(.up)
        return isBezeled ? NSSize(width: w + 8, height: 22) : NSSize(width: w + 4, height: 17)
    }

    open override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let field = controlView as? NSTextField
        let editor = field?.editor
        let text = editor.map { displayText($0.string) } ?? displayText(stringValue)
        let f = font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let flipped = controlView.isFlipped
        if isBezeled {
            // The part draws the bezel and, for left-aligned text not being
            // edited, the text itself (font-1, keyboard-1).
            let partLabel = (editor == nil && isLeft) ? text : ""
            let placeholder = (editor == nil && text.isEmpty) ? (placeholderString ?? "") : ""
            var s: DrawState = []
            if !isEnabled { s.insert(.disabled) }
            drawPart(usesSquareBezel ? "textfield.square" : "textfield", state: PartState(s, label: partLabel, placeholder: placeholder),
                     in: cellFrame, flipped: flipped, context: c)
            if let editor { drawEditing(editor, text: text, in: cellFrame, font: f, flipped: flipped, context: c) }
            else if !isLeft { drawText(text, in: cellFrame, inset: 4, font: f, flipped: flipped, context: c) }
            return
        }
        if drawsBackground, let bg = backgroundColor {
            c.setFillColor(bg.cgColor)
            c.fill(cellFrame)
        }
        if let editor { drawEditing(editor, text: text, in: cellFrame, font: f, flipped: flipped, context: c) }
        else { drawText(text, in: cellFrame, inset: 2, font: f, flipped: flipped, context: c) }
    }

    var isLeft: Bool { alignment == .left || alignment == .natural || alignment == .justified }

    /// The text's left edge for `width` of text in `r` (`inset` from the
    /// sides), by alignment.
    func textX(_ width: CGFloat, in r: NSRect, inset: CGFloat) -> CGFloat {
        switch alignment {
        case .right: r.maxX - inset - width
        case .center: (r.midX - width / 2).rounded()
        default: r.minX + inset
        }
    }

    /// The baseline: the part's (6 above the bottom) for a bezel, else the
    /// cap height centred.
    func baseline(in r: NSRect, font f: NSFont, flipped: Bool) -> CGFloat {
        if isBezeled { return flipped ? r.maxY - 6 : r.minY + 6 }
        return flipped ? (r.midY + f.capHeight / 2).rounded() : (r.midY - f.capHeight / 2).rounded()
    }

    func drawText(_ text: String, in r: NSRect, inset: CGFloat, font f: NSFont, flipped: Bool, context c: CGContext) {
        guard !text.isEmpty else { return }
        let line = TextLine(text, font: f)
        let color = _shownTextColor.cgColor
        line.draw(at: CGPoint(x: textX(line.width, in: r, inset: inset), y: baseline(in: r, font: f, flipped: flipped)),
                  flipped: flipped, color: color, in: c)
    }

    /// The text as a picture of `size`, upright and in the normal colour, for
    /// a drag; nil when there is none or no room.
    func _labelImage(size: NSSize) -> NSImage? {
        let text = displayText(stringValue)
        guard !text.isEmpty, size.width >= 1, size.height >= 1 else { return nil }
        let style = backgroundStyle
        backgroundStyle = .normal
        defer { backgroundStyle = style }
        let image = NSImage(size: size)
        image.lockFocus()
        if let c = NSGraphicsContext.current?.cgContext {
            drawText(text, in: NSRect(origin: .zero, size: size), inset: 2,
                     font: font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize), flipped: false, context: c)
        }
        image.unlockFocus()
        return image
    }

    /// The text being edited: the selection behind it, the text, the caret.
    /// Where things are comes from the editor's layout (one line, no padding).
    func drawEditing(_ e: NSTextView, text: String, in r: NSRect, font f: NSFont, flipped: Bool, context c: CGContext) {
        let inset = _textInset
        let lm = e.layoutManager!
        let width = e.textContainer.map { lm.usedRect(for: $0).width } ?? 0
        func offset(_ i: Int) -> CGFloat { lm.insertionPoint(forCharacterIndex: i).x }
        let x0 = textX(width, in: r, inset: inset)
        let sel = e.selectedRange
        // Rows 3 to h-2 of a 22-px field (keyboard-1: 17 px at y+3).
        let top: CGFloat = 3, height = max(0, r.height - 5)
        if sel.length > 0 {
            let a = x0 + offset(sel.location)
            let b = x0 + offset(NSMaxRange(sel))
            let y = flipped ? r.minY + top : r.maxY - top - height
            drawPart("textfield.selection", in: NSRect(x: a, y: y, width: b - a, height: height),
                     flipped: flipped, context: c)
        }
        if !text.isEmpty {
            let color = (textColor ?? .controlTextColor).cgColor
            TextLine(text, font: f).draw(at: CGPoint(x: x0, y: baseline(in: r, font: f, flipped: flipped)), flipped: flipped, color: color, in: c)
        }
        if sel.length == 0, e.caretVisible {
            let x = (x0 + offset(sel.location)).rounded(.down) + 0.5
            let y0 = flipped ? r.minY + 3 : r.maxY - 3, y1 = flipped ? r.maxY - 3 : r.minY + 3
            c.saveGState()
            c.setStrokeColor((textColor ?? .controlTextColor).cgColor)
            c.setLineWidth(1)
            c.move(to: CGPoint(x: x, y: y0))
            c.addLine(to: CGPoint(x: x, y: y1))
            c.strokePath()
            c.restoreGState()
        }
    }
}

/// The text-field delegate (Cocoa's `NSTextFieldDelegate`, 10.6 spelling of
/// the informal delegate Jaguar had).
public protocol NSTextFieldDelegate: NSControlTextEditingDelegate {}

#if OTO_OBJC
@objc(NSTextField) @objcMembers
#endif
@Responder
@MainActor
open class NSTextField: NSControl, NSMenuItemValidation {
    open override class var cellClass: AnyClass? { NSTextFieldCell.self }

    var textCell: NSTextFieldCell? { cell as? NSTextFieldCell }
    public weak var delegate: (any NSTextFieldDelegate)?

    /// The field editor, while this field is first responder.
    var editor: NSTextView?
    /// Whether textDidBeginEditing has been posted (on the first change).
    var began = false

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        isEditable = true
        isSelectable = true
        isBezeled = true
        textCell?.drawsBackground = true
    }

    /// A label: not editable, not bezeled, no background (10.12 spelling).
    public convenience init(labelWithString stringValue: String) {
        self.init(frame: .zero)
        isEditable = false
        isSelectable = false
        isBezeled = false
        isBordered = false
        drawsBackground = false
        self.stringValue = stringValue
        sizeToFit()
    }

    /// An editable field (10.12 spelling).
    public convenience init(string stringValue: String) {
        self.init(frame: .zero)
        self.stringValue = stringValue
        sizeToFit()
    }

    open var isEditable: Bool {
        get { cell?.isEditable ?? false }
        set { cell?.isEditable = newValue; if newValue { cell?.isSelectable = true } }
    }
    open var isSelectable: Bool {
        get { cell?.isSelectable ?? false }
        set { cell?.isSelectable = newValue }
    }
    open var isBezeled: Bool {
        get { cell?.isBezeled ?? false }
        set { cell?.isBezeled = newValue; needsDisplay = true }
    }
    open var isBordered: Bool {
        get { cell?.isBordered ?? false }
        set { cell?.isBordered = newValue; needsDisplay = true }
    }
    @_spi(Otorongo) open var usesSquareBezel: Bool {
        get { (cell as? NSTextFieldCell)?.usesSquareBezel ?? false }
        set { (cell as? NSTextFieldCell)?.usesSquareBezel = newValue }
    }
    open var drawsBackground: Bool {
        get { textCell?.drawsBackground ?? false }
        set { textCell?.drawsBackground = newValue }
    }
    open var backgroundColor: NSColor? {
        get { textCell?.backgroundColor }
        set { textCell?.backgroundColor = newValue; needsDisplay = true }
    }
    open var textColor: NSColor? {
        get { textCell?.textColor }
        set { textCell?.textColor = newValue; needsDisplay = true }
    }
    open var placeholderString: String? {
        get { textCell?.placeholderString }
        set { textCell?.placeholderString = newValue }
    }

    /// While editing, the editor's text is the value.
    open override var stringValue: String {
        get { editor?.string ?? super.stringValue }
        set {
            super.stringValue = newValue
            if let e = editor { e.string = Self.oneLine(newValue); e.selectAll(nil) }
        }
    }

    open override var objectValue: Any? {
        get { editor.map { $0.string } ?? super.objectValue }
        set { super.objectValue = newValue }
    }

    open override var doubleValue: Double {
        get { editor.map { NSCell.leadingNumber($0.string) } ?? super.doubleValue }
        set { super.doubleValue = newValue }
    }

    // MARK: Focus

    open override var acceptsFirstResponder: Bool { isEnabled && (isEditable || isSelectable) }
    override var _drawsFocusRing: Bool { editor != nil && isBezeled }

    open override func becomeFirstResponder() -> Bool {
        guard isEditable || isSelectable else { return false }
        beginEditing()
        return true
    }

    open override func resignFirstResponder() -> Bool {
        endEditing(movement: .other)
        return true
    }

    /// Select all the text, starting an editing session if needed.
    open func selectText(_ sender: Any?) {
        if editor == nil, let w = window { _ = w.makeFirstResponder(self) }
        editor?.selectAll(nil)
        needsDisplay = true
    }

    override var _textInputClient: NSTextView? { editor }

    /// The editor, while editing (Cocoa's `currentEditor()`).
    open func currentEditor() -> AnyObject? { editor }

    func beginEditing() {
        guard editor == nil else { return }
        began = false
        let e = NSTextView(frame: NSRect(x: 0, y: 0, width: 10_000, height: 100))
        e.isFieldEditor = true
        e.fieldOwner = self
        e.isEditable = isEditable
        e.isSelectable = true
        e.drawsBackground = false
        e.isVerticallyResizable = false
        if let tc = e.textContainer {
            tc.widthTracksTextView = false
            tc.lineFragmentPadding = 0
            tc.size = NSSize(width: 10_000_000, height: 10_000_000)
        }
        e.layoutManager?.secure = self is NSSecureTextField
        let f = textCell?.font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        e.typingAttributes = [.font: f, .foregroundColor: textColor ?? NSColor.controlTextColor]
        e.string = Self.oneLine(super.stringValue)
        e.allowsUndo = true
        e.selectAll(nil)
        editor = e
        e.startBlinking()
        needsDisplay = true
        superview?.needsDisplay = true
    }

    /// End the session, keeping the text, and tell the delegate how.
    func endEditing(movement: NSTextMovement) {
        guard let e = editor else { return }
        e.stopBlinking()
        window?.undoManager?.removeAllActions(withTarget: e)
        editor = nil
        super.stringValue = e.string
        if began {
            post(NSControl.textDidEndEditingNotification, movement: movement) { $0.controlTextDidEndEditing($1) }
        }
        needsDisplay = true
        superview?.needsDisplay = true
    }

    /// Commit the edit and leave the field (Cocoa's `validateEditing`/
    /// `abortEditing` live on the field editor; this is the common path).
    open func validateEditing() {
        if let e = editor { super.stringValue = e.string }
    }

    open func abortEditing() -> Bool {
        guard let e = editor else { return false }
        e.stopBlinking()
        window?.undoManager?.removeAllActions(withTarget: e)
        editor = nil
        needsDisplay = true
        return true
    }

    static func oneLine(_ s: String) -> String {
        s.replacingOccurrences(of: "\r\n", with: " ").replacingOccurrences(of: "\n", with: " ")
            .replacingOccurrences(of: "\r", with: " ")
    }

    // MARK: Changes

    func edited() {
        guard let e = editor else { return }
        if !began {
            began = true
            post(NSControl.textDidBeginEditingNotification, movement: nil) { $0.controlTextDidBeginEditing($1) }
        }
        post(NSControl.textDidChangeNotification, movement: nil) { $0.controlTextDidChange($1) }
        e.caretVisible = true
        needsDisplay = true
    }

    private func post(_ name: Notification.Name, movement: NSTextMovement?,
                      _ tell: (any NSTextFieldDelegate, Notification) -> Void) {
        var info: [AnyHashable: Any] = [:]
        if let m = movement { info["NSTextMovement"] = m.rawValue }
        let n = Notification(name: name, object: self, userInfo: info.isEmpty ? nil : info)
        if let d = delegate { tell(d, n) }
        NotificationCenter.default.post(n)
    }

    // MARK: Keys

    /// A key goes to the editor, but for the ones the field itself acts on:
    /// Return, Tab and Escape.
    open override func keyDown(with event: NSEvent) {
        guard let e = editor else { super.keyDown(with: event); return }
        let chars = event.charactersIgnoringModifiers ?? ""
        let flags = event.modifierFlags
        let shift = flags.contains(.shift), command = flags.contains(.command)
        switch chars {
        case "\r", "\u{3}":
            endEditing(movement: .return)
            if let a = action { sendAction(a, to: target) } else if let w = window { _ = w.performKeyEquivalent(with: event) }
            if let w = window, w.firstResponder === self {
                // Cocoa keeps the field first responder, text selected.
                beginEditing()
            }
            return
        case "\t":
            endEditing(movement: shift ? .backtab : .tab)
            if shift { window?.selectPreviousKeyView(nil) } else { window?.selectNextKeyView(nil) }
            return
        case "\u{19}":
            endEditing(movement: .backtab)
            window?.selectPreviousKeyView(nil)
            return
        case "\u{1b}":
            super.keyDown(with: event)
            return
        default:
            break
        }
        if command {
            switch chars.lowercased() {
            case "a": selectAll(nil)
            case "c": copy(nil)
            case "x": cut(nil)
            case "v": paste(nil)
            case "z": if shift { redo(nil) } else { undo(nil) }
            default: super.keyDown(with: event)
            }
            return
        }
        // Text a read-only field does not take goes on up the chain.
        if !isEditable, NSTextView.command(for: event) == nil || chars == "\u{7f}" || chars == "\u{8}" || chars == "\u{f728}" {
            super.keyDown(with: event); return
        }
        e.keyDown(with: event)
    }

    /// The editor changed the text (typing, deleting, pasting, undo).
    func textViewDidChange(_ view: NSTextView) { edited() }

    /// The editor was asked to end the session (a command that ends a field editor's).
    func textViewEnded(_ view: NSTextView, movement: NSTextMovement) {
        endEditing(movement: movement)
        switch movement {
        case .tab: window?.selectNextKeyView(nil)
        case .backtab: window?.selectPreviousKeyView(nil)
        default: break
        }
    }

    // MARK: Edit actions (sent up the responder chain by the Edit menu)

    @IBAction open func selectAll(_ sender: Any?) {
        if editor == nil { selectText(sender); return }
        editor?.selectAll(nil)
        needsDisplay = true
    }

    @IBAction open func copy(_ sender: Any?) {
        guard let e = editor, e.selectedRange.length > 0, !(self is NSSecureTextField) else { return }
        e.copy(sender)
    }

    @IBAction open func cut(_ sender: Any?) {
        guard let e = editor, e.selectedRange.length > 0, isEditable, !(self is NSSecureTextField) else { return }
        e.cut(sender)
    }

    @IBAction open func paste(_ sender: Any?) {
        guard let e = editor, isEditable else { return }
        e.paste(sender)
    }

    @IBAction open func delete(_ sender: Any?) {
        guard let e = editor, isEditable, e.selectedRange.length > 0 else { return }
        e.delete(sender)
    }

    @IBAction open func undo(_ sender: Any?) { if isEditable { editor?.undo(sender) } }
    @IBAction open func redo(_ sender: Any?) { if isEditable { editor?.redo(sender) } }

    /// The Edit menu's items, as Cocoa's field editor enables them: Cut and
    /// Copy only with a selection (and never in a secure field), Delete with
    /// a selection in an editable field, Paste with text on the clipboard,
    /// Select All with any text, Undo and Redo as the editor can.
    open func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        let selected = editor.map { $0.selectedRange.length > 0 } ?? false
        let secure = self is NSSecureTextField
        switch menuItem.action?.name {
        case "copy:": return selected && !secure
        case "cut:": return selected && isEditable && !secure
        case "delete:": return selected && isEditable
        case "paste:": return isEditable && editor != nil && NSPasteboard.general.availableType(from: [.string]) != nil
        case "selectAll:": return !stringValue.isEmpty
        case "undo:", "redo:": return isEditable && (editor?.validateMenuItem(menuItem) ?? false)
        default: return true
        }
    }

    // MARK: Mouse

    open override func mouseDown(with event: NSEvent) {
        guard let e = editor else { super.mouseDown(with: event); return }
        e.beginSelection(at: index(at: convert(event.locationInWindow, from: nil)), clickCount: event.clickCount,
                         extend: event.modifierFlags.contains(.shift))
        caretMoved()
    }

    open override func mouseDragged(with event: NSEvent) {
        // With nothing to edit, the press went on up (`mouseDown`), and so
        // does what follows it: a table's cell view's, say.
        guard let e = editor else { super.mouseDragged(with: event); return }
        e.dragSelection(to: index(at: convert(event.locationInWindow, from: nil)))
        caretMoved()
    }

    open override func mouseUp(with event: NSEvent) {
        if editor == nil { super.mouseUp(with: event) }
    }

    private func caretMoved() {
        editor?.caretVisible = true
        needsDisplay = true
    }

    /// The character boundary nearest `p` (view coordinates).
    func index(at p: NSPoint) -> Int {
        guard let tc = textCell, let e = editor, let lm = e.layoutManager, let c = e.textContainer else { return 0 }
        let width = lm.usedRect(for: c).width
        let x0 = tc.textX(width, in: bounds, inset: tc._textInset)
        return lm.glyphIndex(for: NSPoint(x: p.x - x0, y: 1), in: c)
    }
}

/// A field that shows bullets and refuses to copy.
#if OTO_OBJC
@objc(NSSecureTextField) @objcMembers
#endif
@Responder
@MainActor
open class NSSecureTextField: NSTextField {
    open override class var cellClass: AnyClass? { NSSecureTextFieldCell.self }
}

#if OTO_OBJC
@objc(NSSecureTextFieldCell) @objcMembers
#endif
@MainActor
open class NSSecureTextFieldCell: NSTextFieldCell {
    override func displayText(_ s: String) -> String { String(repeating: "\u{2022}", count: s.count) }
}

