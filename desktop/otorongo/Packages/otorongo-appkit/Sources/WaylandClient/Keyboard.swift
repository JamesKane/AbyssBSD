// SPDX-License-Identifier: BSD-2-Clause
//
// Keyboard translation through xkbcommon. From ADE's `surface/Keyboard.swift`
// (381a0bc4), relicensed BSD-2-Clause by the owner.
//
// wl_keyboard delivers raw evdev keycodes, a keymap over a descriptor and a
// running modifier mask; xkbcommon turns them into keysyms and UTF-8 text.
// Lessons kept (ADE HANDOFF §2.8, §2.23): keycodes are evdev + 8; the keymap
// is mapped MAP_PRIVATE (it may be sealed); every `modifiers` event is fed
// in; modifiers are read by their literal XKB names, and Command is Mod4.

import Foundation
import CXkb

/// The modifiers held when a key event fired. `command` is the Logo key,
/// where the Mac's Command lives on PC keyboards.
public struct KeyModifiers: OptionSet, Sendable, Hashable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }

    public static let shift    = KeyModifiers(rawValue: 1 << 0)
    public static let control  = KeyModifiers(rawValue: 1 << 1)
    public static let option   = KeyModifiers(rawValue: 1 << 2)
    public static let command  = KeyModifiers(rawValue: 1 << 3)
    public static let capsLock = KeyModifiers(rawValue: 1 << 4)
}

/// One key transition, resolved to a keysym and its text.
public struct KeyEvent: Sendable, Equatable {
    /// The evdev key code (`wl_keyboard.key`), which is what Cocoa's
    /// `keyCode` maps from.
    public let keycode: UInt32
    /// The layout-resolved XKB keysym.
    public let keysym: UInt32
    /// The text the key produces with the current modifiers; empty for keys
    /// that produce none (arrows, Backspace, function keys).
    public let text: String
    /// The text the key produces with no modifiers but Shift and Caps Lock
    /// ignored too: Cocoa's `charactersIgnoringModifiers`, for key equivalents.
    public let unmodifiedText: String
    public let pressed: Bool
    public let modifiers: KeyModifiers
    /// A repeat generated while the key is held (Cocoa's `isARepeat`).
    public let isRepeat: Bool

    public init(keycode: UInt32 = 0, keysym: UInt32, text: String, unmodifiedText: String = "",
                pressed: Bool, modifiers: KeyModifiers = [], isRepeat: Bool = false) {
        self.keycode = keycode; self.keysym = keysym; self.text = text
        self.unmodifiedText = unmodifiedText; self.pressed = pressed
        self.modifiers = modifiers; self.isRepeat = isRepeat
    }

    /// The same event, marked as a repeat.
    func repeated() -> KeyEvent {
        KeyEvent(keycode: keycode, keysym: keysym, text: text, unmodifiedText: unmodifiedText,
                 pressed: true, modifiers: modifiers, isRepeat: true)
    }
}

/// The non-text keysyms a toolkit reacts to (X11 keysym values).
public enum KeySym {
    public static let space: UInt32     = 0x0020
    public static let backspace: UInt32 = 0xff08
    public static let tab: UInt32       = 0xff09
    public static let backTab: UInt32   = 0xfe20  // ISO_Left_Tab: Shift-Tab
    public static let enter: UInt32     = 0xff0d
    public static let keypadEnter: UInt32 = 0xff8d
    public static let escape: UInt32    = 0xff1b
    public static let delete: UInt32    = 0xffff
    public static let home: UInt32      = 0xff50
    public static let left: UInt32      = 0xff51
    public static let up: UInt32        = 0xff52
    public static let right: UInt32     = 0xff53
    public static let down: UInt32      = 0xff54
    public static let pageUp: UInt32    = 0xff55
    public static let pageDown: UInt32  = 0xff56
    public static let end: UInt32       = 0xff57
}

/// When a held key repeats: `delay` before the first, then `rate` a second.
/// Pure, so it is tested without a compositor (ADE HANDOFF §2.14, §2.22:
/// only the last key repeats; no burst after a stall).
public struct RepeatSchedule: Sendable, Equatable {
    public var rate: Int32 = 0          // keys a second; 0 disables repeat
    public var delayMs: Int32 = 0
    /// The held key and when its next repeat is due (monotonic ms).
    public private(set) var held: (keycode: UInt32, dueMs: Int64)?

    public init(rate: Int32 = 0, delayMs: Int32 = 0) { self.rate = rate; self.delayMs = delayMs }

    public static func == (a: RepeatSchedule, b: RepeatSchedule) -> Bool {
        a.rate == b.rate && a.delayMs == b.delayMs && a.held?.keycode == b.held?.keycode && a.held?.dueMs == b.held?.dueMs
    }

    var intervalMs: Int64 { max(Int64(1000 / max(rate, 1)), 1) }

    /// A key went down at `nowMs`; `repeats` is whether the keymap repeats it.
    public mutating func press(_ keycode: UInt32, repeats: Bool, nowMs: Int64) {
        held = rate > 0 && repeats ? (keycode, nowMs + Int64(delayMs)) : nil
    }

    /// A key went up: only the held key's release stops repeating.
    public mutating func release(_ keycode: UInt32) {
        if held?.keycode == keycode { held = nil }
    }

    /// Focus left: nothing repeats into a window that lost the keyboard.
    public mutating func cancel() { held = nil }

    /// Milliseconds until the next repeat is due, or nil when none is.
    public func timeoutMs(nowMs: Int64) -> Int64? {
        held.map { max(0, $0.dueMs - nowMs) }
    }

    /// How many repeats are due at `nowMs` (at most one per call: after a
    /// stall the next one is a whole interval away, never a burst).
    public mutating func due(nowMs: Int64) -> Int {
        guard var h = held, rate > 0, nowMs >= h.dueMs else { return 0 }
        h.dueMs += intervalMs
        if h.dueMs <= nowMs { h.dueMs = nowMs + intervalMs }
        held = h
        return 1
    }
}

/// The xkb context, the compositor's keymap and the live modifier state.
@safe // owns its xkb context, keymap and states, released in deinit; they are private
public final class KeyboardState {
    private let context: OpaquePointer
    private var keymap: OpaquePointer?
    private var state: OpaquePointer?
    /// What Shift/Caps-free text a key gives: a second state, never fed
    /// modifiers.
    private var plainState: OpaquePointer?

    public init?() {
        guard let ctx = unsafe xkb_context_new(XKB_CONTEXT_NO_FLAGS) else { return nil }
        unsafe context = unsafe ctx
    }

    deinit {
        if let state = unsafe state { unsafe xkb_state_unref(state) }
        if let plainState = unsafe plainState { unsafe xkb_state_unref(plainState) }
        if let keymap = unsafe keymap { unsafe xkb_keymap_unref(keymap) }
        unsafe xkb_context_unref(context)
    }

    public var hasKeymap: Bool { unsafe keymap != nil }

    /// Load the keymap the compositor sent (`wl_keyboard.keymap`): format 1
    /// is text v1; `size` includes the terminating NUL. Always closes `fd`.
    func loadKeymap(fd: Int32, size: UInt32, format: UInt32) {
        defer { close(fd) }
        guard format == 1, size > 0 else { return }
        let len = Int(size)
        guard let map = unsafe mmap(nil, len, PROT_READ, MAP_PRIVATE, fd, 0),
              unsafe map != UnsafeMutableRawPointer(bitPattern: -1) else { return }
        defer { unsafe munmap(map, len) }
        // The text ends at the first NUL; never read past the mapping.
        let bytes = unsafe UnsafeRawBufferPointer(start: map, count: len)
        let end = unsafe bytes.firstIndex(of: 0) ?? len
        unsafe loadKeymap(text: Array(bytes[0..<end]))
    }

    /// Load a text-v1 keymap from bytes.
    @discardableResult
    public func loadKeymap(text: [UInt8]) -> Bool {
        var z = text; z.append(0)
        let km: OpaquePointer? = unsafe z.withUnsafeBufferPointer {
            unsafe $0.withMemoryRebound(to: CChar.self) {
                unsafe xkb_keymap_new_from_string(context, $0.baseAddress, XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS)
            }
        }
        guard let km = unsafe km, let st = unsafe xkb_state_new(km), let plain = unsafe xkb_state_new(km) else { return false }
        if let state = unsafe state { unsafe xkb_state_unref(state) }
        if let plainState = unsafe plainState { unsafe xkb_state_unref(plainState) }
        if let keymap = unsafe keymap { unsafe xkb_keymap_unref(keymap) }
        unsafe keymap = unsafe km; unsafe state = unsafe st; unsafe plainState = unsafe plain
        return true
    }

    /// A keymap compiled from RMLVO names (tests, and a compositor that sends
    /// none): e.g. layout "us".
    @discardableResult
    public func loadKeymap(layout: String, variant: String = "", options: String = "") -> Bool {
        let km: OpaquePointer? = unsafe "evdev".withCString { rules in
            unsafe "pc105".withCString { model in
                unsafe layout.withCString { l in
                    unsafe variant.withCString { v in
                        unsafe options.withCString { o in
                            var names = unsafe xkb_rule_names(rules: rules, model: model, layout: l, variant: v, options: o)
                            return unsafe xkb_keymap_new_from_names(context, &names, XKB_KEYMAP_COMPILE_NO_FLAGS)
                        }
                    }
                }
            }
        }
        guard let km = unsafe km, let text = unsafe xkb_keymap_get_as_string(km, XKB_KEYMAP_FORMAT_TEXT_V1) else {
            if let km = unsafe km { unsafe xkb_keymap_unref(km) }
            return false
        }
        defer { unsafe free(text); unsafe xkb_keymap_unref(km) }
        return unsafe loadKeymap(text: Array(UnsafeRawBufferPointer(start: text, count: strlen(text))))
    }

    /// Whether the keymap marks the key as auto-repeating.
    public func keyRepeats(evdev: UInt32) -> Bool {
        guard let keymap = unsafe keymap else { return false }
        return unsafe xkb_keymap_key_repeats(keymap, evdev + 8) != 0
    }

    /// Track the mask from `wl_keyboard.modifiers`.
    public func updateModifiers(depressed: UInt32, latched: UInt32, locked: UInt32, group: UInt32) {
        guard let state = unsafe state else { return }
        unsafe xkb_state_update_mask(state, depressed, latched, locked, 0, 0, group)
        // The plain state follows the layout group only.
        if let plainState = unsafe plainState { unsafe xkb_state_update_mask(plainState, 0, 0, 0, 0, 0, group) }
    }

    /// Feed a key through xkb directly, for tests and for a stand-in
    /// keyboard: updates the modifier state as a real key would.
    public func updateKey(evdev: UInt32, pressed: Bool) {
        guard let state = unsafe state else { return }
        unsafe xkb_state_update_key(state, evdev + 8, pressed ? XKB_KEY_DOWN : XKB_KEY_UP)
    }

    public func currentModifiers() -> KeyModifiers {
        guard let state = unsafe state else { return [] }
        func active(_ name: String) -> Bool {
            unsafe name.withCString { unsafe xkb_state_mod_name_is_active(state, $0, XKB_STATE_MODS_EFFECTIVE) > 0 }
        }
        var m: KeyModifiers = []
        if active("Shift") { m.insert(.shift) }
        if active("Control") { m.insert(.control) }
        if active("Mod1") { m.insert(.option) }
        if active("Mod4") { m.insert(.command) }
        if active("Lock") { m.insert(.capsLock) }
        return m
    }

    /// Resolve `wl_keyboard.key`'s evdev code into a KeyEvent.
    public func event(evdev: UInt32, pressed: Bool) -> KeyEvent? {
        guard let state = unsafe state, let plainState = unsafe plainState else { return nil }
        let code = evdev + 8
        let sym = unsafe xkb_state_key_get_one_sym(state, code)
        return unsafe KeyEvent(keycode: evdev, keysym: sym, text: Self.text(state, code),
                        unmodifiedText: Self.text(plainState, code), pressed: pressed,
                        modifiers: currentModifiers())
    }

    /// The key's UTF-8 in `state`, with control characters dropped (Return,
    /// Backspace and Escape report text too; the keysym says what they are).
    private static func text(_ state: OpaquePointer, _ code: UInt32) -> String {
        var buf = [CChar](repeating: 0, count: 32)
        let n = unsafe buf.withUnsafeMutableBufferPointer { unsafe Int(xkb_state_key_get_utf8(state, code, $0.baseAddress, 32)) }
        guard n > 0, n < 32 else { return "" }
        let bytes = buf[0..<n].map { UInt8(bitPattern: $0) }
        guard let first = bytes.first, first >= 0x20, first != 0x7f else { return "" }
        return String(decoding: bytes, as: UTF8.self)
    }
}
