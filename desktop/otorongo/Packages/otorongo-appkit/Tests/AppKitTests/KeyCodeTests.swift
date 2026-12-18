// SPDX-License-Identifier: BSD-2-Clause
//
// What the window system's keys become in Cocoa's terms.

@_spi(Otorongo) @testable import AppKit
import Testing

@MainActor
@Suite struct KeyCodeTests {
    /// The window system leaves control characters out of a key's text, so
    /// Control-D arrives with none; Cocoa's `characters` for it is ^D
    /// itself (a terminal needs it: found by T5's real-session run, where the
    /// chord never reached the application at all).
    @Test func controlFoldsALetterToItsControlCharacter() {
        #expect(KeyCodes.control("d", held: true) == "\u{04}")
        #expect(KeyCodes.control("C", held: true) == "\u{03}")
        #expect(KeyCodes.control("[", held: true) == "\u{1B}")
        #expect(KeyCodes.control("d", held: false) == nil, "only when Control is held")
        #expect(KeyCodes.control("1", held: true) == nil, "and only for the keys Control folds")
        #expect(KeyCodes.control("dd", held: true) == nil)
    }
}
