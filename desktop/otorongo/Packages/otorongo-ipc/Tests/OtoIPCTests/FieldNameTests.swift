// SPDX-License-Identifier: BSD-2-Clause
//
// Field names are bytes on the wire (CLAUDE.md: wire formats are parsed as
// bytes, never as `String`). A name that a `String` would fold into another
// is refused, not merged.

import Testing
#if canImport(Glibc)
import Glibc
#endif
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
    @Test func twoDifferentInvalidNamesAreTwoFields() throws {
        let m = try Msg.unpack(frame([([0xFF], true), ([0xFE], false)]))
        #expect(m.fields.count == 2, "\(m.fields.map(\.name))")
    }

    /// Canonically equivalent spellings are equal to a `String`.
    @Test func twoSpellingsOfOneNameAreTwoFields() throws {
        let composed: [UInt8] = [0xC3, 0xA9]               // é
        let decomposed: [UInt8] = [0x65, 0xCC, 0x81]       // e, combining acute
        let m = try Msg.unpack(frame([(composed, true), (decomposed, false)]))
        #expect(m.fields.count == 2)
    }

    /// The same bytes twice is a repeat: the later replaces the earlier, in
    /// place, as before (the wire fixtures' `duplicate-name`).
    @Test func theSameBytesTwiceIsOneFieldAndTheLaterWins() throws {
        let m = try Msg.unpack(frame([(Array("a".utf8), true), (Array("b".utf8), true), (Array("a".utf8), false)]))
        #expect(m.fields.map(\.name) == ["a", "b"])
        #expect(m.bool("a") == false)
    }

    /// Descriptors named by a field are not lost to a field that merely reads
    /// like it: both arrive, and each is the message's to close.
    @Test func aFdFieldIsNotReplacedByAnotherNameThatReadsTheSame() throws {
        var out = Array("OTOM".utf8) + [Msg.version, 0, 2]
        out += [0, 1, 0xFF, 5, 0]                         // name FF, fd #0
        out += [0, 1, 0xFE, 5, 1]                         // name FE, fd #1
        let (a, b) = try IPC.socketPair()
        defer { close(b) }
        var m = try Msg.unpack(out, fds: [a, dup(a)])
        #expect(m.fields.count == 2)
        m.closeFDs()
    }
}
