// SPDX-License-Identifier: BSD-2-Clause
//
// The bar itself (PHASE4 S2.5): what it shows for the application in front
// and what choosing does, drawn offscreen.

import Testing
import Foundation
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import AppKit
import WaylandClient
@testable import MenuBarCore

extension Bar {
@MainActor @Suite struct MenuBarTests {
    @MainActor
    private final class Rig {
        let window = barWindow()
        let calls = FakeCalls()
        let bar: MenuBar
        var said: [String] = []
        var commands: [SystemCommand] = []

        init() {
            bar = MenuBar(window: window, calls: calls)
            bar.trace = { [unowned self] in said.append($0) }
            bar.onSystemCommand = { [unowned self] in commands.append($0) }
        }

        var texts: [String] { bar.items.dropFirst().map(\.text) }

        func click(_ i: Int) {
            let f = bar.items[i].frame
            bar.tracker.pointerDown(at: NSPoint(x: f.midX, y: f.midY))
        }

        func writer(_ app: UInt32 = 3, address: String = "menus.writer.1") {
            bar.follow(ShellFocus(app: app, appID: "org.example.writer", menuAddress: address))
        }

        func describe() {
            calls.subscribed()
            calls.describe([Menu("WriterAppMenu", appMenu.items), fileMenu()])
        }
    }

    @Test func withNoApplicationItShowsTheSystemMenuAndFinder() {
        let r = Rig()
        #expect(r.texts == ["Finder"] && r.bar.items[0].isSystem && r.bar.items[1].isBold)
        // Nothing opens under a name alone.
        r.click(1)
        #expect(r.bar.tracker.openIndex == nil)
    }

    @Test func titlesTouchFromTheSystemMenuOn() {
        let r = Rig()
        r.writer()
        r.describe()
        #expect(r.bar.items[0].frame == NSRect(x: 11, y: 0, width: 34, height: 22))
        for (a, b) in zip(r.bar.items, r.bar.items.dropFirst()) {
            #expect(a.frame.maxX == b.frame.minX && b.frame.width > 18)
        }
    }

    /// The application's name is its first menu's title, in bold, whatever
    /// that menu calls itself.
    @Test func theFrontApplicationsMenusAppearUnderItsName() {
        let r = Rig()
        r.writer()
        #expect(r.texts == ["Writer"], "from its id, until it describes itself")
        r.describe()
        #expect(r.texts == ["Writer", "File"])
        #expect(r.bar.items.map(\.isBold) == [false, true, false])
        #expect(r.said.last == "titles Writer | File")
        // No menus: the name alone, and nothing more asked.
        let asked = r.calls.asked.count
        r.bar.follow(ShellFocus(app: 9, appID: "gimp", menuAddress: ""))
        #expect(r.texts == ["Gimp"] && r.calls.asked.count == asked)
        #expect(MenuBar.name(fromAppID: "") == "Application")
        #expect(MenuBar.name(fromAppID: "org.gnome.Calculator") == "Calculator")
    }

    @Test func anOpenApplicationMenuIsValidatedAndAChoiceGoesBack() {
        let r = Rig()
        r.writer()
        r.describe()
        r.click(2)
        defer { r.bar.tracker.close() }
        #expect(r.bar.tracker.openIndex == 2 && r.calls.asked.last == "validate menus.writer.1")
        press(NSDownArrowFunctionKey, in: r.window)
        press(NSCarriageReturnCharacter, in: r.window)
        #expect(r.calls.asked.last == "activate menus.writer.1 new:")
        #expect(r.said.suffix(3) == ["open 2", "closed", "chose New"])
    }

    @Test func theSystemMenuWorksWithoutAskingTheApplication() {
        let r = Rig()
        r.writer()
        r.describe()
        let asked = r.calls.asked.count
        r.click(0)
        press(NSDownArrowFunctionKey, in: r.window)
        press(NSCarriageReturnCharacter, in: r.window)
        r.click(0)
        press(NSUpArrowFunctionKey, in: r.window)      // the last: Log Out
        press(NSCarriageReturnCharacter, in: r.window)
        #expect(r.commands == [.aboutThisComputer, .logOut] && r.calls.asked.count == asked)
    }

    @Test func whatCannotWorkYetIsDisabled() {
        _ = barWindow()
        let menu = SystemMenu.make()
        let enabled = menu.items.filter { !$0.isSeparatorItem && $0.isEnabled }.map(\.title)
        #expect(enabled == ["About This Computer", "Log Out\u{2026}"])
        #expect(menu.items.contains { $0.title == "Force Quit\u{2026}" && !$0.isEnabled })
    }

    @Test func anotherApplicationInFrontClosesTheOpenMenu() {
        let r = Rig()
        r.writer()
        r.describe()
        r.click(2)
        r.bar.follow(ShellFocus(app: 4, appID: "org.example.other", menuAddress: "menus.other.2"))
        #expect(r.bar.tracker.openIndex == nil && r.texts == ["Other"])
        #expect(r.calls.asked.last == "subscribe menus.other.2")
        // The system menu stays open through it.
        r.click(0)
        r.writer()
        #expect(r.bar.tracker.openIndex == 0)
        r.bar.tracker.close()
    }

    @Test func theSameMenusUnderAnotherNumberAreNotAskedForAgain() {
        let r = Rig()
        r.writer()
        r.describe()
        let asked = r.calls.asked
        r.writer(8)
        #expect(r.calls.asked == asked && r.texts == ["Writer", "File"])
    }

    @Test func theOpenTitleIsDrawnHighlighted() {
        let r = Rig()
        r.writer()
        r.describe()
        let view = MenuBarView(bar: r.bar, frame: NSRect(x: 0, y: 0, width: 600, height: 22))
        r.window.contentView = view
        r.bar.onChange = { view.needsDisplay = true }
        func blue() -> Bool {
            r.window.display()
            let image = (r.window._backend as! OffscreenWindowBackend).image!
            let p = image.pixel(x: Int(r.bar.items[2].frame.minX) + 2, y: 10)
            return Int(p.b) > Int(p.r) + 60
        }
        #expect(!blue())
        r.click(2)
        #expect(blue())
        r.bar.tracker.close()
        #expect(!blue())
    }
}
}

@Suite struct ApplicationSwitchTests {
    private func list(_ apps: [(UInt32, hidden: Bool, pid: Int32)]) -> [ShellApplication] {
        apps.map { ShellApplication(app: $0.0, appID: "", processID: $0.pid, isHidden: $0.hidden, windows: []) }
    }

    @Test func itTakesTheOneBehindOrTheRearmost() {
        let three = list([(1, false, 10), (2, false, 20), (3, false, 30)])
        #expect(ApplicationSwitch.next(in: three, front: 1, forward: true, own: 99) == 2)
        #expect(ApplicationSwitch.next(in: three, front: 1, forward: false, own: 99) == 3)
        #expect(ApplicationSwitch.next(in: list([(1, false, 10)]), front: 1, forward: true, own: 99) == nil)
    }

    @Test func itPassesOverTheShellsWindowsAndHiddenApplications() {
        let apps = list([(7, false, 99), (1, false, 10), (2, true, 20), (3, false, 30)])
        #expect(ApplicationSwitch.next(in: apps, front: 1, forward: true, own: 99) == 3)
    }

    /// In front with no window, an application isn't listed.
    @Test func fromAWindowlessApplicationTheFrontmostWindowsComesUp() {
        let apps = list([(1, false, 10), (3, false, 30)])
        #expect(ApplicationSwitch.next(in: apps, front: 5, forward: true, own: 99) == 1)
        #expect(ApplicationSwitch.next(in: apps, front: 5, forward: false, own: 99) == 3)
        #expect(ApplicationSwitch.next(in: [], front: 5, forward: true, own: 99) == nil)
    }
}
