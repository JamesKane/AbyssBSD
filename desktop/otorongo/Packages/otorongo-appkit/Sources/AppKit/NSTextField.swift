// SPDX-License-Identifier: BSD-2-Clause
//
// NSTextField, NSTextFieldCell and NSSecureTextField (PHASE3 P3.5).
//
// Editing uses a field editor on OtoTextModel (Jaguar's field editor is a
// shared NSTextView; NSTextView is Phase 5, so the editor here is AppKit's
// own and internal). The bezel is Appearance's `textfield` part, the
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
        let text = editor.map { displayText($0.model.text) } ?? displayText(stringValue)
        let f = font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let flipped = controlView.isFlipped
        if isBezeled {
            // The part draws the bezel and, for left-aligned text not being
            // edited, the text itself (font-1, keyboard-1).
            let partLabel = (editor == nil && isLeft) ? text : ""
            let placeholder = (editor == nil && text.isEmpty) ? (placeholderString ?? "") : ""
            var s: DrawState = []
            if !isEnabled { s.insert(.disabled) }
            drawPart("textfield", state: PartState(s, label: partLabel, placeholder: placeholder),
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
    func drawEditing(_ e: FieldEditor, text: String, in r: NSRect, font f: NSFont, flipped: Bool, context c: CGContext) {
        let inset = _textInset
        let line = TextLine(text, font: f)
        let offsets = line.characterOffsets
        let x0 = textX(line.width, in: r, inset: inset)
        let sel = e.model.selection
        // Rows 3 to h-2 of a 22-px field (keyboard-1: 17 px at y+3).
        let top: CGFloat = 3, height = max(0, r.height - 5)
        if !sel.isEmpty {
            let a = x0 + offsets[min(sel.start.column, offsets.count - 1)]
            let b = x0 + offsets[min(sel.end.column, offsets.count - 1)]
            let y = flipped ? r.minY + top : r.maxY - top - height
            drawPart("textfield.selection", in: NSRect(x: a, y: y, width: b - a, height: height),
                     flipped: flipped, context: c)
        }
        if !text.isEmpty {
            let color = (textColor ?? .controlTextColor).cgColor
            line.draw(at: CGPoint(x: x0, y: baseline(in: r, font: f, flipped: flipped)), flipped: flipped, color: color, in: c)
        }
        if sel.isEmpty, e.caretVisible {
            let x = (x0 + offsets[min(e.model.caret.column, offsets.count - 1)]).rounded(.down) + 0.5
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

    /// The editing session while this field is first responder.
    var editor: FieldEditor?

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
        get { editor?.model.text ?? super.stringValue }
        set {
            super.stringValue = newValue
            if let e = editor { e.model = TextModel(Self.oneLine(newValue)); e.model.selectAll() }
        }
    }

    open override var objectValue: Any? {
        get { editor.map { $0.model.text } ?? super.objectValue }
        set { super.objectValue = newValue }
    }

    open override var doubleValue: Double {
        get { editor.map { NSCell.leadingNumber($0.model.text) } ?? super.doubleValue }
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
        editor?.model.selectAll()
        needsDisplay = true
    }

    /// The editor, while editing (Cocoa's `currentEditor()`).
    open func currentEditor() -> AnyObject? { editor }

    func beginEditing() {
        guard editor == nil else { return }
        let e = FieldEditor(text: Self.oneLine(super.stringValue), owner: self)
        e.model.selectAll()
        editor = e
        e.startBlinking()
        needsDisplay = true
        superview?.needsDisplay = true
    }

    /// End the session, keeping the text, and tell the delegate how.
    func endEditing(movement: NSTextMovement) {
        guard let e = editor else { return }
        e.stopBlinking()
        editor = nil
        super.stringValue = e.model.text
        if e.began {
            post(NSControl.textDidEndEditingNotification, movement: movement) { $0.controlTextDidEndEditing($1) }
        }
        needsDisplay = true
        superview?.needsDisplay = true
    }

    /// Commit the edit and leave the field (Cocoa's `validateEditing`/
    /// `abortEditing` live on the field editor; this is the common path).
    open func validateEditing() {
        if let e = editor { super.stringValue = e.model.text }
    }

    open func abortEditing() -> Bool {
        guard let e = editor else { return false }
        e.stopBlinking()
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
        if !e.began {
            e.began = true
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

    open override func keyDown(with event: NSEvent) {
        guard let e = editor else { super.keyDown(with: event); return }
        let chars = event.charactersIgnoringModifiers ?? ""
        let typed = event.characters ?? ""
        let flags = event.modifierFlags
        let shift = flags.contains(.shift), option = flags.contains(.option), command = flags.contains(.command)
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
        case "\u{7f}", "\u{8}":
            if e.model.selection.isEmpty { e.model.deleteBackward(word: option) } else { e.model.insert("", kind: .deleting) }
            edited(); return
        case "\u{f728}":
            if e.model.selection.isEmpty { e.model.deleteForward(word: option) } else { e.model.insert("", kind: .deleting) }
            edited(); return
        case "\u{f702}":
            if !shift, !e.model.selection.isEmpty { e.model.setCaret(e.model.selection.start) }
            else { e.model.move(command ? .lineStart : option ? .wordLeft : .left, extend: shift) }
            caretMoved(); return
        case "\u{f703}":
            if !shift, !e.model.selection.isEmpty { e.model.setCaret(e.model.selection.end) }
            else { e.model.move(command ? .lineEnd : option ? .wordRight : .right, extend: shift) }
            caretMoved(); return
        case "\u{f700}", "\u{f729}":
            e.model.move(.lineStart, extend: shift); caretMoved(); return
        case "\u{f701}", "\u{f72b}":
            e.model.move(.lineEnd, extend: shift); caretMoved(); return
        default:
            break
        }
        if command {
            switch chars.lowercased() {
            case "a": selectAll(nil); return
            case "c": copy(nil); return
            case "x": cut(nil); return
            case "v": paste(nil); return
            default: super.keyDown(with: event); return
            }
        }
        // Printable text (function keys are in the private-use area).
        let text = Self.oneLine(typed).unicodeScalars.filter { $0.value >= 0x20 && !(0xF700...0xF8FF).contains($0.value) && $0.value != 0x7F }
        guard !text.isEmpty, isEditable else { super.keyDown(with: event); return }
        e.model.insert(String(String.UnicodeScalarView(text)))
        edited()
    }

    private func caretMoved() {
        editor?.caretVisible = true
        needsDisplay = true
    }

    // MARK: Edit actions (sent up the responder chain by the Edit menu)

    @IBAction open func selectAll(_ sender: Any?) {
        if editor == nil { selectText(sender); return }
        editor?.model.selectAll()
        needsDisplay = true
    }

    @IBAction open func copy(_ sender: Any?) {
        guard let e = editor, !e.model.selection.isEmpty, !(self is NSSecureTextField) else { return }
        Self.put(e.model.selectedText)
    }

    private static func put(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    @IBAction open func cut(_ sender: Any?) {
        guard let e = editor, !e.model.selection.isEmpty, isEditable, !(self is NSSecureTextField) else { return }
        Self.put(e.model.selectedText)
        e.model.insert("", kind: .cut)
        edited()
    }

    @IBAction open func paste(_ sender: Any?) {
        guard let e = editor, isEditable, let s = NSPasteboard.general.string(forType: .string) else { return }
        e.model.insert(Self.oneLine(s), kind: .paste)
        edited()
    }

    @IBAction open func delete(_ sender: Any?) {
        guard let e = editor, isEditable, !e.model.selection.isEmpty else { return }
        e.model.insert("", kind: .deleting)
        edited()
    }

    /// The Edit menu's items, as Cocoa's field editor enables them: Cut and
    /// Copy only with a selection (and never in a secure field), Delete with
    /// a selection in an editable field, Paste with text on the clipboard,
    /// Select All with any text.
    open func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        let selected = editor.map { !$0.model.selection.isEmpty } ?? false
        let secure = self is NSSecureTextField
        switch menuItem.action?.name {
        case "copy:": return selected && !secure
        case "cut:": return selected && isEditable && !secure
        case "delete:": return selected && isEditable
        case "paste:": return isEditable && editor != nil && NSPasteboard.general.availableType(from: [.string]) != nil
        case "selectAll:": return !stringValue.isEmpty
        default: return true
        }
    }

    // MARK: Mouse

    open override func mouseDown(with event: NSEvent) {
        guard let e = editor else { super.mouseDown(with: event); return }
        let col = column(at: convert(event.locationInWindow, from: nil))
        let p = TextPosition(line: 0, column: col)
        if event.clickCount >= 3 { e.model.selectAll() }
        else if event.clickCount == 2 { e.model.select(e.model.wordRange(at: p)) }
        else { e.model.setCaret(p, extend: event.modifierFlags.contains(.shift)) }
        caretMoved()
    }

    open override func mouseDragged(with event: NSEvent) {
        // With nothing to edit, the press went on up (`mouseDown`), and so
        // does what follows it: a table's cell view's, say.
        guard let e = editor else { super.mouseDragged(with: event); return }
        e.model.setCaret(TextPosition(line: 0, column: column(at: convert(event.locationInWindow, from: nil))), extend: true)
        caretMoved()
    }

    open override func mouseUp(with event: NSEvent) {
        if editor == nil { super.mouseUp(with: event) }
    }

    /// The character boundary nearest `p` (view coordinates).
    func column(at p: NSPoint) -> Int {
        guard let tc = textCell else { return 0 }
        let f = tc.font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let text = tc.displayText(editor?.model.text ?? stringValue)
        let line = TextLine(text, font: f)
        let x0 = tc.textX(line.width, in: bounds, inset: tc._textInset)
        let offs = line.characterOffsets
        var best = 0
        var bestD = CGFloat.infinity
        for (i, o) in offs.enumerated() {
            let d = abs(x0 + o - p.x)
            if d < bestD { bestD = d; best = i }
        }
        return best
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

/// One field's editing session: the text model and the blinking caret.
@MainActor
final class FieldEditor {
    var model: TextModel
    weak var owner: NSTextField?
    /// Whether textDidBeginEditing has been posted (on the first change).
    var began = false
    var caretVisible = true
    private var timer: Timer?

    /// Jaguar's caret blink: on and off about twice a second. No reference
    /// shows motion; refcheck/caret-blink.md.
    static let blinkInterval: TimeInterval = 0.53

    init(text: String, owner: NSTextField) {
        model = TextModel(text)
        self.owner = owner
    }

    func startBlinking() {
        stopBlinking()
        caretVisible = true
        // Not Timer(timeInterval:repeats:block:), which fires at once on
        // this Foundation (PHASE3 P3.1): Timer(fire:interval:repeats:block:).
        let t = Timer(fire: Date(timeIntervalSinceNow: Self.blinkInterval), interval: Self.blinkInterval,
                      repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.blink() }
        }
        RunLoop.current.add(t, forMode: .common)
        timer = t
    }

    func stopBlinking() {
        timer?.invalidate()
        timer = nil
    }

    /// One blink: show or hide the caret (only when nothing is selected).
    func blink() {
        caretVisible.toggle()
        if model.selection.isEmpty { owner?.needsDisplay = true }
    }

    var isBlinking: Bool { timer?.isValid == true }
}
