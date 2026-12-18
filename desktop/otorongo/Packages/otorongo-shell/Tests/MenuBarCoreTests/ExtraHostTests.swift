// SPDX-License-Identifier: BSD-2-Clause
//
// The bar's side of the menu extras (PHASE4 S2.6).

import Testing
import Foundation
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import AppKit
@testable import MenuBarCore
#if canImport(Glibc)
import Glibc
#endif

private func clockItem(_ title: String = "Wed 4:10 PM", order: Int = 1000) -> MenuExtraItem {
    MenuExtraItem(order: order, title: title,
                  menu: Menu("Clock", [.command(Command("clock.go", "Go", summary: "go"))]))
}

/// A helper's end of a connection.
private final class Helper {
    let fd: Int32
    private var closed = false
    @MainActor init(_ host: ExtraHost) throws {
        let pair = try IPC.socketPair()
        fd = pair.0
        host.adopt(pair.1)
    }
    func send(_ item: MenuExtraItem) throws { try IPC.send(try MenuExtraWire.item(item), on: fd) }
    func heard() -> String? {
        Bootstrap.applyTimeouts(fd, seconds: 0.2)
        guard var m = try? IPC.receive(on: fd) else { return nil }
        m.closeFDs()
        return MenuExtraWire.decodeChoose(m)
    }
    /// The next thing said that isn't a choice.
    func noticed() -> MenuExtraWire.Notice? {
        Bootstrap.applyTimeouts(fd, seconds: 0.2)
        guard var m = try? IPC.receive(on: fd) else { return nil }
        m.closeFDs()
        return MenuExtraWire.decodeNotice(m)
    }
    func quit() { if !closed { close(fd); closed = true } }
    deinit { quit() }
}

extension Bar {
@MainActor @Suite struct ExtraHostTests {
    @Test func itemsStandInOrderChangeInPlaceAndGoWithTheirHelper() throws {
        _ = barWindow()
        let host = ExtraHost()
        let clock = try Helper(host), volume = try Helper(host)
        try clock.send(clockItem())
        try volume.send(clockItem("Vol", order: 900))
        #expect(spin { host.extras.count == 2 })
        #expect(host.extras.map(\.item.title) == ["Vol", "Wed 4:10 PM"], "the greater, the further right")
        let menu = host.extras[1].menu
        try clock.send(clockItem("Wed 4:11 PM"))
        #expect(spin { host.extras.last?.item.title == "Wed 4:11 PM" })
        #expect(host.extras[1].menu === menu, "an open menu stays")
        // A dead helper removes only its own.
        volume.quit()
        #expect(spin { host.extras.count == 1 })
        #expect(host.extras[0].menu === menu)
    }

    @Test func aHelperThatSendsRubbishIsDropped() throws {
        _ = barWindow()
        let host = ExtraHost()
        var said: [String] = []
        host.report = { said.append($0) }
        let good = try Helper(host), bad = try Helper(host)
        try good.send(clockItem())
        try bad.send(clockItem("Bad", order: 1))
        #expect(spin { host.extras.count == 2 })
        var rubbish = Msg()
        rubbish.set("method", "item")
        try IPC.send(rubbish, on: bad.fd)
        #expect(spin { host.extras.count == 1 })
        #expect(said.count == 1 && host.extras[0].item.title == "Wed 4:10 PM")
    }

    /// In the bar: at the right end, opened as a title is, its choice sent
    /// to its helper and not to the application.
    @Test func theBarDrawsExtrasAtTheRightAndSendsTheirChoices() throws {
        let window = barWindow()
        let host = ExtraHost(), calls = FakeCalls()
        let bar = MenuBar(window: window, calls: calls, extras: host)
        var said: [String] = []
        bar.trace = { said.append($0) }
        let helper = try Helper(host)
        try helper.send(clockItem())
        #expect(spin { bar.items.last?.isExtra == true })
        let item = try #require(bar.items.last)
        #expect(item.frame.maxX == window.frame.width - MenuBarMetrics.extrasTrailing && item.picture == nil)
        #expect(said.last == "extras Wed 4:10 PM")
        bar.tracker.pointerDown(at: NSPoint(x: item.frame.midX, y: 11))
        #expect(bar.tracker.openIndex == bar.items.count - 1)
        #expect(helper.noticed() == .opening, "told before it is used")
        press(NSDownArrowFunctionKey, in: window)
        press(NSCarriageReturnCharacter, in: window)
        #expect(helper.heard() == "clock.go" && calls.asked.isEmpty)
        // A picture takes the title's place, centred in its width.
        var pictured = clockItem()
        pictured.image = MenuExtraImage(width: 22, height: 18, scale: 1,
                                        pixels: [UInt8](repeating: 0xFF, count: 22 * 18 * 4))
        try helper.send(pictured)
        #expect(spin { bar.items.last?.picture != nil })
        #expect(bar.items.last?.frame.width == 32 && said.last == "extras [picture]")
        helper.quit()
        #expect(spin { bar.items.last?.isExtra == false })
    }

    @Test func anExtraTakesTheWidthItAsksForAndOneWithNoMenuHearsAClick() throws {
        let window = barWindow()
        let host = ExtraHost(), calls = FakeCalls()
        let bar = MenuBar(window: window, calls: calls, extras: host)
        let helper = try Helper(host)
        var button = MenuExtraItem(order: 5, title: "Go", menu: Menu("", []))
        button.length = 80
        try helper.send(button)
        #expect(spin { bar.items.last?.isExtra == true })
        let item = try #require(bar.items.last)
        #expect(item.frame.width == 80)
        bar.tracker.pointerDown(at: NSPoint(x: item.frame.midX, y: 11))
        #expect(bar.tracker.openIndex == nil && helper.noticed() == .click)
    }

    /// bootstrapd going takes the name with it: the bar stops watching its
    /// connection, which would otherwise be readable for ever.
    @Test func aNameServiceThatDiesIsNoLongerWatched() throws {
        _ = barWindow()
        let (ours, theirs) = try IPC.socketPair()
        // Stand in for bootstrapd: answer the check-in, then go.
        var ok = Msg()
        ok.set("ok", true)
        try IPC.send(ok, on: theirs)
        setenv(Bootstrap.grantVariable, String(ours), 1)
        let registration = try Bootstrap.checkIn("com.otorongo.test.extras")
        #expect(registration.viaBootstrap)
        let host = ExtraHost()
        var said: [String] = []
        host.report = { said.append($0) }
        host.serve(registration)
        #expect(host.serviceWatch?.isCancelled == false)
        close(theirs)
        #expect(spin { host.serviceWatch?.isCancelled == true }, "still watching: \(said)")
        #expect(said.count == 1)
    }
}
}

@Suite struct ExtraWireTests {
    @Test func aWidthTravelsAndAnImpossibleOneIsRefused() throws {
        var item = clockItem()
        item.length = MenuExtraWire.maxLength
        #expect(try MenuExtraWire.decodeItem(MenuExtraWire.item(item)).length == MenuExtraWire.maxLength)
        for length in [0, MenuExtraWire.maxLength + 1] {
            item.length = length
            #expect(throws: IPCError.self) { try MenuExtraWire.decodeItem(MenuExtraWire.item(item)) }
        }
        for notice: MenuExtraWire.Notice in [.click, .opening] {
            #expect(MenuExtraWire.decodeNotice(MenuExtraWire.notice(notice)) == notice)
        }
        #expect(MenuExtraWire.decodeNotice(MenuExtraWire.choose("x")) == nil)
    }
}
