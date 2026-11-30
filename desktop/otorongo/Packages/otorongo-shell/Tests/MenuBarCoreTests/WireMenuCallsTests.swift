// SPDX-License-Identifier: BSD-2-Clause
//
// The bar's calls over MenuWire (PHASE4 S2.3), to an application served in
// this process from the same run loop, and to one that never answers.

import Testing
import Foundation
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import AppKit
@testable import MenuBarCore

/// An application's side. Its methods run on the test's thread, which
/// serves it.
private final class Writer: MenuProvider {
    var model = MenuBarModel(appName: "Writer", menus: [appMenu, fileMenu()])
    var canMake = true
    var performed: [String] = []
    var menuModel: MenuBarModel { model }
    func menuValidate(_ command: Command) -> Enablement {
        command.verb == "new:" && !canMake ? .disabled("no") : .enabled
    }
    func menuPerform(_ command: Command, arguments: [String: String]) -> CommandResult {
        performed.append(command.verb)
        return .ok(nil)
    }
}

/// A runtime directory of its own, where MenuWire falls back to without
/// bootstrapd. Set for the whole process, so these tests run one at a time.
private func privateRuntime() -> () -> Void {
    let base = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"].flatMap { $0.utf8.count < 40 ? $0 : nil } ?? "/tmp"
    let dir = "\(base)/oto-mb-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
    try! FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true,
                                             attributes: [.posixPermissions: 0o700])
    setenv("OTO_RUNTIME_DIR", dir, 1)
    return {
        unsetenv("OTO_RUNTIME_DIR")
        try? FileManager.default.removeItem(atPath: dir)
    }
}

extension Bar {
@MainActor @Suite struct WireMenuCallsTests {
    @Test func menusArriveFollowChangesActAndLetGoOfADeadApplication() throws {
        _ = barWindow()
        let cleanUp = privateRuntime()
        defer { cleanUp() }
        let writer = Writer()
        let name = "menus.writer.\(getpid())"
        var service: MenuService? = try MenuService(name: name, provider: writer)
        let calls = WireMenuCalls()
        let app = AppMenus(address: name, calls: calls)
        defer { app.close() }
        app.start()
        func serve() { service?.serviceReadable() }
        #expect(spin(serving: serve) { app.menus.count == 2 })
        #expect(app.appName == "Writer")

        // A change, pushed down the subscription.
        writer.model = MenuBarModel(appName: "Writer", menus: [appMenu, fileMenu(new: "New Letter")])
        service?.changed()
        #expect(spin(serving: serve) { app.menus[1].items[0].title == "New Letter" })

        writer.canMake = false
        app.validate()
        #expect(spin(serving: serve) { !app.menus[1].items[0].isEnabled })

        #expect(app.choose(app.menus[1].items[2].submenu!.items[0]))
        #expect(spin(serving: serve) { writer.performed == ["open:"] })

        // The application goes: its subscription's connection is let go of.
        // Watched on, an ended connection is for ever readable. (Linux's
        // libdispatch reports it once even so, so this asks for the cancel.)
        var heard = false
        let held = try #require(calls.subscribe(name, ready: { heard = true }, changed: {})
                                    as? WireMenuCalls.Flight)
        #expect(spin(serving: serve) { heard && service?.subscriberCount == 2 })
        #expect(held.watch?.isCancelled == false)
        service = nil
        #expect(spin { held.watch?.isCancelled == true }, "still watching a dead connection")
    }

    @Test func anApplicationThatNeverAnswersHoldsNothingUp() throws {
        let window = barWindow()
        let cleanUp = privateRuntime()
        defer { cleanUp() }
        let writer = Writer()
        let name = "menus.silent.\(getpid())"
        // Checked in, so it can be connected to, and never served.
        let service = try MenuService(name: name, provider: writer)
        let calls = WireMenuCalls()
        let app = AppMenus(address: name, calls: calls)
        defer { app.close() }
        let began = Date()
        app.start()
        app.validate()
        // The bar's own menu still opens, takes keys and chooses.
        let own = NSMenu(title: "System")
        own.autoenablesItems = false
        own.addItem(withTitle: "About", action: nil, keyEquivalent: "")
        let bar = MenuBarTracker(window: window)
        bar.setTitles([MenuBarTracker.Title(menu: own, frame: NSRect(x: 0, y: 0, width: 40, height: 22))])
        var chosen: [String] = []
        bar.onChoose = { chosen.append($0.title) }
        bar.onOpen = { _ in app.validate() }
        bar.pointerDown(at: NSPoint(x: 20, y: 11))
        _ = spin(0.03) { false }
        press(NSDownArrowFunctionKey, in: window)
        press(NSCarriageReturnCharacter, in: window)
        #expect(chosen == ["About"] && app.menus.isEmpty)
        #expect(Date().timeIntervalSince(began) < 0.5, "nothing waited for the application")
        withExtendedLifetime(service) {}
    }
}
}
