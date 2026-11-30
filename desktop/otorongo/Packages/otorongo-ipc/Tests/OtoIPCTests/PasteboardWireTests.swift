// SPDX-License-Identifier: BSD-2-Clause
import Testing
import OtoIPC

struct PasteboardWireTests {
    @Test func typesAndTheirNames() {
        #expect(PasteboardWire.mimeTypes(for: PasteboardWire.string).first == "text/plain;charset=utf-8")
        #expect(PasteboardWire.mimeTypes(for: "com.example.thing") == ["com.example.thing"])
        // What a GTK text selection offers, X's names among it.
        #expect(PasteboardWire.types(offering: ["TIMESTAMP", "TARGETS", "SAVE_TARGETS", "text/html", "UTF8_STRING",
                                                "text/plain", "com.example.thing", "com.example.thing"])
            == [PasteboardWire.string, "public.html", "com.example.thing"])
        #expect(PasteboardWire.types(offering: ["application/x-otorongo-source;1.2", "image/png"]) == ["public.png"])
        #expect(PasteboardWire.types(offering: ["text/uri-list"]) == [PasteboardWire.fileURL, PasteboardWire.url])
        #expect(PasteboardWire.mime(for: PasteboardWire.string, among: ["text/plain", "UTF8_STRING"]) == "UTF8_STRING")
        #expect(PasteboardWire.mime(for: "public.png", among: ["text/plain"]) == nil)
    }

    @Test func uriLists() {
        let list = Array("# a comment\r\nfile:///a\r\n\r\nhttp://example.org/b%20c\nnot a uri\r\n".utf8)
            + [0xFF, 0x00, 0x0A] + Array("file:///last".utf8)
        #expect(PasteboardWire.uris(inList: list) == ["file:///a", "http://example.org/b%20c", "file:///last"])
        #expect(PasteboardWire.uriList(["file:///a", "file:///b"]) == Array("file:///a\r\nfile:///b\r\n".utf8))
        #expect(PasteboardWire.uris(inList: []).isEmpty)
    }
}
