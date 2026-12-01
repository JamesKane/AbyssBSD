// SPDX-License-Identifier: BSD-2-Clause
import Testing
@_spi(Otorongo) import OtoIPC

struct NotifyWireTests {
    @Test func notesGoAndComeBack() throws {
        for note in [NotifyWire.Note(name: "a"),
                     .init(name: "com.example.changéd", object: "", info: [1, 2], immediately: true)] {
            let message = try #require(NotifyWire.message("post", note))
            #expect(NotifyWire.note(try Msg.unpack(message.pack())) == note)
        }
        #expect(NotifyWire.message("post", .init(name: "")) == nil)
        #expect(NotifyWire.message("post", .init(name: String(repeating: "n", count: 256))) == nil)
        #expect(NotifyWire.message("post", .init(name: "a", object: String(repeating: "o", count: 1025))) == nil)
        #expect(NotifyWire.message("post", .init(name: "a", info: Array(repeating: 0, count: 49_153))) == nil)
        #expect(NotifyWire.message("watch", name: "") == nil && NotifyWire.message("watch", name: nil) != nil)
    }

    @Test func whatIsNotANoteIsRefused() {
        func message(_ change: (inout Msg) -> Void) -> Msg {
            var m = Msg()
            change(&m)
            return m
        }
        #expect(NotifyWire.note(message { $0.set("name", bytes: [0xFF]) }) == nil, "not UTF-8")
        #expect(NotifyWire.note(message { $0.set("name", bytes: []) }) == nil)
        #expect(NotifyWire.note(message { $0.set("name", "a string field") }) == nil)
        #expect(NotifyWire.note(message { $0.set("name", bytes: [97]); $0.set("object", bytes: [0xC0]) }) == nil)
        #expect(NotifyWire.note(message { $0.set("name", bytes: [97]); $0.set("info", "x") }) == nil)
    }
}
