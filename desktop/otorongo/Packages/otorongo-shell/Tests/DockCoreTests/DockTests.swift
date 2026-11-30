// SPDX-License-Identifier: BSD-2-Clause
//
// What the Dock shows and does (PHASE4 S3.6), with stand-ins for `lsd` and
// the WindowServer.

import Testing
@_spi(Otorongo) import AppKit
import WaylandClient
@testable import DockCore

private func running(_ app: UInt32, pid: Int32, id: String = "x", titles: [String] = ["W"]) -> ShellApplication {
    ShellApplication(app: app, appID: id, processID: pid, isHidden: false,
                     windows: titles.enumerated().map { ShellWindow(id: UInt32($0.offset), title: $0.element,
                                                                    isMinimized: false) })
}

private func application(_ id: String) -> DockApplication { DockApplication(identifier: id, name: id.capitalized) }

private func said(_ model: DockModel) -> [String] { model.tiles.map { $0.name + ($0.isRunning ? "*" : "") } }

@Suite struct DockModelTests {
    @Test func keptOnesComeFirstThenTheRunningThenTheTrash() {
        var model = DockModel(kept: [application("mail"), application("draw")])
        #expect(said(model) == ["Mail", "Draw", "Trash"])
        let unknown = model.running([running(2, pid: 20), running(1, pid: 10)])
        #expect(unknown.sorted() == [10, 20])
        #expect(said(model) == ["Mail", "Draw", "Trash"], "not shown until lsd has said")
        model.identified(20, as: application("edit"))
        model.identified(10, as: application("draw"))
        #expect(said(model) == ["Mail", "Draw*", "Edit*", "Trash"])
        // What it was asked once it isn't asked again.
        #expect(model.running([running(2, pid: 20), running(1, pid: 10), running(3, pid: 30)]) == [30])
        model.identified(30, as: nil)
        #expect(said(model) == ["Mail", "Draw*", "Edit*", "W*", "Trash"], "unknown: its window's title")
        _ = model.running([running(3, pid: 30)])
        #expect(said(model) == ["Mail", "Draw", "W*", "Trash"])
    }

    /// One that is not kept stays where it first appeared, whatever the
    /// stacking order.
    @Test func theOrderOfArrivalHolds() {
        var model = DockModel()
        for (pid, name) in [(10, "a"), (20, "b")] {
            _ = model.running(Array([running(1, pid: 10), running(2, pid: 20)].prefix(pid / 10)))
            model.identified(Int32(pid), as: application(name))
        }
        _ = model.running([running(2, pid: 20), running(1, pid: 10)])
        #expect(said(model) == ["A*", "B*", "Trash"])
    }

    @Test func twoProcessesOfOneApplicationShareATile() {
        var model = DockModel()
        _ = model.running([running(1, pid: 10), running(2, pid: 20)])
        model.identified(10, as: application("draw"))
        model.identified(20, as: application("draw"))
        #expect(said(model) == ["Draw*", "Trash"])
        #expect(model.tiles[0].app == 1)
    }

    /// A minimised window has a tile after the separator, in the order
    /// minimised, until it is restored or goes.
    @Test func minimisedWindowsStandBeforeTheTrash() {
        func app(_ minimised: [UInt32]) -> ShellApplication {
            ShellApplication(app: 1, appID: "x", processID: 10, isHidden: false, windows: [1, 2, 3].map {
                ShellWindow(id: $0, title: "W\($0)", isMinimized: minimised.contains($0))
            })
        }
        var model = DockModel()
        _ = model.running([app([])])
        model.identified(10, as: application("draw"))
        _ = model.running([app([2])])
        #expect(said(model) == ["Draw*", "W2", "Trash"])
        _ = model.running([app([1, 2])])
        #expect(said(model) == ["Draw*", "W2", "W1", "Trash"])
        #expect(model.tiles[1].kind == .minimized(window: 2) && model.tiles[1].identifier == "draw")
        _ = model.running([app([1])])
        #expect(said(model) == ["Draw*", "W1", "Trash"])
        _ = model.running([])
        #expect(said(model) == ["Trash"])
    }

    /// An app id says nothing about who a program is.
    @Test func anAppIDClaimsNoKeptTile() {
        var model = DockModel(kept: [application("mail")])
        _ = model.running([running(1, pid: 10, id: "mail", titles: ["Not Mail"])])
        model.identified(10, as: nil)
        #expect(said(model) == ["Mail", "Not Mail*", "Trash"])
    }
}

@Suite struct DockLayoutTests {
    /// The reference `empty`: eleven applications, then two past the
    /// separator, on a display 1024 wide, the shelf from x 75.
    @Test func theLayoutIsTheReferences() {
        let layout = DockLayout(applications: 11, others: 2, displayWidth: 1024)
        #expect(layout.width == 874 && layout.tile == 64)
        #expect((1024 - layout.width) / 2 == 75)
        let centres = layout.frames.map { Int($0.midX) + 75 }
        #expect(centres == [112, 176, 240, 304, 368, 432, 496, 560, 624, 688, 752, 848, 912])
        #expect(Int(layout.separatorX) + 75 == 800)
    }

    /// The reference `full`: eighteen applications and five more, which
    /// shrink the whole Dock. Its running marks are centred under the tiles.
    @Test func aBusyDockShrinksAsTheReferenceDoes() {
        let layout = DockLayout(applications: 18, others: 5, displayWidth: 1024)
        #expect(layout.width == 1000 && layout.height == 53)
        // The compositor centres it.
        let left = 1024 / 2 - Int(layout.width) / 2
        #expect(left == 12)
        let marks = [0, 1, 3, 4, 9, 10, 11, 12, 13, 14, 15, 16, 17].map { Int(layout.mark(under: $0).midX) + left }
        // The pixel in the middle of each of the reference's marks.
        #expect(marks == [38, 80, 164, 206, 417, 459, 501, 543, 585, 627, 669, 712, 754])
        #expect(Int(layout.separatorX) + left == 786)
        let more = DockLayout(applications: 60, others: 1, displayWidth: 1024)
        #expect(more.width <= 1000 && more.frames[60].maxX <= more.width)
    }

    @Test func aPointIsOnATileOrNone() {
        let layout = DockLayout(applications: 2, others: 1, displayWidth: 1024)
        #expect(layout.tile(atX: 6, y: 74) == 0 && layout.tile(atX: 70, y: 0) == 1)
        #expect(layout.tile(atX: layout.separatorX, y: 30) == nil && layout.tile(atX: 2, y: 30) == nil)
        #expect(layout.tile(atX: layout.frames[2].midX, y: 30) == 2 && layout.tile(atX: 6, y: 75) == nil)
    }
}

@MainActor private final class FakeServices: DockServices {
    var known: [Int32: DockApplication] = [:]
    var installed: [String: DockApplication] = [:]
    var launched: [String] = [], reopened: [Int32] = [], identified: [Int32] = []
    func find(_ identifier: String, reply: @escaping @MainActor (DockApplication?) -> Void) {
        reply(installed[identifier])
    }
    func identify(_ process: Int32, reply: @escaping @MainActor (DockApplication?) -> Void) {
        identified.append(process)
        reply(known[process])
    }
    func launch(_ identifier: String, reply: @escaping @MainActor (String?) -> Void) {
        launched.append(identifier)
        reply(nil)
    }
    func reopen(_ process: Int32) { reopened.append(process) }
    var quitted: [Int32] = []
    func quit(_ process: Int32) { quitted.append(process) }
}

@MainActor private final class FakeShell: DockShell {
    var activated: [UInt32] = []
    func activate(app: UInt32) { activated.append(app) }
    var windows: [UInt32] = []
    func activate(window: UInt32) { windows.append(window) }
}

@MainActor @Suite struct DockTests {
    private func click(_ index: Int, of dock: Dock, in window: NSWindow) {
        let at = NSPoint(x: dock.layout.frames[index].midX, y: 30)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            window.sendEvent(NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: 0,
                                                windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                                                clickCount: 1, pressure: 1)!)
        }
    }

    @Test func aClickStartsOneThatIsNotRunningAndBringsForwardOneThatIs() {
        let app = NSApplication.shared
        app._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 75), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 75))
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        let services = FakeServices(), shell = FakeShell()
        services.installed = ["draw": application("draw")]
        services.known = [10: application("draw")]
        let dock = Dock(window: window, view: view, services: services, shell: shell, displayWidth: 1024)
        var lines: [String] = []
        dock.trace = { lines.append($0) }
        dock.keep(["draw", "gone"])
        window.orderFront(nil)
        #expect(dock.tiles.map(\.name) == ["Draw", "Trash"])
        #expect(window.frame.width == dock.layout.width, "the surface is the shelf")
        click(0, of: dock, in: window)
        #expect(services.launched == ["draw"] && shell.activated.isEmpty)
        dock.running([running(7, pid: 10)])
        dock.running([running(7, pid: 10)])
        #expect(services.identified == [10], "asked once")
        click(0, of: dock, in: window)
        #expect(services.launched == ["draw"] && shell.activated == [7] && services.reopened == [10])
        click(1, of: dock, in: window)
        #expect(services.launched.count == 1 && shell.activated.count == 1, "the Trash does nothing yet")
        #expect(lines.contains("tiles Draw* | Trash") && lines.contains("launch Draw"))
    }

    private func mouse(_ type: NSEvent.EventType, _ index: Int, of dock: Dock, in window: NSWindow) {
        window.sendEvent(NSEvent.mouseEvent(with: type, location: NSPoint(x: dock.layout.frames[index].midX, y: 30),
                                            modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
                                            context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!)
    }

    @Test func eachIconIsDrawnOnceAtItsSize() {
        let app = NSApplication.shared
        app._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 105), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 105))
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        let services = FakeServices()
        services.known = [10: application("a"), 20: application("b")]
        let dock = Dock(window: window, view: view, services: services, shell: FakeShell(), displayWidth: 1024)
        window.orderFront(nil)
        dock.running([running(1, pid: 10), running(2, pid: 20)])
        window.display()
        // Two applications with the theme's one icon each, and the Trash.
        #expect(view.bitmapsMade == 3)
        window.display(); window.display()
        #expect(view.bitmapsMade == 3)
    }

    @Test func theNameOfTheTilePointedAtShowsAboveTheShelf() {
        let app = NSApplication.shared
        app._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 105), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 105))
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        let dock = Dock(window: window, view: view, services: FakeServices(), shell: FakeShell(), displayWidth: 1024)
        window.orderFront(nil)
        dock.running([])
        #expect(window.frame.height == dock.layout.height + DockView.labelRoom)
        #expect(window._layerInputRect == NSRect(x: 0, y: 0, width: dock.layout.width, height: dock.layout.height))
        mouse(.mouseMoved, 0, of: dock, in: window)
        #expect(view.pointed == 0 && view.labelled == 0)
        window.sendEvent(NSEvent.mouseEvent(with: .mouseExited, location: .zero, modifierFlags: [], timestamp: 0,
                                            windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                                            clickCount: 0, pressure: 0)!)
        #expect(view.labelled == nil)
        // Centred over its tile, and kept on the surface.
        let tile = CGRect(x: 5, y: 6, width: 64, height: 64)
        let name = DockView.labelRect(width: 30, over: tile, within: 500, shelfHeight: 75)
        #expect(name.midX == tile.midX && name.minY == 79 && name.width == 46)
        #expect(DockView.labelRect(width: 200, over: tile, within: 500, shelfHeight: 75).minX == 0)
        #expect(DockView.labelRect(width: 900, over: tile, within: 500, shelfHeight: 75).width == 500)
    }

    @Test func aClickOnAMinimisedWindowsTileRestoresIt() {
        let app = NSApplication.shared
        app._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 75), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 75))
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        let services = FakeServices(), shell = FakeShell()
        services.known = [10: application("draw")]
        let dock = Dock(window: window, view: view, services: services, shell: shell, displayWidth: 1024)
        var lines: [String] = []
        dock.trace = { lines.append($0) }
        window.orderFront(nil)
        dock.running([ShellApplication(app: 7, appID: "x", processID: 10, isHidden: false,
                                       windows: [ShellWindow(id: 4, title: "Sketch", isMinimized: true)])])
        #expect(lines.contains("tiles Draw* | [Sketch] | Trash"))
        #expect(dock.layout.separatorX < dock.layout.frames[1].minX, "after the separator")
        click(1, of: dock, in: window)
        #expect(shell.windows == [4] && shell.activated.isEmpty && services.launched.isEmpty)
        #expect(DockMenu(for: dock.tiles[1]) == nil)
    }

    @Test func aHeldButtonOrTheOtherOneShowsTheTilesMenuAndClicksNothing() throws {
        let app = NSApplication.shared
        app._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 75), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 75))
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        let services = FakeServices(), shell = FakeShell()
        services.known = [10: application("draw")]
        let dock = Dock(window: window, view: view, services: services, shell: shell, displayWidth: 1024)
        var lines: [String] = []
        dock.trace = { lines.append($0) }
        window.orderFront(nil)
        dock.running([running(7, pid: 10, titles: ["Sketch", ""])])
        mouse(.leftMouseDown, 0, of: dock, in: window)
        view.held()          // as the timer does, half a second on
        mouse(.leftMouseUp, 0, of: dock, in: window)
        #expect(lines.contains("menu Draw: Sketch | Draw | Keep in Dock | Quit"))
        #expect(shell.activated.isEmpty && services.launched.isEmpty, "the release clicks nothing")
        MenuTracking.current?.clickedOutside()
        lines = []
        mouse(.rightMouseDown, 0, of: dock, in: window)
        #expect(lines.count == 1)
        MenuTracking.current?.clickedOutside()
        // The Trash has no menu.
        mouse(.rightMouseDown, 1, of: dock, in: window)
        #expect(lines.count == 1 && MenuTracking.current == nil)
    }

    @Test func whatTheMenuOffersIsDone() throws {
        let app = NSApplication.shared
        app._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 75), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 75))
        window.contentView = view
        let services = FakeServices(), shell = FakeShell()
        services.known = [10: application("draw")]
        let dock = Dock(window: window, view: view, services: services, shell: shell, displayWidth: 1024)
        var kept: [[String]] = []
        dock.onKeptChange = { kept.append($0) }
        dock.running([running(7, pid: 10)])
        var tile = dock.tiles[0]
        let menu = try #require(DockMenu(for: tile))
        #expect(menu.menu.items.compactMap { menu.command(of: $0) } == [.window(0), .keep, .quit])
        dock.run(.window(0), for: tile)
        dock.run(.quit, for: tile)
        dock.run(.keep, for: tile)
        #expect(shell.windows == [0] && services.quitted == [10] && kept == [["draw"]])
        // Kept: it stays when it quits, and offers to be opened.
        dock.running([])
        tile = dock.tiles[0]
        #expect(tile.name == "Draw" && !tile.isRunning)
        let after = try #require(DockMenu(for: tile))
        #expect(after.menu.items.compactMap { after.command(of: $0) } == [.remove, .open])
        dock.run(.open, for: tile)
        dock.run(.remove, for: tile)
        #expect(services.launched == ["draw"] && kept.last == [] && dock.tiles.map(\.name) == ["Trash"])
    }
}

@Suite struct SwitcherTests {
    private func chosen(_ s: inout Switcher, _ forward: Bool, _ running: [UInt32]) -> UInt32? {
        s.step(forward: forward, running: running)
        return s.selection
    }

    /// First the one used before, then along the Dock; ⇧ goes back; it wraps.
    @Test func theFirstPressTakesTheOneBeforeThenTheDocksOrder() {
        var s = Switcher()
        for app: UInt32 in [1, 3, 2] { s.inFront(app) }   // 2 in front, 3 before
        let dock: [UInt32] = [1, 2, 3, 4]
        #expect(chosen(&s, true, dock) == 3)
        #expect(chosen(&s, true, dock) == 4)
        #expect(chosen(&s, true, dock) == 1)
        #expect(chosen(&s, false, dock) == 4)
        #expect(s.end(cancelled: false) == 4 && s.selection == nil)
        #expect(s.end(cancelled: false) == nil)
    }

    @Test func shiftFirstGoesBackFromTheOneInFront() {
        var s = Switcher()
        s.inFront(1); s.inFront(3)
        #expect(chosen(&s, false, [1, 2, 3]) == 2)
        #expect(s.end(cancelled: true) == nil, "Esc leaves things as they are")
    }

    @Test func oneThatQuitIsNotChosen() {
        var s = Switcher()
        s.inFront(2); s.inFront(1)
        #expect(chosen(&s, true, [1, 3]) == 3, "2 has gone: the next in the Dock")
        #expect(chosen(&s, true, []) == nil)
    }
}

