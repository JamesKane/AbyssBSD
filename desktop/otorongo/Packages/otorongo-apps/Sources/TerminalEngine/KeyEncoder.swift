// SPDX-License-Identifier: BSD-2-Clause
//
// Adapted from ADE's de/terminal (e329b0c2^, SALVAGE), changed to take
// Cocoa's characters (function keys in 0xF700…, as `NSEvent` reports them)
// instead of X11 keysyms.
//
// KeyEncoder — a key press into the bytes a terminal sends (PHASE5 T5).
//
// xterm's encodings, which is what `TERM=xterm-256color` tells a program to
// expect: text as UTF-8; Control folds a letter to its C0 byte; Option is Meta
// and prefixes ESC (the Mac Terminal setting "use Option as Meta key", on,
// because a shell's word motions need it); cursor keys are `CSI A` or, when the
// program asked for application mode (DECCKM — vi and less do), `SS3 A`; a
// modified cursor or function key is xterm's `CSI 1;<m>A`. Backspace sends DEL
// (0x7F), the tty's erase character on both FreeBSD and Linux.
//
// Keys the application keeps — Command chords — never get here. Pure.

public struct KeyEncoder: Sendable {
    public struct Modifiers: OptionSet, Sendable {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let shift = Modifiers(rawValue: 1)
        public static let option = Modifiers(rawValue: 2)
        public static let control = Modifiers(rawValue: 4)
    }

    /// Cocoa's function-key characters.
    public enum Key {
        public static let up: UInt32 = 0xF700, down: UInt32 = 0xF701, left: UInt32 = 0xF702, right: UInt32 = 0xF703
        public static let f1: UInt32 = 0xF704                         // …F12 = 0xF70F
        public static let insert: UInt32 = 0xF727, delete: UInt32 = 0xF728
        public static let home: UInt32 = 0xF729, end: UInt32 = 0xF72B
        public static let pageUp: UInt32 = 0xF72C, pageDown: UInt32 = 0xF72D
    }

    /// The bytes for a key press. `characters` is what the key types (a
    /// function key's private-use character, `\r`, `\t`, `\u{7F}` for the
    /// Backspace key, `\u{19}` for Shift-Tab, `\u{1B}`), `unmodified` the same
    /// without Control's folding, and `appCursor` the screen's DECCKM. Empty
    /// for a key that sends nothing.
    public static func encode(characters: String, unmodified: String? = nil, mods: Modifiers,
                              appCursor: Bool) -> [UInt8] {
        let esc: UInt8 = 0x1B
        let m = xtermModifier(mods)
        func csi(_ final: String) -> [UInt8] { Array("\u{1B}[\(final)".utf8) }
        func cursor(_ c: Character) -> [UInt8] {
            if m > 1 { return Array("\u{1B}[1;\(m)\(c)".utf8) }
            return Array((appCursor ? "\u{1B}O\(c)" : "\u{1B}[\(c)").utf8)
        }
        func tilde(_ n: Int) -> [UInt8] { m > 1 ? csi("\(n);\(m)~") : csi("\(n)~") }
        func meta(_ b: [UInt8]) -> [UInt8] { mods.contains(.option) ? [esc] + b : b }

        // With Control held a toolkit may hand over no characters at all (a
        // control character is not text): the unmodified one is what Control folds.
        let characters = characters.isEmpty && mods.contains(.control) ? (unmodified ?? "") : characters
        guard let first = characters.unicodeScalars.first else { return [] }
        switch first.value {
        case Key.up: return cursor("A")
        case Key.down: return cursor("B")
        case Key.right: return cursor("C")
        case Key.left: return cursor("D")
        case Key.home: return cursor("H")
        case Key.end: return cursor("F")
        case Key.insert: return tilde(2)
        case Key.delete: return tilde(3)
        case Key.pageUp: return tilde(5)
        case Key.pageDown: return tilde(6)
        case Key.f1...(Key.f1 + 3):                                  // F1–F4: SS3 P…S
            let c = Character(Unicode.Scalar(UInt8(0x50) + UInt8(first.value - Key.f1)))
            return m > 1 ? Array("\u{1B}[1;\(m)\(c)".utf8) : Array("\u{1B}O\(c)".utf8)
        case (Key.f1 + 4)...(Key.f1 + 11):                           // F5–F12
            let codes = [15, 17, 18, 19, 20, 21, 23, 24]
            return tilde(codes[Int(first.value - Key.f1 - 4)])
        case 0xF700...0xF8FF: return []                              // a function key with no encoding
        case 0x7F, 0x08: return meta(mods.contains(.control) ? [0x08] : [0x7F])
        case 0x0D: return meta([0x0D])      // (not 0x03: that is Control-C; keypad Enter arrives as "\r")
        case 0x09: return mods.contains(.shift) ? csi("Z") : meta([0x09])
        case 0x19: return csi("Z")
        case 0x1B: return meta([esc])
        default: break
        }

        // With Control held, the toolkit may hand over the control character
        // already, or none at all; the unmodified character is what Control folds.
        var bytes = Array(characters.utf8)
        if mods.contains(.control) {
            let plain = Array((unmodified ?? characters).utf8)
            if plain.count == 1, let c = control(plain[0]) { bytes = [c] }
        }
        return meta(bytes)
    }

    /// Control folds `@A–Z[\]^_` (and lower case, and space) to 0x00–0x1F, and
    /// `?` to DEL — the VT100's table.
    static func control(_ b: UInt8) -> UInt8? {
        switch b {
        case 0x40...0x5F: return b - 0x40
        case 0x61...0x7A: return b - 0x60
        case 0x20, 0x32: return 0x00                                   // Ctrl-Space, Ctrl-2: NUL
        case 0x33...0x37: return b - 0x33 + 0x1B                       // Ctrl-3…7: ESC FS GS RS US
        case 0x38, 0x3F: return 0x7F                                   // Ctrl-8, Ctrl-?: DEL
        case 0x2F: return 0x1F                                         // Ctrl-/: US
        default: return nil
        }
    }

    /// xterm's modifier parameter: 1 + shift(1) + alt(2) + ctrl(4).
    static func xtermModifier(_ m: Modifiers) -> Int {
        1 + (m.contains(.shift) ? 1 : 0) + (m.contains(.option) ? 2 : 0) + (m.contains(.control) ? 4 : 0)
    }
}
