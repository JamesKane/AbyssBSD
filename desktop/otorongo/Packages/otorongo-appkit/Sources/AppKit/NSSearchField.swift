// SPDX-License-Identifier: BSD-2-Clause
//
// NSSearchField (PHASE4 S5.6), from Apple's public documentation: a text
// field with round ends (`searchfield`, measured on filemanager-2) that
// sends its action as what is typed changes. Jaguar's has no magnifier.
//
// Not here: the search and cancel buttons, recent searches, the menu
// template and its delegate. Escape doesn't clear it.
//
// **Unverified:** how long it waits before sending, when not at once
// (0.3 seconds here); its focus ring.

@_spi(Otorongo) internal import Appearance

#if OTO_OBJC
@objc(NSSearchFieldCell) @objcMembers
#endif
@MainActor
open class NSSearchFieldCell: NSTextFieldCell {
    override var _textInset: CGFloat { 11 }

    /// Send the action only when the search button is clicked or Return is
    /// pressed, not after each keystroke (Apple's page; the field acts on it).
    open var sendsWholeSearchString = false
    /// Send the action at each change, without the brief pause that lets the
    /// person type more first.
    open var sendsSearchStringImmediately = false

    open override var cellSize: NSSize { NSSize(width: super.cellSize.width + 14, height: 20) }

    open override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let editor = (controlView as? NSTextField)?.editor
        let text = editor.map { displayText($0.model.text) } ?? displayText(stringValue)
        var state: DrawState = []
        if !isEnabled { state.insert(.disabled) }
        drawPart("searchfield",
                 state: PartState(state, label: editor == nil ? text : "",
                                  placeholder: editor == nil && text.isEmpty ? (placeholderString ?? "") : ""),
                 in: cellFrame, flipped: controlView.isFlipped, context: c)
        if let editor {
            drawEditing(editor, text: text, in: cellFrame,
                        font: font ?? .systemFont(ofSize: 11), flipped: controlView.isFlipped, context: c)
        }
    }
}

#if OTO_OBJC
@objc(NSSearchField) @objcMembers
#endif
@MainActor
open class NSSearchField: NSTextField {
    open override class var cellClass: AnyClass? { NSSearchFieldCell.self }

    private var searchCell: NSSearchFieldCell? { cell as? NSSearchFieldCell }

    /// The cell's, as Apple's cover methods are.
    open var sendsSearchStringImmediately: Bool {
        get { searchCell?.sendsSearchStringImmediately ?? false }
        set { searchCell?.sendsSearchStringImmediately = newValue }
    }
    open var sendsWholeSearchString: Bool {
        get { searchCell?.sendsWholeSearchString ?? false }
        set { searchCell?.sendsWholeSearchString = newValue }
    }

    static let pause = 0.3
    private var waiting: Timer?

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        font = .systemFont(ofSize: 11)
    }

    override func edited() {
        super.edited()
        guard !sendsWholeSearchString else { return }
        waiting?.invalidate()
        waiting = nil
        if sendsSearchStringImmediately {
            send()
            return
        }
        // `Timer(fire:interval:repeats:)`: on these toolchains the shorter
        // spelling fires at once.
        let timer = Timer(fire: Date(timeIntervalSinceNow: Self.pause), interval: 0, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated { self?._sendWaiting() }
        }
        RunLoop.current.add(timer, forMode: .common)
        waiting = timer
    }

    /// The pause is over (tests call it).
    func _sendWaiting() {
        guard waiting != nil else { return }
        waiting?.invalidate()
        waiting = nil
        send()
    }

    private func send() { sendAction(action, to: target) }

    /// Leaving the field sends what was waiting to be sent: what was typed
    /// is searched for. (Return sends of itself.)
    override func endEditing(movement: NSTextMovement) {
        let due = waiting != nil && movement != .return
        waiting?.invalidate()
        waiting = nil
        super.endEditing(movement: movement)
        if due { send() }
    }

    open override func abortEditing() -> Bool {
        waiting?.invalidate()
        waiting = nil
        return super.abortEditing()
    }
}
