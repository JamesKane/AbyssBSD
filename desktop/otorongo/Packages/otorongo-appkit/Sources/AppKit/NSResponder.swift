// SPDX-License-Identifier: BSD-2-Clause
//
// NSResponder: the responder chain (FRAMEWORKS §2.7). Natively it is also
// the root of the action tables `@Responder` writes (OtoRuntime), so its
// subclasses' `@IBAction` methods are reachable by selector.

public import OtoUndo

#if OTO_OBJC
@objc(NSResponder) @objcMembers
#endif
@MainActor
open class NSResponder: NSObject, ActionTarget {
    /// The next responder in the chain: a view's superview (or its window,
    /// for a content view); nil past the window.
    /// Not kept alive by this, as on the Mac (`unowned(unsafe)` there; weak
    /// here): a view's is its superview, and a content view's its window,
    /// which hold them.
    open weak var nextResponder: NSResponder?

    public override init() { super.init() }

    /// The root of every responder's action table.
    @MainActor open class var _otoActions: [Selector: ActionMethod] { [:] }

    // MARK: Services

    /// The object that can send `sendType` and take `returnType` for a
    /// service (NSServices.swift): a responder that is a requestor says
    /// itself, the others ask the next one. Nil types mean none sent, or
    /// none taken back.
    open func validRequestor(forSendType sendType: NSPasteboard.PasteboardType?,
                             returnType: NSPasteboard.PasteboardType?) -> Any? {
        nextResponder?.validRequestor(forSendType: sendType, returnType: returnType)
    }

    // MARK: First responder

    open var acceptsFirstResponder: Bool { false }
    open func becomeFirstResponder() -> Bool { true }
    open func resignFirstResponder() -> Bool { true }

    // MARK: Events: by default each passes up the chain.

    open func mouseDown(with event: NSEvent) { nextResponder?.mouseDown(with: event) }
    open func mouseUp(with event: NSEvent) { nextResponder?.mouseUp(with: event) }
    open func mouseDragged(with event: NSEvent) { nextResponder?.mouseDragged(with: event) }
    open func mouseMoved(with event: NSEvent) { nextResponder?.mouseMoved(with: event) }
    open func rightMouseDown(with event: NSEvent) { nextResponder?.rightMouseDown(with: event) }
    open func rightMouseUp(with event: NSEvent) { nextResponder?.rightMouseUp(with: event) }
    open func scrollWheel(with event: NSEvent) { nextResponder?.scrollWheel(with: event) }
    open func keyDown(with event: NSEvent) {
        if let next = nextResponder { next.keyDown(with: event) } else { noResponder(for: "keyDown:") }
    }
    open func keyUp(with event: NSEvent) { nextResponder?.keyUp(with: event) }
    open func flagsChanged(with event: NSEvent) { nextResponder?.flagsChanged(with: event) }

    /// Handle a key equivalent; false when this responder has none for it.
    open func performKeyEquivalent(with event: NSEvent) -> Bool { false }

    /// Nothing in the chain handled an event (Cocoa beeps for a key).
    open func noResponder(for eventSelector: Selector) {
        if eventSelector == "keyDown:" { NSApplication.shared._beep() }
    }

    // MARK: Actions

    /// Perform `action` on this responder or the first one up the chain that
    /// has it. False if none does.
    open func tryToPerform(_ action: Selector, with object: Any?) -> Bool {
        var r: NSResponder? = self
        while let current = r {
            if Actions.deliver(action, to: current, from: object) == .performed { return true }
            r = current.nextResponder
        }
        return false
    }

    /// The text view an input method types into while this responder is first: itself, or a field's editor.
    var _textInputClient: NSTextView? { nil }

    /// The undo manager of this responder or the next one up the chain that
    /// has one (a window's, in the end).
    open var undoManager: UndoManager? { nextResponder?.undoManager }

    /// Escape, and ⌘-period: Cocoa sends this up the chain.
    open func cancelOperation(_ sender: Any?) {
        if let next = nextResponder { next.cancelOperation(sender) }
    }
}
