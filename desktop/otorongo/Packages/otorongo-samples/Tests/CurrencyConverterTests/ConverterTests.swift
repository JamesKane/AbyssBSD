// SPDX-License-Identifier: BSD-2-Clause
//
// The sample's arithmetic and wiring, with no window: Converter reads the
// rate and the dollars and writes the amount; the app delegate's form has
// its fields, default button and menus. The running app is tested under
// the WindowServer in otorongo-integration (SampleTests).

import Testing
import AppKit
@testable import CurrencyConverter

@MainActor @Suite struct ConverterTests {
    @Test func convertMultipliesWithTwoDecimals() {
        let c = Converter()
        c.rateField = NSTextField(frame: .zero)
        c.dollarsField = NSTextField(frame: .zero)
        c.amountField = NSTextField(frame: .zero)
        c.rateField.stringValue = "0.92"
        c.dollarsField.stringValue = "250"
        c.convert(nil)
        #expect(c.amountField.stringValue == "230.00")
    }

    @Test func theMenusHaveJaguarsItemsAndKeys() {
        let menu = AppDelegate().makeMainMenu()
        #expect(menu.items.map(\.title) == ["CurrencyConverter", "Edit", "Window"])
        let edit = menu.items[1].submenu!
        #expect(edit.items.map(\.keyEquivalent) == ["x", "c", "v", "a"])
        #expect(edit.items.allSatisfy { $0.target == nil }, "Edit goes up the responder chain")
        let app = menu.items[0].submenu!
        #expect(app.items.last?.keyEquivalent == "q")
    }
}
