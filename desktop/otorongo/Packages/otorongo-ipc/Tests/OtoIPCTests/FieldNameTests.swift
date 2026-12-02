// SPDX-License-Identifier: BSD-2-Clause
//
// Field names are bytes on the wire (CLAUDE.md: wire formats are parsed as
// bytes, never as `String`). A name that a `String` would fold into another
// is refused, not merged.

import Testing
@testable @_spi(Otorongo) import OtoIPC

@Suite struct FieldNameTests {
    /// A frame by hand: magic, version, then each field a bool.
    private func frame(_ fields: [([UInt8], Bool)]) -> [UInt8] {
        var out = Array("OTOM".utf8) + [Msg.version, UInt8(fields.count >> 8), UInt8(fields.count & 0xFF)]
        for (name, value) in fields {
            out += [UInt8(name.count >> 8), UInt8(name.count & 0xFF)] + name + [3, value ? 1 : 0]
        }
        return out
    }

    /// Two different invalid sequences both read as U+FFFD to a `String`: one
    /// field replaced the other, which no byte-level framing described.
    @Test func twoDifferentInvalidNamesAreNotMergedIntoOne() {
        #expect(throws: IPCError.self) { _ = try Msg.unpack(frame([([0xFF], true), ([0xFE], false)])) }
    }

    /// Canonically equivalent spellings are equal to a `String`.
    @Test func twoSpellingsOfOneNameAreNotMergedIntoOne() {
        let composed: [UInt8] = [0xC3, 0xA9]               // é
        let decomposed: [UInt8] = [0x65, 0xCC, 0x81]       // e, combining acute
        #expect(throws: IPCError.self) { _ = try Msg.unpack(frame([(composed, true), (decomposed, false)])) }
    }

    @Test func aNameIsPrintableAsciiAndNotEmpty() {
        #expect(throws: IPCError.self) { _ = try Msg.unpack(frame([([], true)])) }
        #expect(throws: IPCError.self) { _ = try Msg.unpack(frame([(Array("a b".utf8), true)])) }
        #expect(throws: IPCError.self) { _ = try Msg.unpack(frame([([0x61, 0x00], true)])) }
    }

    /// What is sent is what is read: the same rule for the sender, so a
    /// message that couldn't be read isn't made.
    @Test func aMessageWithSuchANameIsNotPackedEither() {
        var m = Msg()
        m.set("caf\u{E9}", true)
        #expect(throws: IPCError.self) { _ = try m.pack() }
    }

    @Test func ordinaryNamesAndAnExactRepeatAreAsBefore() throws {
        let m = try Msg.unpack(frame([(Array("method".utf8), true), (Array("into".utf8), true), (Array("method".utf8), false)]))
        #expect(m.fields.map(\.name) == ["method", "into"])
        #expect(m.bool("method") == false, "the later of two with the same name")
        var made = Msg()
        made.set("method", "look-up")
        made.set("x.y_z-1", UInt64(3))
        let back = try Msg.unpack(try made.pack())
        #expect(back.string("method") == "look-up" && back.uint64("x.y_z-1") == 3)
    }
}
