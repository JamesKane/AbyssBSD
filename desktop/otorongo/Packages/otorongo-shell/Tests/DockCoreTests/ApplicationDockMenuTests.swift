// SPDX-License-Identifier: BSD-2-Clause
//
// An application's own items in its Dock tile's menu (`applicationDockMenu`):
// above the Dock's, disabled when the application says so, and choosing one
// asks the application to run it.

import Testing
import FinderCore
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC
import WaylandClient
@testable import DockCore

@MainActor private final class MenuServices: DockServices {
    var known: [Int32: DockApplication] = [:]
    var offered: DockApplicationMenu?
    var asked: [Int32] = []
    var chosen: [(String, Int32)] = []
    func find(_ identifier: String, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(nil) }
    func identify(_ process: Int32, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(known[process]) }
    func launch(_ identifier: String, reply: @escaping @MainActor (String?) -> Void) { reply(nil) }
    func reopen(_ process: Int32) {}
    func quit(_ process: Int32) {}
    func showTrash() {}
    func trash(_ files: [FilePath], reply: @escaping @MainActor (String?) -> Void) { reply(nil) }
    func trashIsEmpty(reply: @escaping @MainActor (Bool) -> Void) { reply(true) }
    func dockMenu(of process: Int32, reply: @escaping @MainActor (DockApplicationMenu?) -> Void) {
        asked.append(process)
        reply(offered)
    }
    func chooseDockItem(_ verb: String, of process: Int32) { chosen.append((verb, process)) }
}

@MainActor private final class QuietShell: DockShell {
    func activate(app: UInt32) {}
    func activate(window: UInt32) {}
}

private func cmd(_ verb: String, _ title: String, _ state: Command.State = .off) -> Command {
    Command(verb, title, summary: title, state: state)
}

private let offered = DockApplicationMenu(
    menu: Menu("Dock", [.command(cmd("dock.0", "New Drawing")), .command(cmd("dock.1", "Recent", .on)), .separator,
                        .submenu(Menu("Tools", [.command(cmd("dock.2", "Pen"))]))]),
    enablement: ["dock.1": .disabled("none")])

private func tileOfRunningApplication(_ services: MenuServices) -> DockTile {
    var model = DockModel()
    _ = model.running([ShellApplication(app: 7, appID: "x", processID: 10, isHidden: false,
                                        windows: [ShellWindow(id: 4, title: "Sketch", isMinimized: false)])])
    model.identified(10, as: DockApplication(identifier: "draw", name: "Draw"))
    return model.tiles[0]
}

@MainActor @Suite(.serialized) struct ApplicationDockMenuTests {
    /// As the HIG's Figure 3-2 (iTunes): the windows, the application's
    /// items, then the Dock's own.
    @Test func theApplicationsItemsComeBetweenItsWindowsAndTheDocksOwn() throws {
        let services = MenuServices()
        let tile = tileOfRunningApplication(services)
        let menu = try #require(DockMenu(for: tile, extras: offered))
        let titles = menu.menu.items.map { $0.isSeparatorItem ? "-" : $0.title }
        #expect(titles == ["Sketch", "-", "New Drawing", "Recent", "-", "Tools", "-",
                           "Keep In Dock", "Show In Finder", "Quit"], "\(titles)")
        let items = menu.menu.items
        #expect(items.map { menu.command(of: $0) }[2...3] == [.application("dock.0"), .application("dock.1")])
        #expect(items[2].isEnabled && !items[3].isEnabled && items[3].state == .on)
        let pen = try #require(items[5].submenu?.items.first)
        #expect(menu.command(of: pen) == .application("dock.2"))
        // Without the application's items, the rest is as it was.
        let plain = try #require(DockMenu(for: tile))
        #expect(plain.menu.items.map { $0.isSeparatorItem ? "-" : $0.title }
                    == ["Sketch", "-", "Keep In Dock", "Show In Finder", "Quit"])
    }

    @Test func aTileTheApplicationIsNotRunningForIgnoresWhatWasOffered() throws {
        let kept = DockTile(kind: .application, name: "Draw", identifier: "draw", icon: "", isKept: true, app: nil,
                            processID: 0, isHidden: false)
        let menu = try #require(DockMenu(for: kept, extras: offered))
        #expect(menu.menu.items.map(\.title) == ["Remove from Dock", "Show In Finder", "Open"])
    }

    @Test func anEmptyOfferAddsNothingNotEvenASeparator() throws {
        let tile = tileOfRunningApplication(MenuServices())
        let none = DockApplicationMenu(menu: Menu("Dock", [.separator]))
        let menu = try #require(DockMenu(for: tile, extras: none))
        #expect(menu.menu.items.map { $0.isSeparatorItem ? "-" : $0.title } == ["Sketch", "-", "Keep In Dock", "Show In Finder", "Quit"])
    }

    @Test func rightClickingARunningTileAsksItsApplicationAndShowsWhatItSaid() throws {
        NSApplication.shared._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 75), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 75))
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        let services = MenuServices()
        services.known = [10: DockApplication(identifier: "draw", name: "Draw")]
        services.offered = offered
        let dock = Dock(window: window, view: view, services: services, shell: QuietShell(), displayWidth: 1024)
        var lines: [String] = []
        dock.trace = { lines.append($0) }
        window.orderFront(nil)
        dock.running([ShellApplication(app: 7, appID: "x", processID: 10, isHidden: false,
                                       windows: [ShellWindow(id: 4, title: "Sketch", isMinimized: false)])])
        window.sendEvent(NSEvent.mouseEvent(with: .rightMouseDown,
                                            location: NSPoint(x: dock.layout.frames[0].midX, y: 30), modifierFlags: [],
                                            timestamp: 0, windowNumber: window.windowNumber, context: nil,
                                            eventNumber: 0, clickCount: 1, pressure: 1)!)
        #expect(services.asked == [10])
        #expect(lines.contains("menu Draw: Sketch | New Drawing | Recent | Tools | Keep In Dock | Show In Finder | Quit"),
                "\(lines)")
        MenuTracking.current?.clickedOutside()
        // Choosing one asks that application to run it.
        dock.run(.application("dock.0"), for: dock.tiles[0])
        #expect(services.chosen.count == 1 && services.chosen[0] == ("dock.0", 10))
        #expect(lines.contains("dock item dock.0 of Draw"))
    }
}
