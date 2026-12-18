// SPDX-License-Identifier: BSD-2-Clause
//
// Which title's menu is open, and how the pointer and keys move between
// titles (PHASE4 S2.3), with menus drawn offscreen.

import Testing
import Foundation
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import AppKit
@testable import MenuBarCore

extension Bar {
@MainActor @Suite struct MenuBarTrackerTests {
    /// Titles 60 wide from the left: "A", an empty one, "B", "C".
    @MainActor
    private final class Rig {
        let window = barWindow()
        let bar: MenuBarTracker
        let menus: [NSMenu]
        var opened: [String] = []
        var chosen: [String] = []
        var open: [Int?] = []

        init() {
            menus = ["A", "empty", "B", "C"].map { name in
                let m = NSMenu(title: name)
                m.autoenablesItems = false
                if name != "empty" {
                    for n in 1...2 { m.addItem(withTitle: "\(name)\(n)", action: nil, keyEquivalent: "") }
                }
                return m
            }
            bar = MenuBarTracker(window: window)
            bar.setTitles(titles(menus))
            bar.onOpen = { [unowned self] in opened.append($0.title) }
            bar.onChoose = { [unowned self] in chosen.append($0.title) }
            bar.onOpenChange = { [unowned self] in open.append(bar.openIndex) }
        }

        func titles(_ menus: [NSMenu]) -> [MenuBarTracker.Title] {
            menus.enumerated().map { i, m in
                MenuBarTracker.Title(menu: m, frame: NSRect(x: i * 60, y: 0, width: 60, height: 22))
            }
        }

        func at(_ i: Int) -> NSPoint { NSPoint(x: i * 60 + 30, y: 11) }

        func finish() { bar.close() }
    }

    @Test func aPressOpensATitleAndAPressOnItAgainClosesIt() {
        let r = Rig()
        defer { r.finish() }
        r.bar.pointerMoved(to: r.at(0))
        #expect(r.bar.openIndex == nil, "pointing alone opens nothing")
        r.bar.pointerDown(at: r.at(0))
        #expect(r.bar.openIndex == 0 && r.bar.tracker?.menu === r.menus[0] && r.opened == ["A"])
        r.bar.pointerDown(at: r.at(0))
        #expect(r.bar.openIndex == nil && r.bar.tracker == nil && r.open == [0, nil])
        #expect(r.chosen.isEmpty && MenuTracking.current == nil)
        // A press on the bar past the titles closes too.
        r.bar.pointerDown(at: r.at(2))
        r.bar.pointerDown(at: r.at(9))
        #expect(r.bar.openIndex == nil)
    }

    @Test func thePointerOnAnotherTitleOpensIt() {
        let r = Rig()
        defer { r.finish() }
        r.bar.pointerDown(at: r.at(0))
        let first = r.bar.tracker
        r.bar.pointerMoved(to: r.at(2))
        #expect(r.bar.openIndex == 2 && first?.isOpen == false && r.opened == ["A", "B"])
        // Past the titles, and onto one with nothing to show: it stays.
        r.bar.pointerMoved(to: r.at(9))
        r.bar.pointerMoved(to: r.at(1))
        #expect(r.bar.openIndex == 2 && r.opened == ["A", "B"])
        #expect(r.open == [0, 2], "never closed in between")
    }

    @Test func theArrowsGoRoundTheTitlesWithSomethingToShow() {
        let r = Rig()
        defer { r.finish() }
        r.bar.pointerDown(at: r.at(0))
        var walked: [Int?] = []
        for code in [NSRightArrowFunctionKey, NSRightArrowFunctionKey, NSRightArrowFunctionKey,
                     NSLeftArrowFunctionKey, NSLeftArrowFunctionKey] {
            press(code, in: r.window)
            walked.append(r.bar.openIndex)
        }
        #expect(walked == [2, 3, 0, 3, 2])
    }

    @Test func aChoiceIsReportedAndClosesTheMenu() {
        let r = Rig()
        defer { r.finish() }
        r.bar.pointerDown(at: r.at(2))
        press(NSDownArrowFunctionKey, in: r.window)
        press(NSDownArrowFunctionKey, in: r.window)
        press(NSCarriageReturnCharacter, in: r.window)
        #expect(r.chosen == ["B2"] && r.bar.openIndex == nil)
    }

    @Test func aMenuEndedElsewhereIsForgotten() {
        let r = Rig()
        defer { r.finish() }
        r.bar.pointerDown(at: r.at(0))
        press(0x1B, in: r.window)
        #expect(r.bar.openIndex == nil && r.open == [0, nil])
    }

    /// Another application's menus, or new rows: the open menu closes if it
    /// is no longer among the titles, and otherwise stays, wherever it is.
    @Test func newTitlesCloseOnlyAMenuThatHasGone() {
        let r = Rig()
        defer { r.finish() }
        r.bar.pointerDown(at: r.at(2))
        let tracker = r.bar.tracker
        r.bar.setTitles(r.titles([r.menus[0], r.menus[2]]))
        #expect(r.bar.openIndex == 1 && r.bar.tracker === tracker && tracker?.isOpen == true)
        r.bar.setTitles(r.titles([r.menus[0], r.menus[3]]))
        #expect(r.bar.openIndex == nil && tracker?.isOpen == false && r.chosen.isEmpty)
    }

    /// A menu filled as it opens gets new rows: it is shown anew where it
    /// was, and its opening and closing are each told once.
    @Test func theOpenMenuStaysWhenItsRowsAreReplaced() {
        let r = Rig()
        defer { r.finish() }
        var closed: [String] = []
        r.bar.onClose = { closed.append($0.title) }
        r.bar.pointerDown(at: r.at(2))
        let filled = NSMenu(title: "B")
        filled.autoenablesItems = false
        for n in 1...3 { filled.addItem(withTitle: "new\(n)", action: nil, keyEquivalent: "") }
        r.bar.setTitles(r.titles([r.menus[0], r.menus[1], filled, r.menus[3]]))
        #expect(r.bar.openIndex == 2 && r.bar.tracker?.menu === filled && r.bar.tracker?.isOpen == true)
        #expect(r.opened == ["B"] && closed.isEmpty)
        r.bar.pointerMoved(to: r.at(3))
        #expect(r.opened == ["B", "C"] && closed == ["B"])
        r.bar.close()
        #expect(closed == ["B", "C"])
    }

    /// The bar's way: a menu opens with what is known, is validated, takes
    /// keys while the answer is awaited, and redraws when it comes.
    @Test func aMenuIsUsableWhileItsValidationIsAwaited() {
        let window = barWindow()
        let calls = FakeCalls()
        let app = AppMenus(address: "menus.writer.1", calls: calls)
        app.start()
        calls.subscribed()
        calls.describe([appMenu, fileMenu()])
        let bar = MenuBarTracker(window: window)
        bar.setTitles(app.menus.enumerated().map { i, m in
            MenuBarTracker.Title(menu: m, frame: NSRect(x: i * 60, y: 0, width: 60, height: 22))
        })
        bar.onOpen = { _ in app.validate() }
        bar.onChoose = { app.choose($0) }
        app.onChange = { bar.itemsChanged() }
        defer { bar.close() }
        bar.pointerDown(at: NSPoint(x: 90, y: 11))
        #expect(bar.openIndex == 1 && calls.asked.last == "validate menus.writer.1")
        press(NSDownArrowFunctionKey, in: window)
        #expect(bar.tracker?.highlighted == 0)
        // The answer disables the row the highlight is on.
        calls.validate(["new:": .disabled("no document")])
        #expect(bar.tracker?.highlighted == nil && bar.openIndex == 1)
        press(NSDownArrowFunctionKey, in: window)
        press(NSRightArrowFunctionKey, in: window)       // into Recent
        press(NSCarriageReturnCharacter, in: window)
        #expect(calls.asked.last == "activate menus.writer.1 open:" && bar.openIndex == nil)
    }
}
}
