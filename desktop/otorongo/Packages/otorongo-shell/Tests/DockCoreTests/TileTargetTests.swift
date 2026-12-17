// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock tells the WindowServer where each window's tile is
// (foreign-toplevel `set_rectangle`): the arithmetic, the pairing of the
// standard window list with the WindowServer's own, and the Dock sending it.

import Testing
import FinderCore
@_spi(Otorongo) import AppKit
import WaylandClient
@testable import DockCore

private func info(_ id: UInt32, _ app: String, _ title: String, minimized: Bool = false) -> ForeignToplevelInfo {
    ForeignToplevelInfo(id: id, title: title, appID: app, isMinimized: minimized)
}

private func shellApp(_ app: UInt32, _ id: String, _ pid: Int32, _ windows: [(UInt32, String, Bool)]) -> ShellApplication {
    ShellApplication(app: app, appID: id, processID: pid, isHidden: false,
                     windows: windows.map { ShellWindow(id: $0.0, title: $0.1, isMinimized: $0.2) })
}

@Suite struct DockTargetPairingTests {
    @Test func windowsPairByApplicationAndTitleInOrder() {
        let paired = DockTargets.pair(
            foreign: [info(1, "a", "One"), info(2, "a", "Two"), info(3, "b", "One")],
            applications: [shellApp(1, "a", 10, [(7, "Two", false), (5, "One", false)]), shellApp(2, "b", 20, [(9, "One", false)])])
        #expect(paired == [1: 5, 2: 7, 3: 9])
    }

    @Test func twoWindowsOfOneTitleKeepTheirOrder() {
        let paired = DockTargets.pair(foreign: [info(1, "a", "Untitled"), info(2, "a", "Untitled")],
                                      applications: [shellApp(1, "a", 10, [(4, "Untitled", false), (8, "Untitled", false)])])
        #expect(paired == [1: 4, 2: 8])
    }

    @Test func aKeyTheListsDisagreeAboutIsLeftUnpairedNotGuessed() {
        // The WindowServer knows of two; the standard list has announced one so far.
        let paired = DockTargets.pair(foreign: [info(1, "a", "Untitled"), info(3, "a", "Other")],
                                      applications: [shellApp(1, "a", 10, [(4, "Untitled", false), (8, "Untitled", false), (9, "Other", false)])])
        #expect(paired == [3: 9])
    }

    @Test func minimisedAndOpenWindowsOfOneTitleAreToldApart() {
        let paired = DockTargets.pair(foreign: [info(1, "a", "T"), info(2, "a", "T", minimized: true)],
                                      applications: [shellApp(1, "a", 10, [(4, "T", true), (8, "T", false)])])
        #expect(paired == [1: 8, 2: 4])
    }
}

@MainActor @Suite struct DockTargetArithmeticTests {
    @Test func aTilesRectangleIsFromTheSurfacesTopLeft() throws {
        let layout = DockLayout(applications: 2, others: 1, displayWidth: 1024)
        let wide = CGFloat(400), tall = layout.height + DockView.labelRoom
        let r = try #require(DockTargets.rectangle(layout: layout, index: 1, surfaceWidth: wide, surfaceHeight: tall))
        let f = layout.frames[1]
        let origin = Int32(Int(wide) / 2 - Int(layout.width) / 2)
        #expect(r.x == Int32(f.minX) + origin && r.width == Int32(f.width) && r.height == Int32(f.height))
        // The view draws with y up: the tile's top is that far from the surface's top.
        #expect(r.y == Int32(tall - f.maxY))
        #expect(r.y + r.height < Int32(tall), "above the surface's bottom, as the tile stands on the shelf")
        #expect(DockTargets.rectangle(layout: layout, index: 3, surfaceWidth: wide, surfaceHeight: tall) == nil)
    }
}

@MainActor private final class TileServices: DockServices {
    var known: [Int32: DockApplication] = [:]
    func find(_ identifier: String, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(nil) }
    func identify(_ process: Int32, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(known[process]) }
    func launch(_ identifier: String, reply: @escaping @MainActor (String?) -> Void) { reply(nil) }
    func reopen(_ process: Int32) {}
    func quit(_ process: Int32) {}
    func showTrash() {}
    func trash(_ files: [FilePath], reply: @escaping @MainActor (String?) -> Void) { reply(nil) }
    func trashIsEmpty(reply: @escaping @MainActor (Bool) -> Void) { reply(true) }
}

@MainActor private final class TileShell: DockShell {
    var told: [(UInt32, DockTargets.Rectangle)] = []
    func activate(app: UInt32) {}
    func activate(window: UInt32) {}
    func setTile(of toplevel: UInt32, _ rectangle: DockTargets.Rectangle) { told.append((toplevel, rectangle)) }
}

@MainActor @Suite(.serialized) struct DockTileRectangleTests {
    private func make() -> (Dock, DockView, NSWindow, TileShell, TileServices) {
        NSApplication.shared._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 75), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 75))
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        let services = TileServices(), shell = TileShell()
        let dock = Dock(window: window, view: view, services: services, shell: shell, displayWidth: 1024)
        return (dock, view, window, shell, services)
    }

    @Test func anOpenWindowIsToldTheSlotItsMinimisedTileWillTake() throws {
        let (dock, _, window, shell, services) = make()
        defer { withExtendedLifetime(window) {} }
        services.known = [10: DockApplication(identifier: "draw", name: "Draw")]
        dock.running([shellApp(1, "x", 10, [(3, "Pic", false)])])
        dock.foreignToplevels([info(1, "x", "Pic")])
        #expect(shell.told.count == 1 && shell.told[0].0 == 1)
        // One application, no window minimised yet: the new tile sits at index 1 of a layout of
        // one application and two others (it and the Trash).
        let after = DockLayout(applications: 1, others: 2, displayWidth: 1024)
        let want = try #require(DockTargets.rectangle(layout: after, index: 1, surfaceWidth: after.width,
                                                      surfaceHeight: after.height + DockView.labelRoom))
        #expect(shell.told[0].1 == want)
        // Asked again with nothing changed: not told again.
        dock.foreignToplevels([info(1, "x", "Pic")])
        #expect(shell.told.count == 1)
    }

    @Test func aMinimisedWindowIsToldItsOwnTilesPlace() throws {
        let (dock, view, window, shell, services) = make()
        defer { withExtendedLifetime(window) {} }
        services.known = [10: DockApplication(identifier: "draw", name: "Draw")]
        dock.running([shellApp(1, "x", 10, [(3, "Pic", false)])])
        dock.foreignToplevels([info(1, "x", "Pic")])
        let predicted = try #require(shell.told.last?.1)
        shell.told = []
        dock.running([shellApp(1, "x", 10, [(3, "Pic", true)])])
        dock.foreignToplevels([info(1, "x", "Pic", minimized: true)])
        let index = try #require(dock.tiles.firstIndex { $0.kind == .minimized(window: 3) })
        let want = try #require(DockTargets.rectangle(layout: view.layout, index: index,
                                                      surfaceWidth: window.frame.width,
                                                      surfaceHeight: window.frame.height))
        // The slot it was told before it was minimised is the tile it now has: the effect never moves its aim.
        #expect(want == predicted)
        #expect(shell.told.isEmpty, "nothing to say again")
    }

    @Test func aWindowTheListsDisagreeAboutIsNotTold() {
        let (dock, _, window, shell, services) = make()
        defer { withExtendedLifetime(window) {} }
        services.known = [10: DockApplication(identifier: "draw", name: "Draw")]
        dock.running([shellApp(1, "x", 10, [(3, "Pic", false), (4, "Pic", false)])])
        dock.foreignToplevels([info(1, "x", "Pic")])
        #expect(shell.told.isEmpty)
    }
}
