// SPDX-License-Identifier: BSD-2-Clause
//
// What Dock preferences chose, and how the Dock follows it (PHASE6 S2, checklist row 5): the settings
// read from the defaults and from the line the pane posts, the Dock at the left and right of the display,
// sizes, magnification and the choice of minimise effect.

import Testing
import FinderCore
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
import WaylandClient
@testable import DockCore

@Suite struct DockSettingsTests {
    /// The line `DockModel.encoded` makes in SystemPreferencesPanes (its test has the same literal).
    static let line = "tilesize=40;magnification=1;largesize=90;orientation=right;mineffect=scale;launchanim=0;autohide=1"

    @Test func theLineThePanePostsIsRead() {
        let s = DockSettings(encoded: Self.line)
        #expect(s.tileSize == 40 && s.magnification && s.largeSize == 90 && s.position == .right)
        #expect(s.minimizeEffect == .scale && !s.animatesLaunch && s.autohides)
        #expect(DockSettings(encoded: s.encoded) == s, "what it says it can read back")
        #expect(s.largest == 90)
    }

    @Test func nothingChosenIsJaguarsDefaultAndNoEffectIsTold() {
        let s = DockSettings(encoded: "")
        #expect(s == DockSettings())
        #expect(s.tileSize == 64 && s.position == .bottom && s.minimizeEffect == nil && s.animatesLaunch)
        #expect(s.largest == nil, "magnification is off unless chosen")
    }

    @Test func nonsenseIsTheDefaultAndSizesAreClamped() {
        let s = DockSettings(encoded: "tilesize=9000;largesize=-4;orientation=top;mineffect=wobble;magnification=maybe;;=;x")
        #expect(s.tileSize == 128 && s.largeSize == 16 && s.position == .bottom && s.minimizeEffect == nil)
        #expect(!s.magnification)
    }

    @Test func theDefaultsAreReadByKeyWhateverTheirType() {
        let stored: [String: Any] = ["tilesize": 48, "magnification": true, "largesize": NSNumber(value: 100),
                                     "orientation": "left", "mineffect": "genie", "launchanim": false]
        let s = DockSettings { stored[$0] }
        #expect(s.tileSize == 48 && s.magnification && s.largeSize == 100 && s.position == .left)
        #expect(s.minimizeEffect == .genie && !s.animatesLaunch)
    }

    @Test func magnifyingNeedsRoomToGrow() {
        var s = DockSettings()
        s.magnification = true; s.tileSize = 100; s.largeSize = 100
        #expect(s.largest == nil)
        s.largeSize = 128
        #expect(s.largest == 128)
    }

    // MARK: Mapping

    @Test(arguments: DockPosition.allCases)
    func aRectangleAndItsPointsMapBackAndForth(position: DockPosition) {
        let (along, across): (CGFloat, CGFloat) = (700, 105)
        let r = CGRect(x: 100, y: 6, width: 64, height: 64)
        let v = position.viewRect(r, along: along, across: across)
        // The same square, turned.
        #expect(v.width == 64 && v.height == 64)
        let size = position.viewSize(along: along, across: across)
        #expect(CGRect(origin: .zero, size: size).contains(v))
        // Its centre is the centre of the shelf-space one, seen from the view.
        let back = position.shelfPoint(CGPoint(x: v.midX, y: v.midY), along: along, across: across)
        #expect(abs(back.x - r.midX) < 0.001 && abs(back.y - r.midY) < 0.001)
        // The shelf's transform takes the shelf's corners to the view's rectangle.
        let t = position.transform(along: along, across: across)
        let moved = r.applying(t)
        #expect(abs(moved.minX - v.minX) < 0.001 && abs(moved.minY - v.minY) < 0.001
                && abs(moved.width - v.width) < 0.001 && abs(moved.height - v.height) < 0.001)
        // "Up" from the shelf points away from the edge.
        let up = CGPoint(x: r.midX, y: r.midY + 1).applying(t), here = CGPoint(x: r.midX, y: r.midY).applying(t)
        #expect(abs((up.x - here.x) - position.rise.dx) < 0.001 && abs((up.y - here.y) - position.rise.dy) < 0.001)
    }

    @Test func atASideTheFirstTileIsAtTheTopAndTheEdgeIsTheWindowsOwn() {
        let first = CGRect(x: 5, y: 6, width: 64, height: 64), last = CGRect(x: 600, y: 6, width: 64, height: 64)
        for p in [DockPosition.left, .right] {
            let a = p.viewRect(first, along: 700, across: 105), b = p.viewRect(last, along: 700, across: 105)
            #expect(a.minY > b.minY, "view's y runs up: the first tile is higher")
        }
        let l = DockPosition.left.viewRect(first, along: 700, across: 105)
        let r = DockPosition.right.viewRect(first, along: 700, across: 105)
        #expect(l.minX == 6 && r.maxX == 105 - 6, "a tile stands 6 from the display's edge")
        #expect(DockPosition.left.edgeBit == 4 && DockPosition.right.edgeBit == 8 && DockPosition.bottom.edgeBit == 2)
    }

    @Test func aTileTargetAtASideIsInTheSurfacesCoordinatesFromItsTop() throws {
        let layout = DockLayout(applications: 2, others: 1, displayWidth: 1024)
        // Surface 105 wide, 400 high at the left: the shelf, 3 tiles + space, centred along the height.
        let r = try #require(DockTargets.rectangle(layout: layout, index: 0, surfaceWidth: 105, surfaceHeight: 400,
                                                  position: .left))
        #expect(r.width == 64 && r.height == 64 && r.x == 6)
        let origin = 400 / 2 - Int(layout.width) / 2
        // Along, the first tile is nearest the top: y from the top is its start along the shelf.
        #expect(r.y == Int32(CGFloat(origin) + layout.frames[0].minX), "its start along the shelf, from the top")
        let second = try #require(DockTargets.rectangle(layout: layout, index: 1, surfaceWidth: 105, surfaceHeight: 400,
                                                       position: .left))
        #expect(second.y > r.y, "the second tile is lower down")
        let right = try #require(DockTargets.rectangle(layout: layout, index: 0, surfaceWidth: 105, surfaceHeight: 400,
                                                      position: .right))
        #expect(right.x == 105 - 6 - 64)
        // Unchanged at the bottom.
        let bottom = try #require(DockTargets.rectangle(layout: layout, index: 0, surfaceWidth: 700, surfaceHeight: 105))
        #expect(bottom == DockTargets.rectangle(layout: layout, index: 0, surfaceWidth: 700, surfaceHeight: 105,
                                                position: .bottom))
    }

    @Test func aSmallerDockSizeMakesSmallerTilesAndAShorterShelf() {
        let big = DockLayout(applications: 3, others: 1, displayWidth: 1024)
        let small = DockLayout(applications: 3, others: 1, displayWidth: 1024, largestTile: 32)
        #expect(big.tile == 64 && small.tile == 32)
        #expect(small.height == DockLayout.shelfHeight(forTile: 32) && small.height == 43)
        #expect(DockLayout.shelfHeight(forTile: 64) == DockLayout.shelfHeight)
        #expect(small.width < big.width)
        // Too many for the display still shrink them.
        #expect(DockLayout(applications: 60, others: 1, displayWidth: 1024, largestTile: 128).tile < 128)
    }
}

// MARK: The Dock following the settings

@MainActor private final class Services: DockServices {
    var launched: [String] = []
    var installed: [String: DockApplication] = [:]
    func find(_ identifier: String, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(installed[identifier]) }
    func identify(_ process: Int32, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(nil) }
    func launch(_ identifier: String, reply: @escaping @MainActor (String?) -> Void) { launched.append(identifier); reply(nil) }
    func reopen(_ process: Int32) {}
    func quit(_ process: Int32) {}
    func showTrash() {}
    func trash(_ files: [FilePath], reply: @escaping @MainActor (String?) -> Void) { reply(nil) }
    func trashIsEmpty(reply: @escaping @MainActor (Bool) -> Void) { reply(true) }
}

@MainActor private final class Shell: DockShell {
    var rectangles: [UInt32: DockTargets.Rectangle] = [:]
    func activate(app: UInt32) {}
    func activate(window: UInt32) {}
    func setTile(of toplevel: UInt32, _ rectangle: DockTargets.Rectangle) { rectangles[toplevel] = rectangle }
}

@MainActor @Suite struct DockFollowsSettingsTests {
    @MainActor private struct Rig {
        let window: NSWindow, view: DockView, dock: Dock, services: Services, shell: Shell
        var lines: [String] = []
        init() {
            NSApplication.shared._backend = OffscreenBackendProvider()
            window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 105), styleMask: [],
                              backing: .buffered, defer: false)
            view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 105))
            view.autoresizingMask = [.width, .height]
            window.contentView = view
            services = Services(); shell = Shell()
            services.installed = ["a": DockApplication(identifier: "a", name: "A"), "b": DockApplication(identifier: "b", name: "B")]
            dock = Dock(window: window, view: view, services: services, shell: shell, displayWidth: 1024, displayHeight: 768)
            dock.keep(["a", "b"])
            window.orderFront(nil)
        }
    }

    private func click(_ view: DockView, _ window: NSWindow, tile: Int) {
        let r = view.frame(ofTile: tile)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            window.sendEvent(NSEvent.mouseEvent(with: type, location: NSPoint(x: r.midX, y: r.midY), modifierFlags: [],
                                                timestamp: 0, windowNumber: window.windowNumber, context: nil,
                                                eventNumber: 0, clickCount: 1, pressure: 1)!)
        }
    }

    @Test func theDockMovesToTheLeftAndBackAndClicksStillHitTheirTiles() {
        let r = Rig()
        var placed: [(DockPosition, Int32)] = []
        r.dock.onPlacement = { placed.append(($0, $1)) }
        var s = DockSettings()
        s.position = .left
        r.dock.apply(s)
        #expect(placed.count == 1 && placed[0].0 == .left && placed[0].1 == 75)
        // The surface is deep (shelf and room for labels) and long (the shelf's length).
        #expect(r.window.frame.width == 75 + DockView.sideLabelRoom)
        #expect(r.window.frame.height == r.dock.layout.width)
        // Along the edge the Finder is at the top and the Trash at the bottom; the tiles stand against the edge.
        let first = r.view.frame(ofTile: 0), last = r.view.frame(ofTile: r.dock.tiles.count - 1)
        #expect(first.midY > last.midY && first.minX == 6 && first.width == 64)
        #expect(r.view.inputRect.width == 75 && r.view.inputRect.minX == 0, "only the shelf takes the pointer")
        click(r.view, r.window, tile: 1)
        #expect(r.services.launched == ["b"], "a click on the second tile at the side starts the application")
        s.position = .right
        r.dock.apply(s)
        #expect(placed.count == 2 && placed[1].0 == .right)
        let right = r.view.frame(ofTile: 0)
        #expect(right.maxX == r.window.frame.width - 6 && r.view.inputRect.maxX == r.window.frame.width)
        click(r.view, r.window, tile: 0)
        #expect(r.services.launched == ["b", "a"])
        s.position = .bottom
        r.dock.apply(s)
        #expect(r.window.frame.height == 75 + DockView.labelRoom && r.window.frame.width == r.dock.layout.width)
        #expect(r.view.frame(ofTile: 0).minY == 6)
    }

    @Test func aSideDockUsesTheDisplaysHeightToFitAndTellsTheWindowServerWhereTheTilesAre() {
        var r = Rig()
        r.dock.trace = { r.lines.append($0) }
        var s = DockSettings()
        s.position = .left
        r.dock.apply(s)
        r.dock.running([ShellApplication(app: 1, appID: "x", processID: 10, isHidden: false,
                                         windows: [ShellWindow(id: 1, title: "W", isMinimized: false)])])
        r.dock.foreignToplevels([ForeignToplevelInfo(id: 9, title: "W", appID: "x", isMinimized: false)])
        // Not yet minimised: it will fly to the slot after the applications, along the left edge.
        guard let rect = r.shell.rectangles[9] else { Issue.record("no tile told"); return }
        #expect(rect.x == 6 && rect.width == 64 && rect.height == 64)
        #expect(rect.y > 0 && rect.y < 768)
        // Changing the position tells it again, from the other side.
        s.position = .right
        r.dock.apply(s)
        #expect(r.shell.rectangles[9]?.x == Int32(75 + DockView.sideLabelRoom - 6 - 64))
    }

    @Test func theSizeAndMagnificationAreFollowedLive() {
        let r = Rig()
        var zones: [Int32] = []
        r.dock.onPlacement = { _, zone in zones.append(zone) }
        var s = DockSettings()
        s.tileSize = 32
        r.dock.apply(s)
        #expect(r.dock.layout.tile == 32 && r.dock.layout.height == 43 && zones == [43])
        #expect(r.window.frame.height == 43 + DockView.labelRoom)
        s.magnification = true; s.largeSize = 96
        r.dock.apply(s)
        #expect(r.dock.largest == 96 && r.view.largest == 96 && zones == [43], "magnifying moves nothing")
        s.magnification = false
        r.dock.apply(s)
        #expect(r.dock.largest == nil)
        s.tileSize = 64
        r.dock.apply(s)
        #expect(r.dock.layout.tile == 64 && zones == [43, 75])
        _ = r.lines
    }

    @Test func theMinimiseEffectIsToldOnlyWhenChosenAndOnlyWhenItChanges() {
        let r = Rig()
        var told: [DockSettings.MinimizeEffect] = []
        r.dock.onMinimizeEffect = { told.append($0) }
        var s = DockSettings()
        r.dock.apply(s)
        s.tileSize = 50
        r.dock.apply(s)
        #expect(told.isEmpty, "never chosen: the WindowServer's own setting holds")
        s.minimizeEffect = .genie
        r.dock.apply(s)
        r.dock.apply(s)
        s.autohides = true
        r.dock.apply(s)
        s.minimizeEffect = .scale
        r.dock.apply(s)
        #expect(told == [.genie, .scale])
    }

    @Test func animateOpeningIsFollowedAndAStartStillBouncesOrNot() {
        var r = Rig()
        r.dock.trace = { r.lines.append($0) }
        #expect(r.view.animatesLaunch)
        var s = DockSettings()
        s.animatesLaunch = false
        r.dock.apply(s)
        #expect(!r.view.animatesLaunch)
        #expect(r.lines.contains { $0.hasPrefix("settings ") && $0.contains("launchanim=0") })
    }
}
