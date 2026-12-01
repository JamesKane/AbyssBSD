// SPDX-License-Identifier: BSD-2-Clause
import Testing
@_spi(Otorongo) import OtoIPC

struct PasteboardServiceTests {
    @Test func typeLists() {
        let types = ["public.utf8-plain-text", "text/plain;charset=utf-8"]
        #expect(PasteboardService.types(PasteboardService.pack(types: types)) == types)
        #expect(PasteboardService.types([]) == [] && PasteboardService.pack(types: []) == [])
        #expect(PasteboardService.types(Array("no end".utf8)) == nil)
        #expect(PasteboardService.types([0]) == nil, "an empty name")
        #expect(PasteboardService.types(Array("a".utf8) + [0, 0]) == nil)
        #expect(PasteboardService.types([0xC3, 0xA9, 0]) == nil && PasteboardService.types([10, 0]) == nil)
        #expect(PasteboardService.types(Array(repeating: 97, count: 256) + [0]) == nil)
        #expect(PasteboardService.types(Array(Array(repeating: [97, 0], count: 65).joined())) == nil)
        #expect(PasteboardService.pack(types: ["", "ok", "né"]) == Array("ok".utf8) + [0])
    }
}
