// SPDX-License-Identifier: BSD-2-Clause
//
// An application's Dock menu on the wire (`applicationDockMenu`): asked for
// with `dockmenu`, an item chosen with `dockactivate`, served over a socket
// pair like the rest of the control plane.

import Testing
@testable @_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

private func cmd(_ verb: String, _ title: String, _ state: Command.State = .off) -> Command {
    Command(verb, title, summary: title, state: state)
}

private final class DockApp: MenuProvider {
    let menuModel = MenuBarModel(appName: "D", menus: [])
    var menu: Menu?
    var chosen: [String] = []
    func menuValidate(_ c: Command) -> Enablement { .enabled }
    func menuPerform(_ c: Command, arguments: [String: String]) -> CommandResult { .ok(nil) }
    func applicationDockMenu() -> Menu? { menu }
    func applicationDockValidate(_ c: Command) -> Enablement {
        c.verb == "dock.1" ? .disabled("not now") : .enabled
    }
    func applicationDockPerform(verb: String) -> CommandResult {
        chosen.append(verb)
        return verb == "dock.9" ? .refused("gone") : .ok(nil)
    }
}

private func ask(_ service: MenuService, _ request: Msg) throws -> Msg {
    let (mine, theirs) = try IPC.socketPair()
    defer { close(mine) }
    Bootstrap.applyTimeouts(mine, seconds: 0.2)
    try IPC.send(request, on: mine)
    service.serve(theirs)
    return try MenuClient.receiveReply(on: mine)
}

@Suite struct DockMenuWireTests {
    @Test func theMenuArrivesWithItsEnablement() throws {
        let app = DockApp()
        app.menu = Menu("Draw", [.command(cmd("dock.0", "New Drawing", .on)),
                                 .command(cmd("dock.1", "Recent")), .separator,
                                 .submenu(Menu("Tools", [.command(cmd("dock.2", "Pen"))]))])
        let service = MenuService(unregistered: app)
        var req = Msg(); req.set("method", "dockmenu")
        let got = try #require(try MenuWire.decodeDockMenu(ask(service, req)))
        #expect(got.menu == app.menu)
        #expect(got.enablement["dock.0"] == .enabled && got.enablement["dock.1"] == .disabled("not now"))
        #expect(got.enablement["dock.2"] == .enabled)
    }

    @Test func noMenuIsNoMenu() throws {
        let app = DockApp()   // the service holds its provider weakly
        let service = MenuService(unregistered: app)
        defer { withExtendedLifetime(app) {} }
        var req = Msg(); req.set("method", "dockmenu")
        #expect(try MenuWire.decodeDockMenu(ask(service, req)) == nil)
    }

    @Test func anApplicationThatHasNoneSaysSo() throws {
        final class Plain: MenuProvider {
            let menuModel = MenuBarModel(appName: "P", menus: [])
            func menuValidate(_ c: Command) -> Enablement { .enabled }
            func menuPerform(_ c: Command, arguments: [String: String]) -> CommandResult { .ok(nil) }
        }
        let plain = Plain()
        let service = MenuService(unregistered: plain)
        defer { withExtendedLifetime(plain) {} }
        var req = Msg(); req.set("method", "dockmenu")
        #expect(try MenuWire.decodeDockMenu(ask(service, req)) == nil)
        var act = Msg(); act.set("method", "dockactivate"); act.set("verb", "dock.0")
        #expect(try MenuWire.decodeResult(ask(service, act)) == .refused("this application has no Dock menu"))
    }

    @Test func choosingAnItemRunsItInTheApplication() throws {
        let app = DockApp()
        let service = MenuService(unregistered: app)
        var act = Msg(); act.set("method", "dockactivate"); act.set("verb", "dock.3")
        #expect(try MenuWire.decodeResult(ask(service, act)) == .ok(nil))
        #expect(app.chosen == ["dock.3"])
        act.set("verb", "dock.9")
        #expect(try MenuWire.decodeResult(ask(service, act)) == .refused("gone"))
        var bare = Msg(); bare.set("method", "dockactivate")
        #expect(try ask(service, bare).bool("ok") == false)
    }

    @Test func aMenuTooLongForADockIsRefusedNotSent() throws {
        let app = DockApp()
        app.menu = Menu("", (0...MenuWire.maxDockItems).map { .command(cmd("dock.\($0)", "Item \($0)")) })
        let service = MenuService(unregistered: app)
        var req = Msg(); req.set("method", "dockmenu")
        #expect(throws: MenuWireError.self) { try MenuWire.decodeDockMenu(ask(service, req)) }
    }
}
