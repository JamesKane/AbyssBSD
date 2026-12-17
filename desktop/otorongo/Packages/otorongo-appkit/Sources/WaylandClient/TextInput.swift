// SPDX-License-Identifier: BSD-2-Clause
//
// text-input v3, client side (PHASE5 T1): how an input method (a compose
// key, a Chinese or Japanese engine, an on-screen keyboard) talks to a text
// field. The compositor relays it to the input method (the WindowServer's
// text-input ↔ input-method-v2 relay, PHASE2).
//
// The protocol is double-buffered on both sides. The client says what it is
// editing (`enable`, the text around the caret, where the caret is, what the
// field is for) and sends `commit`; the input method's requests accumulate
// and are applied together when `done` arrives:
//
//   1. replace the preedit shown so far with nothing,
//   2. delete the surrounding text asked for (in UTF-8 bytes, from the caret),
//   3. insert the committed string,
//   4. show the new preedit (the cursor in it in UTF-8 bytes; -1 hides it).
//
// `done`'s serial is the number of `commit`s the compositor had seen when it
// sent it; when it is not ours, the input method answered a state that has
// since changed, and what it says about the text around the caret may no
// longer fit: only the preedit and the commit are applied then, as the
// protocol advises.

import Foundation
import CWaylandProtocols

/// What the input method asked for, to be applied in the order above.
public struct TextInputBatch: Sendable, Equatable {
    public var commit: String?
    public var deleteBefore: UInt32 = 0
    public var deleteAfter: UInt32 = 0
    /// The preedit and the cursor in it (UTF-8 byte offsets; -1, -1 for none).
    public var preedit: String?
    public var cursorBegin: Int32 = -1
    public var cursorEnd: Int32 = -1
    /// Whether the compositor answered our latest `commit`.
    public var isCurrent = true
    public init() {}
}

/// What the focused field is for (`set_content_type`).
public struct TextInputContent: Sendable, Equatable {
    public var hint: UInt32
    public var purpose: UInt32
    public init(hint: UInt32 = 0, purpose: UInt32 = 0) { self.hint = hint; self.purpose = purpose }
    public static let normal = TextInputContent()
    public static let multiline = TextInputContent(hint: 0x200)
    public static let password = TextInputContent(hint: 0x40 | 0x80, purpose: 8)
}

/// The field's state to tell the input method.
public struct TextInputState: Sendable, Equatable {
    /// The text around the caret (at most `maxSurroundingBytes`).
    public var surrounding: String
    /// Byte offsets of the caret and the selection's other end within `surrounding`.
    public var cursor: Int32
    public var anchor: Int32
    /// The caret's rectangle in the surface's coordinates (points, y down).
    public var cursorRect: CGRect
    public var content: TextInputContent
    public init(surrounding: String, cursor: Int32, anchor: Int32, cursorRect: CGRect, content: TextInputContent) {
        self.surrounding = surrounding; self.cursor = cursor; self.anchor = anchor
        self.cursorRect = cursorRect; self.content = content
    }
    /// The protocol's limit for `set_surrounding_text`.
    public static let maxSurroundingBytes = 4000
}

@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class TextInput {
    let proxy: OpaquePointer
    unowned let display: Display
    /// The number of `commit`s sent: what `done` answers.
    private(set) var commits: UInt32 = 0
    private var pending = TextInputBatch()
    private(set) public var isEnabled = false
    /// Whether the compositor has put its text input on one of our surfaces.
    public private(set) var hasFocus = false
    /// The input method's batch, once `done`.
    public var onBatch: ((TextInputBatch) -> Void)?
    /// The compositor gave our surface to the input method, or took it back.
    public var onFocus: ((Bool) -> Void)?
    private var last: TextInputState?

    init?(display: Display, manager: OpaquePointer, seat: OpaquePointer) {
        guard let p = unsafe zwp_text_input_manager_v3_get_text_input(manager, seat) else { return nil }
        self.display = display
        unsafe proxy = unsafe p
        unsafe wcAttach(p, display.listeners.shared("zwp_text_input_v3", Self.listener), unsafe Unmanaged.passUnretained(self).toOpaque())
    }

    deinit { unsafe zwp_text_input_v3_destroy(proxy) }

    private static func listener() -> zwp_text_input_v3_listener {
        var l = zwp_text_input_v3_listener()
        unsafe l.enter = { data, _, _ in
            guard let data = unsafe data else { return }
            let t = unsafe Unmanaged<TextInput>.fromOpaque(data).takeUnretainedValue()
            t.hasFocus = true
            t.onFocus?(true)
        }
        unsafe l.leave = { data, _, _ in
            guard let data = unsafe data else { return }
            let t = unsafe Unmanaged<TextInput>.fromOpaque(data).takeUnretainedValue()
            t.hasFocus = false
            t.pending = TextInputBatch()
            t.onFocus?(false)
        }
        unsafe l.preedit_string = { data, _, text, begin, end in
            guard let data = unsafe data else { return }
            let t = unsafe Unmanaged<TextInput>.fromOpaque(data).takeUnretainedValue()
            t.pending.preedit = unsafe text.map { unsafe String(cString: $0) }
            t.pending.cursorBegin = begin
            t.pending.cursorEnd = end
        }
        unsafe l.commit_string = { data, _, text in
            guard let data = unsafe data else { return }
            let t = unsafe Unmanaged<TextInput>.fromOpaque(data).takeUnretainedValue()
            t.pending.commit = unsafe text.map { unsafe String(cString: $0) }
        }
        unsafe l.delete_surrounding_text = { data, _, before, after in
            guard let data = unsafe data else { return }
            let t = unsafe Unmanaged<TextInput>.fromOpaque(data).takeUnretainedValue()
            t.pending.deleteBefore = before
            t.pending.deleteAfter = after
        }
        unsafe l.done = { data, _, serial in
            guard let data = unsafe data else { return }
            let t = unsafe Unmanaged<TextInput>.fromOpaque(data).takeUnretainedValue()
            var batch = t.pending
            t.pending = TextInputBatch()
            batch.isCurrent = serial == t.commits
            t.onBatch?(batch)
        }
        unsafe l.action = { _, _, _, _ in }
        unsafe l.language = { _, _, _ in }
        return l
    }

    // MARK: Requests

    /// Start (or restart) editing with `state`.
    public func enable(_ state: TextInputState) {
        unsafe zwp_text_input_v3_enable(proxy)
        isEnabled = true
        last = nil
        send(state)
    }

    /// Stop: the field lost the keyboard focus.
    public func disable() {
        guard isEnabled else { return }
        unsafe zwp_text_input_v3_disable(proxy)
        isEnabled = false
        last = nil
        commit()
    }

    /// The text, the caret or the field changed.
    public func update(_ state: TextInputState) {
        guard isEnabled, state != last else { return }
        send(state)
    }

    private func send(_ s: TextInputState) {
        unsafe s.surrounding.withCString { unsafe zwp_text_input_v3_set_surrounding_text(proxy, $0, s.cursor, s.anchor) }
        // The change came from the application, not from the input method.
        unsafe zwp_text_input_v3_set_text_change_cause(proxy, UInt32(ZWP_TEXT_INPUT_V3_CHANGE_CAUSE_OTHER.rawValue))
        unsafe zwp_text_input_v3_set_content_type(proxy, s.content.hint, s.content.purpose)
        let r = s.cursorRect
        unsafe zwp_text_input_v3_set_cursor_rectangle(proxy, Int32(r.minX.rounded(.down)), Int32(r.minY.rounded(.down)),
                                                      Int32(max(1, r.width).rounded(.up)), Int32(max(1, r.height).rounded(.up)))
        last = s
        commit()
    }

    private func commit() {
        unsafe zwp_text_input_v3_commit(proxy)
        commits &+= 1
    }
}
