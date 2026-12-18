// SPDX-License-Identifier: BSD-2-Clause
//
// NSPopUpButton (PHASE3 P3.6): drawn with the verified `popup` part, its
// items and selection forwarded to the pop-up model, and its menu opened on
// a press, a choice selecting the item and sending the button's action.

import Testing
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance

@MainActor @Suite(.serialized) struct PopUpButtonTests {
    @Test(arguments: [false, true])
    func itIsThePopUpPart(_ disabled: Bool) {
        _ = freshApp()
        let b = NSPopUpButton(frame: NSRect(x: 0, y: 0, width: 140, height: 23), pullsDown: false)
        b.addItems(withTitles: ["Dollars", "Euros"])
        b.isEnabled = !disabled
        let s: DrawState = disabled ? .disabled : []
        #expect(worst(render(b), renderPart("popup", PartState(s, label: "Dollars"), 140, 23)) <= 1)
    }

    @Test func itemsAndSelectionAreThePopUpLists() {
        _ = freshApp()
        let b = NSPopUpButton(frame: NSRect(x: 0, y: 0, width: 140, height: 23), pullsDown: false)
        b.addItems(withTitles: ["Dollars", "Euros", "Yen"])
        #expect(b.itemTitles == ["Dollars", "Euros", "Yen"] && b.numberOfItems == 3)
        #expect(b.indexOfSelectedItem == 0 && b.titleOfSelectedItem == "Dollars" && b.title == "Dollars")
        b.selectItem(withTitle: "Yen")
        #expect(b.indexOfSelectedItem == 2 && b.selectedItem?.title == "Yen")
        b.selectItem(at: 1)
        #expect(b.titleOfSelectedItem == "Euros" && b.objectValue as? Int == 1)
        b.item(at: 2)?.tag = 7
        #expect(b.selectItem(withTag: 7) && b.titleOfSelectedItem == "Yen")
        b.removeItem(withTitle: "Dollars")
        #expect(b.itemTitles == ["Euros", "Yen"] && b.titleOfSelectedItem == "Yen")
        b.removeAllItems()
        #expect(b.numberOfItems == 0 && b.indexOfSelectedItem == -1 && b.titleOfSelectedItem == nil)

        let pull = NSPopUpButton(frame: .zero, pullsDown: true)
        pull.addItems(withTitles: ["Actions", "Open"])
        #expect(pull.pullsDown && pull.title == "Actions" && pull.indexOfSelectedItem == -1)
    }

    @Test func aPressOpensTheMenuAndAChoiceSelectsAndSendsTheAction() throws {
        _ = freshApp()
        OffscreenMenuSurface.opened = []
        let t = Target()
        let b = NSPopUpButton(frame: NSRect(x: 20, y: 20, width: 140, height: 23), pullsDown: false)
        b.addItems(withTitles: ["Dollars", "Euros", "Yen"])
        b.target = t
        b.action = Selector("go:")
        let w = keyWindow([b])
        NSApp.sendEvent(mouse(.leftMouseDown, NSPoint(x: 60, y: 30), in: w))
        let tracker = try #require(b.openTracker)
        #expect(OffscreenMenuSurface.opened.count == 1 && tracker.checked === b.item(at: 0))
        tracker.key(NSDownArrowFunctionKey)
        tracker.key(NSCarriageReturnCharacter)
        #expect(b.titleOfSelectedItem == "Euros" && b.openTracker == nil)
        #expect(t.log == ["go NSPopUpButton"])

        // Escape chooses nothing and sends nothing.
        NSApp.sendEvent(mouse(.leftMouseDown, NSPoint(x: 60, y: 30), in: w))
        try #require(b.openTracker).clickedOutside()
        #expect(b.titleOfSelectedItem == "Euros" && t.log.count == 1)
    }
}
