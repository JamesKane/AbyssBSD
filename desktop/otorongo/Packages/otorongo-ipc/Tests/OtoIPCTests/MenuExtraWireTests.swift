// SPDX-License-Identifier: BSD-2-Clause

import Testing
@_spi(Otorongo) import OtoIPC

@Suite struct MenuExtraWireTests {
    private let item = MenuExtraItem(
        order: 20, title: "Wed 4:10 PM",
        image: MenuExtraImage(width: 2, height: 1, scale: 1, pixels: [1, 2, 3, 4, 5, 6, 7, 8]),
        menu: Menu("Clock", [.command(Command("view.digital", "View as Digital", summary: "digital", state: .on)),
                             .separator]),
        enablement: ["view.digital": .disabled("only one view")])

    @Test func anItemGoesOverAndBack() throws {
        let packed = try MenuExtraWire.item(item).pack()
        #expect(try MenuExtraWire.decodeItem(Msg.unpack(packed)) == item)
    }

    @Test func anImageOfTheWrongShapeOrSizeIsRefused() throws {
        for image in [MenuExtraImage(width: 2, height: 2, scale: 1, pixels: [0, 0, 0, 0]),
                      MenuExtraImage(width: 0, height: 1, scale: 1, pixels: []),
                      MenuExtraImage(width: 1, height: 23, scale: 1, pixels: .init(repeating: 0, count: 92)),
                      MenuExtraImage(width: 1, height: 1, scale: 9, pixels: [0, 0, 0, 0])] {
            var bad = item
            bad.image = image
            let m = try MenuExtraWire.item(bad)
            #expect(throws: IPCError.self) { try MenuExtraWire.decodeItem(m) }
        }
        var long = item
        long.title = String(repeating: "x", count: 65)
        let m = try MenuExtraWire.item(long)
        #expect(throws: IPCError.self) { try MenuExtraWire.decodeItem(m) }
    }

    @Test func aChoiceCarriesItsVerb() {
        #expect(MenuExtraWire.decodeChoose(MenuExtraWire.choose("volume.50")) == "volume.50")
        var other = Msg()
        other.set("method", "item")
        #expect(MenuExtraWire.decodeChoose(other) == nil)
    }
}
