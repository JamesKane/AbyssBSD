// SPDX-License-Identifier: BSD-2-Clause
//
// One application's menus in the bar (PHASE4 S2.3), with the test answering
// for the application.

import Testing
import Foundation
@_spi(Otorongo) import OtoIPC
@testable @_spi(Otorongo) import AppKit
@testable import MenuBarCore

extension Bar {
@MainActor @Suite struct MirrorTests {
    @Test func aMenuIsMirroredWithItsRowsKeysMarksAndEnablement() {
        _ = barWindow()
        let m = MenuMirror.make(fileMenu(state: .mixed), ["new:": .disabled("not now")])
        #expect(m.title == "File" && !m.autoenablesItems && m.items.count == 3)
        let new = m.items[0], recent = m.items[2]
        #expect(MenuMirror.verb(of: new) == "new:" && new.action == nil)
        #expect(new.keyEquivalent == "n" && new.keyEquivalentModifierMask == .command)
        #expect(new.state == .mixed && !new.isEnabled)
        #expect(m.items[1].isSeparatorItem)
        #expect(recent.title == "Recent" && recent.isEnabled && recent.submenu?.autoenablesItems == false)
        #expect(recent.submenu?.items.map(\.title) == ["Notes"])
        #expect(recent.submenu?.items[0].isEnabled == true, "enabled unless the application says not")
    }

    /// What AppKit exports from a mirrored item is the key it was made from.
    @Test func everyKeySurvivesTheRoundTrip() {
        _ = barWindow()
        let keys: [KeyEquivalent.Key] = [.character("s"), .backspace, .forwardDelete, .up, .down, .left, .right,
                                         .enter, .escape, .tab]
        for key in keys {
            let wanted = KeyEquivalent(key, [.command, .shift, .option, .control])
            let item = MenuMirror.make(Menu("m", [.command(Command("a:", "A", key: wanted, summary: "A"))]), [:]).items[0]
            #expect(MenuExport.key(item) == wanted, "\(key)")
        }
    }
}

@MainActor @Suite struct AppMenusTests {
    private func started(_ calls: FakeCalls) -> AppMenus {
        _ = barWindow()
        let menus = AppMenus(address: "menus.writer.1", calls: calls)
        menus.start()
        calls.subscribed()
        return menus
    }

    /// A ⌘ key pressed with no window finds its item as AppKit would
    /// (the keysym is what was typed; the numbers are the shell protocol's).
    @Test func aKeyFindsTheItemItIsTheEquivalentOf() {
        let calls = FakeCalls()
        let app = AppMenus(address: "menus.writer.1", calls: calls)
        app.start()
        calls.subscribed()
        let shifted = OtoIPC.MenuItem.command(Command("newFolder:", "New Folder",
                                                      key: KeyEquivalent(.character("n"), [.command, .shift]),
                                                      summary: "folder"))
        let trash = OtoIPC.MenuItem.command(Command("trash:", "Move to Trash",
                                                    key: KeyEquivalent(.backspace, [.command]), summary: "trash"))
        calls.describe([appMenu, fileMenu(extra: [shifted, trash])])
        func title(_ keysym: UInt32, _ modifiers: UInt32) -> String? {
            app.item(keysym: keysym, modifiers: modifiers)?.title
        }
        #expect(title(0x6E, 8) == "New")
        #expect(title(0x4E, 9) == "New Folder")
        #expect(title(0x71, 8) == "Quit Writer" && title(0xFF08, 8) == "Move to Trash")
        #expect(title(0x6E, 12) == nil && title(0x7A, 8) == nil && title(0xFFBE, 8) == nil)
        app.menus[1].items[0].isEnabled = false
        #expect(title(0x6E, 8) == nil, "a disabled item takes nothing")
    }

    @Test func itSubscribesBeforeItDescribes() {
        let calls = FakeCalls()
        let menus = AppMenus(address: "menus.writer.1", calls: calls)
        var changes = 0
        menus.onChange = { changes += 1 }
        menus.start()
        #expect(calls.asked == ["subscribe menus.writer.1"])
        calls.subscribed()
        #expect(calls.asked.last == "describe menus.writer.1" && menus.menus.isEmpty)
        calls.describe([appMenu, fileMenu()])
        #expect(menus.appName == "Writer" && menus.menus.map(\.title) == ["Writer", "File"] && changes == 1)
    }

    @Test func changesHeardWhileDescribingAskOnceMore() {
        let calls = FakeCalls()
        let menus = started(calls)
        calls.changed?()
        calls.changed?()
        calls.changed?()
        #expect(calls.describesWaiting == 1)
        calls.describe([appMenu])
        #expect(calls.describesWaiting == 1, "once more, not three times")
        calls.describe([appMenu, fileMenu()])
        #expect(calls.describesWaiting == 0 && menus.menus.count == 2)
    }

    @Test func newTitlesAreTakenInPlaceAndNewRowsMakeANewMenu() throws {
        let calls = FakeCalls()
        let menus = started(calls)
        calls.describe([appMenu, fileMenu()])
        let writer = menus.menus[0], file = menus.menus[1], new = file.items[0]
        calls.changed?()
        calls.describe([appMenu, fileMenu(new: "New Letter", state: .on)])
        #expect(menus.menus[0] === writer && menus.menus[1] === file && file.items[0] === new)
        #expect(new.title == "New Letter" && new.state == .on)
        // A row more in File: a new File, and the same application menu.
        calls.changed?()
        calls.describe([appMenu, fileMenu(extra: [.command(Command("save:", "Save", summary: "Save"))])])
        #expect(menus.menus[0] === writer && menus.menus[1] !== file)
        #expect(file.items.count == 3, "the old menu was left as it was")
        // A menu that moved is still itself.
        let second = menus.menus[1]
        calls.changed?()
        calls.describe([appMenu, Menu("Edit", []),
                        fileMenu(extra: [.command(Command("save:", "Save", summary: "Save"))])])
        #expect(menus.menus.count == 3 && menus.menus[2] === second)
    }

    @Test func validationMarksTheItemsAndOnlyTheLatestCounts() {
        let calls = FakeCalls()
        let menus = started(calls)
        calls.describe([appMenu, fileMenu()])
        var changes = 0
        menus.onChange = { changes += 1 }
        menus.validate()
        menus.validate()
        let new = menus.menus[1].items[0], notes = menus.menus[1].items[2].submenu!.items[0]
        calls.validate(["new:": .disabled("old")], at: 0)
        #expect(new.isEnabled && changes == 0, "the earlier one's answer")
        calls.validate(["new:": .disabled("no"), "open:": .disabled("no")], ["new:": .on])
        #expect(!new.isEnabled && new.state == .on && !notes.isEnabled && changes == 1)
    }

    @Test func aFailedDescribeKeepsTheMenusAndOpeningAsksAgainWhenThereAreNone() {
        let calls = FakeCalls()
        let menus = started(calls)
        calls.failDescribe()
        #expect(menus.menus.isEmpty && calls.describesWaiting == 0, "no retry on its own")
        menus.validate()
        calls.describe([appMenu])
        calls.changed?()
        calls.failDescribe()
        #expect(menus.menus.count == 1)
    }

    @Test func aChoiceGoesToTheApplicationAsItsVerb() {
        let calls = FakeCalls()
        let menus = started(calls)
        calls.describe([appMenu, fileMenu()])
        #expect(menus.choose(menus.menus[1].items[2].submenu!.items[0]))
        #expect(calls.asked.last == "activate menus.writer.1 open:")
        #expect(!menus.choose(menus.menus[1].items[1]), "a separator")
        #expect(!menus.choose(MenuMirror.make(fileMenu(), [:]).items[0]), "not one of these menus")
    }

    @Test func repliesAfterItIsClosedAreDropped() {
        let calls = FakeCalls()
        let menus = started(calls)
        var changes = 0
        menus.onChange = { changes += 1 }
        menus.close()
        calls.describe([appMenu])
        calls.changed?()
        #expect(menus.menus.isEmpty && changes == 0 && calls.describesWaiting == 0)
    }
}
}
