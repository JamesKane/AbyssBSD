// SPDX-License-Identifier: BSD-2-Clause
//
// What a text field tells an input method, and what an input method tells
// it (PHASE5 T1): the seam between NSTextView and a backend that speaks
// text-input v3 (WaylandClient/TextInput.swift). The offscreen backend
// records the first and lets a test send the second.

/// What the focused text field says about itself.
@_spi(Otorongo)
public struct _TextInputRequest: Equatable, Sendable {
    public enum Purpose: Sendable { case normal, multiline, password }
    /// The text around the caret and where the caret and the selection's other end are in it (UTF-8 bytes).
    public var surrounding: String
    public var cursor: Int
    public var anchor: Int
    /// The caret in the window's base coordinates (points, y up).
    public var cursorRect: NSRect
    public var purpose: Purpose
    public init(surrounding: String, cursor: Int, anchor: Int, cursorRect: NSRect, purpose: Purpose) {
        self.surrounding = surrounding; self.cursor = cursor; self.anchor = anchor
        self.cursorRect = cursorRect; self.purpose = purpose
    }
}

/// What the input method asked for (applied together, in this order: take
/// back the old preedit; delete around the caret; insert the commit; show
/// the new preedit).
@_spi(Otorongo)
public struct _TextInputBatch: Equatable, Sendable {
    public var commit: String?
    public var deleteBefore: Int
    public var deleteAfter: Int
    public var preedit: String?
    /// UTF-8 byte offsets in the preedit; negative hides the cursor.
    public var cursorBegin: Int
    public var cursorEnd: Int
    /// False when the input method answered a state that has changed since:
    /// what it says about the text around the caret is then not applied.
    public var isCurrent: Bool
    public init(commit: String? = nil, deleteBefore: Int = 0, deleteAfter: Int = 0, preedit: String? = nil,
                cursorBegin: Int = -1, cursorEnd: Int = -1, isCurrent: Bool = true) {
        self.commit = commit; self.deleteBefore = deleteBefore; self.deleteAfter = deleteAfter
        self.preedit = preedit; self.cursorBegin = cursorBegin; self.cursorEnd = cursorEnd; self.isCurrent = isCurrent
    }
}

extension NSWindow {
    /// Tell the backend what is being edited (or that nothing is), when this window has the keyboard.
    func _syncTextInput() {
        let client = isKeyWindow ? firstResponder?._textInputClient : nil
        _sendTextInput(client?._textInputRequest(in: self))
    }

    /// An input method's batch for the key window's text field.
    func _applyTextInput(_ batch: _TextInputBatch) {
        guard isKeyWindow, let c = firstResponder?._textInputClient else { return }
        c._applyTextInput(batch)
        _syncTextInput()
    }
}

extension NSApplication {
    /// The input method's batch, from a backend; it goes to the key window.
    @_spi(Otorongo) public func _textInputBatch(_ batch: _TextInputBatch) {
        keyWindow?._applyTextInput(batch)
    }
}
