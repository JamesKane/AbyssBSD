// SPDX-License-Identifier: BSD-2-Clause
//
// The in-window menu strip (PHASE4 S6.3, ADR-0004): where no bar shows the
// application's menus, each document window shows them across its top.

import Foundation
import Testing
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
@testable @_spi(Otorongo) import AppKit

/// An app with no bar to show its menus, its main menu set, one window up.
@MainActor
private func stripApp(_ t: MenuTarget) -> (OffscreenBackendProvider, NSWindow) {
    let p = freshApp()
    p.showsMenuBar = false
    _MenuStripView._applicationName = "Converter"
    OffscreenMenuSurface.opened = []
    NSApp.mainMenu = sampleMenu(t)
    let w = window()
    w.makeKeyAndOrderFront(nil)
    return (p, w)
}

@MainActor
private func done() {
    MenuTracking.current?.clickedOutside()
    NSApp.mainMenu = nil
    NSApp._systemActivatedApplication(false)
    _MenuStripView._applicationName = nil
}

/// The middle of title `i`, in window base coordinates.
@MainActor
private func titlePoint(_ w: NSWindow, _ i: Int) throws -> NSPoint {
    let strip = try #require(w._menuStrip)
    let f = strip.convert(strip.titles[i].frame, to: nil)
    return NSPoint(x: f.midX, y: f.midY)
}

/// The middle of row `row` of the menu open from the strip, in window base
/// coordinates (it hangs from the title's bottom-left corner).
@MainActor
private func rowPoint(_ w: NSWindow, _ row: Int) throws -> NSPoint {
    let strip = try #require(w._menuStrip)
    let t = try #require(strip.tracker)
    let i = try #require(strip.openIndex)
    let f = strip.convert(strip.titles[i].frame, to: nil)
    let r = t.rows[row]
    return NSPoint(x: f.minX + 30, y: f.minY - r.y - r.height / 2)
}

@MainActor @Suite(.serialized) struct MenuStripTests {
    // MARK: Detection

    @Test func aBarThatShowsTheMenusMeansNoStrip() {
        let p = freshApp()
        defer { done() }
        #expect(p._showsMenuBar)
        NSApp.mainMenu = sampleMenu(MenuTarget())
        let w = window()
        #expect(w._menuStrip == nil)
        #expect(w.frame.height == 200 + FrameMetrics.titleBarHeight)
    }

    @Test func noBarMeansAStripOnATitledWindow() throws {
        let t = MenuTarget()
        let (p, w) = stripApp(t)
        defer { done() }
        #expect(!p._showsMenuBar)
        let strip = try #require(w._menuStrip)
        #expect(strip.titles.map(\.text) == ["Converter", "File", "Edit"])
        #expect(strip.titles.map(\.bold) == [true, false, false])
    }

    // MARK: Geometry

    @Test func theContentKeepsItsSizeAndTheStripSitsAboveIt() throws {
        let (_, w) = stripApp(MenuTarget())
        defer { done() }
        let strip = try #require(w._menuStrip)
        let h = _MenuStripView.height
        #expect(h == 22)
        #expect(w.contentView?.frame == NSRect(x: 0, y: 0, width: 300, height: 200))
        #expect(w.frame.height == 200 + h + FrameMetrics.titleBarHeight)
        #expect(strip.frame == NSRect(x: 0, y: 200, width: 300, height: h))
        #expect(w.contentRect(forFrameRect: w.frame).size == NSSize(width: 300, height: 200))
        #expect(w.frameRect(forContentRect: NSRect(x: 0, y: 0, width: 300, height: 200)).height == w.frame.height)
        // The class method knows nothing of the strip, as of the toolbar.
        #expect(NSWindow.frameRect(forContentRect: NSRect(x: 0, y: 0, width: 300, height: 200),
                                   styleMask: w.styleMask).height == 200 + FrameMetrics.titleBarHeight)
        // Titles touch, from the left edge; the app's name first.
        let xs = strip.titles.map(\.frame.minX)
        #expect(xs.first == 0)
        for (a, b) in zip(strip.titles, strip.titles.dropFirst()) { #expect(a.frame.maxX == b.frame.minX) }
    }

    @Test func aResizeKeepsTheStripUnderTheTitleBar() throws {
        let (_, w) = stripApp(MenuTarget())
        defer { done() }
        w.setContentSize(NSSize(width: 400, height: 120))
        let strip = try #require(w._menuStrip)
        #expect(w.contentView?.frame.size == NSSize(width: 400, height: 120))
        #expect(strip.frame == NSRect(x: 0, y: 120, width: 400, height: _MenuStripView.height))
    }

    @Test func theStripSitsAboveAToolbar() throws {
        let (_, w) = stripApp(MenuTarget())
        defer { done() }
        let toolbar = NSToolbar(identifier: "strip")
        w.toolbar = toolbar
        let strip = try #require(w._menuStrip)
        let tb = w._toolbarHeight
        #expect(w.contentView?.frame.size == NSSize(width: 300, height: 200))
        #expect(strip.frame.minY == 200 + tb)
        #expect(w.frame.height == 200 + tb + _MenuStripView.height + FrameMetrics.titleBarHeight)
    }

    // MARK: Which windows

    @Test func panelsAndBorderlessWindowsHaveNone() {
        _ = stripApp(MenuTarget())
        defer { done() }
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100),
                            styleMask: [.titled, .closable], backing: .buffered, defer: false)
        #expect(panel._menuStrip == nil)
        let bare = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [],
                            backing: .buffered, defer: false)
        #expect(bare._menuStrip == nil && bare.frame.height == 100)
        // An alert is a panel (this AppKit has no sheets).
        let alert = NSAlert()
        alert.messageText = "Hello"
        #expect(alert.window._menuStrip == nil)
    }

    // MARK: The main menu coming and going

    @Test func theStripComesAndGoesWithTheMainMenu() throws {
        let (_, w) = stripApp(MenuTarget())
        defer { done() }
        let withStrip = w.frame
        NSApp.mainMenu = nil
        #expect(w._menuStrip == nil)
        #expect(w.contentView?.frame.size == NSSize(width: 300, height: 200))
        #expect(w.frame.height == withStrip.height - _MenuStripView.height)
        #expect(w.frame.maxY == withStrip.maxY)          // the top edge stays
        NSApp.mainMenu = sampleMenu(MenuTarget())
        #expect(w._menuStrip != nil && w.frame == withStrip)
    }

    @Test func aChangedMenuChangesTheTitles() throws {
        let (_, w) = stripApp(MenuTarget())
        defer { done() }
        let main = try #require(NSApp.mainMenu)
        let view = NSMenu(title: "View")
        view.addItem(withTitle: "Zoom", action: nil, keyEquivalent: "")
        let item = NSMenuItem(title: "View", action: nil, keyEquivalent: "")
        item.submenu = view
        main.addItem(item)
        #expect(try #require(w._menuStrip).titles.map(\.text).dropFirst() == ["File", "Edit", "View"])
        main.item(withTitle: "File")?.isHidden = true
        #expect(try #require(w._menuStrip).titles.map(\.text).dropFirst() == ["Edit", "View"])
    }

    // MARK: Using it

    @Test func aClickOnATitleOpensItsMenuAndChoosingSendsTheAction() throws {
        let t = MenuTarget()
        let (_, w) = stripApp(t)
        defer { done() }
        click(try titlePoint(w, 1), in: w)
        let strip = try #require(w._menuStrip)
        #expect(strip.openIndex == 1)
        let open = try #require(MenuTracking.current)
        #expect(open.menu.title == "File")
        // It hangs from the title.
        if case .window(let anchorWindow, let rect)? = OffscreenMenuSurface.opened.last?.anchor {
            #expect(anchorWindow === w && rect == strip.convert(strip.titles[1].frame, to: nil))
        } else {
            Issue.record("the menu isn't anchored to the window")
        }
        open.pointerMoved(x: 10, y: open.rows[0].y + 2)
        open.pointerButton(pressed: false)
        #expect(t.log == ["new"])
        #expect(strip.openIndex == nil && MenuTracking.current == nil)
    }

    @Test func pressDragReleaseChoosesThroughTheWindow() throws {
        let t = MenuTarget()
        let (_, w) = stripApp(t)
        defer { done() }
        NSApp.sendEvent(mouse(.leftMouseDown, try titlePoint(w, 2), in: w))
        let strip = try #require(w._menuStrip)
        #expect(strip.openIndex == 2)
        // Edit: Copy is row 0.
        let copy = try rowPoint(w, 0)
        NSApp.sendEvent(mouse(.leftMouseDragged, copy, in: w))
        #expect(strip.tracker?.highlighted == 0)
        NSApp.sendEvent(mouse(.leftMouseUp, copy, in: w))
        #expect(t.log == ["copy"])
        #expect(MenuTracking.current == nil)
    }

    @Test func pointingAtAnotherTitleOpensItsMenuInstead() throws {
        let (_, w) = stripApp(MenuTarget())
        defer { done() }
        click(try titlePoint(w, 1), in: w)
        let strip = try #require(w._menuStrip)
        let first = try #require(strip.tracker)
        // Click, then point: no button held.
        NSApp.sendEvent(mouse(.mouseMoved, try titlePoint(w, 2), in: w))
        #expect(strip.openIndex == 2 && !first.isOpen)
        #expect(MenuTracking.current?.menu.title == "Edit")
        // Held: the same. (A press on another title opens that one.)
        NSApp.sendEvent(mouse(.leftMouseDown, try titlePoint(w, 1), in: w))
        #expect(strip.openIndex == 1)
        NSApp.sendEvent(mouse(.leftMouseDragged, try titlePoint(w, 0), in: w))
        #expect(strip.openIndex == 0)
        // Let go on the strip: the menu stays, to be pointed at.
        NSApp.sendEvent(mouse(.leftMouseUp, try titlePoint(w, 0), in: w))
        #expect(strip.openIndex == 0)
        // ← and → go round.
        NSApp.sendEvent(key(keyChar(NSLeftArrowFunctionKey), in: w))
        #expect(strip.openIndex == 2)
        NSApp.sendEvent(key(keyChar(NSRightArrowFunctionKey), in: w))
        #expect(strip.openIndex == 0)
    }

    @Test func aPressOnTheOpenTitleOrAwayOrEscapeClosesIt() throws {
        let t = MenuTarget()
        let (_, w) = stripApp(t)
        defer { done() }
        let strip = try #require(w._menuStrip)
        click(try titlePoint(w, 1), in: w)
        click(try titlePoint(w, 1), in: w)
        #expect(strip.openIndex == nil && MenuTracking.current == nil)
        click(try titlePoint(w, 1), in: w)
        let probe = Probe("content", NSRect(x: 0, y: 0, width: 300, height: 200))
        w.contentView?.addSubview(probe)
        click(NSPoint(x: 150, y: 20), in: w)
        #expect(strip.openIndex == nil && MenuTracking.current == nil)
        #expect(probe.log.isEmpty, "the click that dismissed the menu went no further")
        click(try titlePoint(w, 1), in: w)
        NSApp.sendEvent(key("\u{1b}", in: w))
        #expect(strip.openIndex == nil && MenuTracking.current == nil && t.log.isEmpty)
    }

    @Test func disabledItemsCannotBeChosen() throws {
        let t = MenuTarget()
        let (_, w) = stripApp(t)
        defer { done() }
        click(try titlePoint(w, 2), in: w)
        let open = try #require(MenuTracking.current)
        // Paste: the target says no; Nowhere: nothing handles it.
        let paste = try #require(open.rows.firstIndex { $0.item.title == "Paste" })
        let nowhere = try #require(open.rows.firstIndex { $0.item.title == "Nowhere" })
        #expect(!open.rows[paste].isChoosable && !open.rows[nowhere].isChoosable)
        open.pointerMoved(x: 10, y: open.rows[paste].y + 2)
        open.pointerButton(pressed: false)
        #expect(t.log.isEmpty && open.isOpen)
    }

    @Test func keyEquivalentsStillWork() throws {
        let t = MenuTarget()
        let (_, w) = stripApp(t)
        defer { done() }
        NSApp.sendEvent(menuEvent("n", .command, in: w))
        #expect(t.log == ["new"])
    }

    @Test func theAppMenuIsTheFirstTitle() throws {
        let t = MenuTarget()
        let (_, w) = stripApp(t)
        defer { done() }
        click(try titlePoint(w, 0), in: w)
        #expect(MenuTracking.current?.menu.title == "Converter")
    }

    // MARK: Active and inactive

    @Test func theStripFollowsTheActiveWindow() throws {
        let (_, w) = stripApp(MenuTarget())
        defer { done() }
        NSApp._systemActivatedApplication(true)
        let other = window()
        other.makeKeyAndOrderFront(nil)
        let a = try #require(w._menuStrip), b = try #require(other._menuStrip)
        #expect(!a.isActive && b.isActive)
        // Opening a menu from a window behind makes it key.
        click(try titlePoint(w, 1), in: w)
        #expect(w.isKeyWindow && a.isActive && !b.isActive && a.openIndex == 1)
        // Another window coming forward closes it.
        other.makeKeyAndOrderFront(nil)
        #expect(a.openIndex == nil && MenuTracking.current == nil)
        NSApp._systemActivatedApplication(false)
        #expect(!b.isActive)
    }

    @Test func theStripIsDrawnInTheBarsLook() throws {
        let (p, w) = stripApp(MenuTarget())
        defer { done() }
        NSApp._systemActivatedApplication(true)
        w.display()
        let image = try #require(p.backends.last { $0.window === w }?.image)
        // The strip's top row, under the title bar: the band's white, not a
        // black screen corner at either end.
        let top = Int(FrameMetrics.titleBarHeight) + 1
        for x in [0, 3, 150, 296, 299] {
            let px = image.pixel(x: x, y: top)
            #expect(px.r > 0xF0 && px.g > 0xF0 && px.b > 0xF0, "x \(x): \(px)")
        }
        // The bar's two rules along the strip's foot.
        let foot = image.pixel(x: 150, y: Int(FrameMetrics.titleBarHeight) + 21)
        #expect(foot.r == 0x75)
        // An open title is the highlight's blue.
        click(try titlePoint(w, 1), in: w)
        w.display()
        let open = try #require(p.backends.last { $0.window === w }?.image)
        let strip = try #require(w._menuStrip)
        let blue = open.pixel(x: Int(strip.titles[1].frame.minX) + 2, y: top + 4)
        #expect(blue.b > 0xA0 && blue.r < 0x60, "\(blue)")
        // OTO_STRIP_PNG=<prefix> keeps the renders, to look at: open, with
        // its menu, and with the application behind.
        if let out = ProcessInfo.processInfo.environment["OTO_STRIP_PNG"] {
            FileManager.default.createFile(atPath: out + "-open.png", contents: open.pngData())
            FileManager.default.createFile(atPath: out + "-menu.png",
                                           contents: OffscreenMenuSurface.opened.last?.image?.pngData())
        }
        // Behind: the titles grey, as nothing in the bar is.
        NSApp._systemActivatedApplication(false)
        w.display()
        let behind = try #require(p.backends.last { $0.window === w }?.image)
        if let out = ProcessInfo.processInfo.environment["OTO_STRIP_PNG"] {
            FileManager.default.createFile(atPath: out + "-inactive.png", contents: behind.pngData())
        }
        func darkest(_ image: CGImage) -> UInt8 {
            var least: UInt8 = 255
            let t = strip.titles[2].frame
            for y in top..<(top + 20) {
                for x in Int(t.minX)..<Int(t.maxX) { least = min(least, image.pixel(x: x, y: y).r) }
            }
            return least
        }
        #expect(darkest(open) < 0x30 && darkest(behind) > 0x60)
    }

    @Test func aStripMatchesItsGolden() throws {
        let (p, w) = stripApp(MenuTarget())
        defer { done() }
        NSApp._systemActivatedApplication(true)
        w.title = "Untitled"
        w.display()
        let image = try #require(p.backends.last { $0.window === w }?.image)
        // The title bar and the strip, the whole width.
        let h = Int(FrameMetrics.titleBarHeight + _MenuStripView.height)
        let top = try #require(image.cropping(to: CGRect(x: 0, y: 0, width: image.width, height: h)))
        let file = goldensDir.appendingPathComponent("menu-strip.png")
        if ProcessInfo.processInfo.environment["OTO_GOLDEN_UPDATE"] == "appkit" {
            try FileManager.default.createDirectory(at: goldensDir, withIntermediateDirectories: true)
            try #require(top.pngData()).write(to: file)
            return
        }
        let golden = try #require(CGImage.decodePNG(try Data(contentsOf: file)), "missing golden menu-strip.png")
        #expect(worst(top, golden) <= 1, "the strip differs from its golden")
    }
}
