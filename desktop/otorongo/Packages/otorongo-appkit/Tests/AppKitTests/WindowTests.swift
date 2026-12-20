// SPDX-License-Identifier: BSD-2-Clause

import Testing
@_spi(Otorongo) import OtoIPC
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
import WaylandClient

@MainActor
final class Recorder: NSWindowDelegate {
    var log: [String] = []
    var allowClose = true
    func windowShouldClose(_ sender: NSWindow) -> Bool { log.append("should close"); return allowClose }
    func windowWillClose(_ notification: Notification) { log.append("will close") }
    func windowDidBecomeKey(_ notification: Notification) { log.append("key") }
    func windowDidResignKey(_ notification: Notification) { log.append("resign key") }
    func windowDidMiniaturize(_ notification: Notification) { log.append("minimised") }
    func windowDidResize(_ notification: Notification) { log.append("resized") }
}

@MainActor
final class Quitter: NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

/// (b, g, r, a) of the offscreen image at (x, y), top-left origin.
func pixel(_ image: CGImage, _ x: Int, _ y: Int) -> (UInt8, UInt8, UInt8, UInt8) {
    let data = image.dataProvider!.data! as Data
    let i = y * image.bytesPerRow + x * 4
    return (data[i], data[i + 1], data[i + 2], data[i + 3])
}

@MainActor @Suite(.serialized) struct WindowTests {
    @Test func aTitledFrameIsTheContentPlusTheTitleBar() {
        _ = freshApp()
        let w = window(NSSize(width: 300, height: 200))
        #expect(w.frame == NSRect(x: 100, y: 100, width: 300, height: 223))
        #expect(w.contentRect(forFrameRect: w.frame) == NSRect(x: 100, y: 100, width: 300, height: 200))
        #expect(w.contentView?.frame == NSRect(x: 0, y: 0, width: 300, height: 200))
        let b = window(NSSize(width: 50, height: 50), style: .borderless)
        #expect(b.frame.size == NSSize(width: 50, height: 50))
        #expect(!b.canBecomeKey)
    }

    /// The title bar AppKit draws is FrameArt's, pixel for pixel, where
    /// the art is opaque: one implementation for both sides of the wire.
    @Test func theTitleBarIsAppearancesFrameArt() throws {
        let provider = freshApp()
        let w = window(NSSize(width: 287, height: 314), style: [.titled, .closable])
        w.title = "About This Mac"
        w.makeKeyAndOrderFront(nil)
        w.display()          // becoming key redraws on the next turn of the loop; draw now
        let image = try #require(provider.backends.last?.image)
        let art = try FrameArt.titleBar(w._frameKey)
        var compared = 0
        for y in 0..<art.height {
            for x in 0..<art.width {
                let a = art.pixel(x, y)
                guard a.a == 255 else { continue }
                let p = pixel(image, x, y)
                // Within one level, the goldens' tolerance: at its antialiased
                // edges the bar lies over the window's own body, not nothing.
                let close = abs(Int(p.0) - Int(a.b)) <= 1 && abs(Int(p.1) - Int(a.g)) <= 1 && abs(Int(p.2) - Int(a.r)) <= 1
                #expect(close, "at \(x), \(y): window \(p) art \(a)")
                compared += 1
                if !close { return }
            }
        }
        #expect(compared > 287 * 15)
    }

    /// About This Mac's style: close only. Minimise and zoom are grey, and
    /// there is no grow box (the aboutgui reference).
    @Test func theStyleMaskDecidesTheLightsAndTheGrowBox() throws {
        let provider = freshApp()
        let panel = window(NSSize(width: 200, height: 100), style: [.titled, .closable])
        #expect(panel._frameKey.disabled == [.minimize, .zoom])
        let full = window(NSSize(width: 200, height: 100))
        #expect(full._frameKey.disabled.isEmpty)
        panel.orderFront(nil); full.orderFront(nil)
        let a = try #require(provider.backends[0].image), b = try #require(provider.backends[1].image)
        // The grip's corner: drawn only on the resizable window.
        var differ = false
        for y in (a.height - 12)..<a.height { for x in (a.width - 12)..<a.width where pixel(a, x, y) != pixel(b, x, y) { differ = true } }
        #expect(differ)
        // A disabled light does nothing.
        click(NSPoint(x: 59, y: panel.frame.height - 10), in: panel)     // zoom box centre
        #expect(!panel.isZoomed)
    }

    @Test func theBackgroundColorIsNeverNilAndUnsetDrawsThePinstripe() throws {
        let provider = freshApp()
        let w = window(NSSize(width: 60, height: 40), style: .borderless)
        w.orderFront(nil)
        func column() throws -> [[UInt8]] {
            w.display()
            let image = try #require(provider.backends.last?.image)
            return (10..<18).map { y in
                let p = pixel(image, 30, y)
                return [p.0, p.1, p.2, p.3]
            }
        }
        let pinstripe = try column()
        let unset: NSColor = w.backgroundColor
        w.backgroundColor = NSColor(calibratedRed: 1, green: 0, blue: 0, alpha: 1)
        #expect(try column() == Array(repeating: [0, 0, 255, 255], count: 8))
        w.backgroundColor = nil
        #expect(try column() == pinstripe)
        w.backgroundColor = .black
        w.backgroundColor = unset          // saved and put back
        #expect(try column() == pinstripe)
    }

    @Test func aWindowKeptWhenClosedStaysInTheListAndComesBackAfresh() {
        let provider = freshApp()
        let w = window()
        w.isReleasedWhenClosed = false
        defer { w.isReleasedWhenClosed = true; w.close() }
        w.makeKeyAndOrderFront(nil)
        w.miniaturize(nil)
        w.close()
        #expect(NSApp.windows.contains { $0 === w } && !w.isVisible && !w.isMiniaturized)
        #expect(NSApp.keyWindow == nil && NSApp.mainWindow == nil)
        w.makeKeyAndOrderFront(nil)
        #expect(w.isVisible && w.isKeyWindow && provider.backends.last?.isShown == true)
        #expect(provider.backends.last?.isClosed == false)
    }

    /// A kept, closed window doesn't count as open when the app asks whether
    /// its last window has gone, whichever of the two closes last.
    @Test(arguments: [true, false])
    func closingTheLastOpenWindowAsksToQuitOnce(keptFirst: Bool) {
        _ = freshApp()
        let kept = window(), other = window()
        kept.isReleasedWhenClosed = false
        let quitter = Quitter()
        NSApp.delegate = quitter
        var exits = 0
        NSApp._exit = { _ in exits += 1 }
        defer {
            NSApp.delegate = nil
            NSApp._exit = { exit($0) }
            kept.isReleasedWhenClosed = true
            kept.close()
        }
        kept.orderFront(nil)
        other.orderFront(nil)
        let order = keptFirst ? [kept, other] : [other, kept]
        order[0].close()
        #expect(exits == 0)
        order[1].close()
        #expect(exits == 1)
        kept.close()                  // already closed: not asked again
        #expect(exits == 1)
    }

    @Test func theCloseLightAsksTheDelegateThenCloses() {
        _ = freshApp()
        let w = window()
        let d = Recorder()
        w.delegate = d
        w.makeKeyAndOrderFront(nil)
        let close = NSPoint(x: 15, y: w.frame.height - 10)
        d.allowClose = false
        click(close, in: w)
        #expect(w.isVisible && d.log.contains("should close"))
        d.allowClose = true
        click(close, in: w)
        // Asked, then told, then (closing the key window) resigned.
        #expect(!w.isVisible && d.log.suffix(3) == ["should close", "will close", "resign key"])
        #expect(!NSApp.windows.contains { $0 === w })
    }

    @Test func aLightActsOnlyWhenReleasedOverIt() {
        _ = freshApp()
        let w = window()
        w.makeKeyAndOrderFront(nil)
        let zoom = NSPoint(x: 59, y: w.frame.height - 10)
        NSApp.sendEvent(mouse(.leftMouseDown, zoom, in: w))
        NSApp.sendEvent(mouse(.leftMouseDragged, NSPoint(x: 150, y: 50), in: w))
        NSApp.sendEvent(mouse(.leftMouseUp, NSPoint(x: 150, y: 50), in: w))
        #expect(!w.isZoomed)
        click(zoom, in: w)
        #expect(w.isZoomed && w.frame == w.screen!.visibleFrame)
        let zoomAgain = NSPoint(x: 59, y: w.frame.height - 10)
        click(zoomAgain, in: w)
        #expect(!w.isZoomed && w.frame == NSRect(x: 100, y: 100, width: 300, height: 223))
    }

    @Test func hoveringTheLightsLightsAllThree() {
        _ = freshApp()
        let w = window()
        w.makeKeyAndOrderFront(nil)
        NSApp.sendEvent(mouse(.mouseMoved, NSPoint(x: 37, y: w.frame.height - 10), in: w))
        #expect(w._frameKey.lights == .hover)
        NSApp.sendEvent(mouse(.mouseMoved, NSPoint(x: 150, y: 50), in: w))
        #expect(w._frameKey.lights == .normal)
    }

    /// A pointer that enters the window straight over the lights shows the
    /// symbols without moving first (Wayland's `enter` carries a position).
    @Test func enteringOverTheLightsLightsAllThree() {
        _ = freshApp()
        let w = window()
        w.makeKeyAndOrderFront(nil)
        NSApp.sendEvent(mouse(.mouseEntered, NSPoint(x: 37, y: w.frame.height - 10), in: w))
        #expect(w._frameKey.lights == .hover)
        NSApp.sendEvent(mouse(.mouseExited, NSPoint(x: 37, y: w.frame.height - 10), in: w))
        #expect(w._frameKey.lights == .normal)
    }

    @Test func theTitleBarMovesAndTheGrowBoxResizes() {
        let provider = freshApp()
        let w = window()
        w.makeKeyAndOrderFront(nil)
        click(NSPoint(x: 150, y: w.frame.height - 10), in: w)
        click(NSPoint(x: w.frame.width - 3, y: 3), in: w)
        let b = provider.backends.last!
        #expect(b.moves == 1 && b.resizes == 1)
    }

    @Test func minimisingIsAnnounced() {
        _ = freshApp()
        let w = window()
        let d = Recorder()
        w.delegate = d
        w.makeKeyAndOrderFront(nil)
        click(NSPoint(x: 37, y: w.frame.height - 10), in: w)
        #expect(w.isMiniaturized && !w.isVisible && d.log.contains("minimised"))
    }

    @Test func oneWindowIsKeyAtATime() {
        _ = freshApp()
        let a = window(), b = window()
        let da = Recorder()
        a.delegate = da
        a.makeKeyAndOrderFront(nil)
        b.makeKeyAndOrderFront(nil)
        #expect(!a.isKeyWindow && b.isKeyWindow && NSApp.keyWindow === b)
        #expect(da.log == ["key", "resign key"])
    }

    @Test func positionIsAHintTheBackendIsGiven() {
        let provider = freshApp()
        let w = window()
        w.center()
        let s = w.screen!.visibleFrame
        #expect(w.frame.midX.rounded() == s.midX.rounded())
        #expect(provider.backends.last?.placementHint == w.frame.origin)
    }

    @Test func resizingTheWindowResizesItsContent() {
        _ = freshApp()
        let w = window(NSSize(width: 300, height: 200))
        let d = Recorder()
        w.delegate = d
        let fill = NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 200))
        fill.autoresizingMask = [.width, .height]
        w.contentView!.addSubview(fill)
        w.setContentSize(NSSize(width: 400, height: 250))
        #expect(w.contentView?.frame.size == NSSize(width: 400, height: 250))
        #expect(fill.frame.size == NSSize(width: 400, height: 250))
        #expect(d.log == ["resized"])
    }
}

@MainActor @Suite(.serialized) struct PanelAndFrontTests {
    @Test func aPanelIsKeptWhenClosedAndAWindowIsNot() {
        _ = freshApp()
        let content = NSRect(x: 0, y: 0, width: 100, height: 80)
        let panel = NSPanel(contentRect: content, styleMask: [.titled, .closable], backing: .buffered, defer: false)
        #expect(!panel.isReleasedWhenClosed && window().isReleasedWhenClosed)
    }

    /// Apple's page: the delegate is asked when the last window closes,
    /// "regardless of whether there are still panels open".
    @Test func theLastWindowIsAskedAboutWhatEverPanelsAreOpen() {
        _ = freshApp()
        let asked = QuitAsker()
        NSApp.delegate = asked
        defer { NSApp.delegate = nil }
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 100, height: 80), styleMask: [.titled, .closable],
                            backing: .buffered, defer: false)
        let a = window(), b = window()
        a.orderFront(nil); b.orderFront(nil); panel.orderFront(nil)
        a.close()
        #expect(asked.times == 0)
        b.close()
        #expect(asked.times == 1, "with the panel still open")
        panel.close()
        #expect(asked.times == 1, "a panel closing asks nothing")
    }

    /// A kept window that nothing holds any more goes, and its surface with
    /// it; one opened again is held again.
    @Test func aClosedWindowNobodyHoldsGoes() {
        _ = freshApp()
        weak var gone: NSWindow?
        weak var back: NSWindow?
        do {
            let a = window(), b = window()
            a.isReleasedWhenClosed = false
            b.isReleasedWhenClosed = false
            a.orderFront(nil); b.orderFront(nil)
            a.close(); b.close()
            #expect(NSApp.windows.count == 2, "listed while we hold them")
            b.orderFront(nil)
            (gone, back) = (a, b)
        }
        #expect(gone == nil && back != nil)
        #expect(NSApp.windows.count == 1 && NSApp.windows.first === back)
    }

    /// Much Mac code leaves `isReleasedWhenClosed` true and shows a window
    /// it still holds again.
    @Test func aReleasedWindowStillHeldWorksAgain() throws {
        let system = freshApp()
        let w = window()
        w.makeKeyAndOrderFront(nil)
        w.close()
        w.makeKeyAndOrderFront(nil)
        #expect(w.isVisible && NSApp.window(withWindowNumber: w.windowNumber) === w)
        #expect(system.backends.last?.isShown == true)
    }

    @Test func aWindowNeverShownGoesWhenUnheld() {
        _ = freshApp()
        weak var gone: NSWindow?
        do {
            let w = window()
            gone = w
            #expect(NSApp.windows.contains { $0 === w }, "listed while held")
        }
        #expect(gone == nil && NSApp.windows.isEmpty)
    }

    /// With no window at all, reopening asks for an untitled one; a hidden
    /// app is shown.
    @Test func reopeningWithNoWindowAsksForAnUntitledOne() {
        _ = freshApp()
        let opener = Opener()
        NSApp.delegate = opener
        defer { NSApp.delegate = nil }
        NSApp._reopen()
        #expect(opener.opened == 1)
        let w = window()
        w.orderFront(nil)
        NSApp._reopen()
        #expect(opener.opened == 1)
        NSApp.hide(nil)
        NSApp._reopen()
        #expect(!NSApp.isHidden && w.isVisible && opener.opened == 1)
    }

    /// A surface in a shell layer is not one of the application's windows:
    /// the Finder's desktop, always on screen, must not stand for a window,
    /// or a click on its Dock tile never opens one (the HIG's "Clicking in
    /// the Dock").
    @Test func aDesktopLayerWindowIsNotAWindowToReopen() {
        _ = freshApp()
        let opener = Opener()
        NSApp.delegate = opener
        defer { NSApp.delegate = nil }
        let desktop = window()
        desktop._layerPlacement = LayerPlacement(level: .background, edges: [.top, .bottom, .left, .right],
                                                 exclusiveZone: -1, name: "desktop")
        desktop.orderFront(nil)
        NSApp._reopen()
        #expect(opener.opened == 1)
    }

    /// With every window minimised, the last one minimised comes back.
    @Test func reopeningBringsBackTheLastMinimisedWindow() {
        _ = freshApp()
        let first = window(), second = window()
        first.orderFront(nil); second.orderFront(nil)
        second.miniaturize(nil)
        first.miniaturize(nil)
        NSApp._reopen()
        #expect(!first.isMiniaturized && second.isMiniaturized)
    }

    @Test func aScrollEventsPointsAreItsScrollingDeltas() {
        let e = NSEvent._scrollEvent(location: .zero, deltaX: 0, deltaY: -15, modifierFlags: [], timestamp: 0,
                                     windowNumber: 1)
        #expect(e.scrollingDeltaY == -15 && e.deltaY == -1.5 && e.hasPreciseScrollingDeltas)
    }

    @Test func aWindowAlreadyOnScreenIsAskedForward() throws {
        let system = freshApp()
        let w = window()
        w.makeKeyAndOrderFront(nil)
        let backend = try #require(system.backends.last)
        #expect(backend.activations == 0, "newly on screen")
        w.makeKeyAndOrderFront(nil)
        #expect(backend.activations == 1)
        w.orderFront(nil)
        #expect(backend.activations == 1, "orderFront changes no key window")
        w.orderOut(nil)
        w.makeKeyAndOrderFront(nil)
        #expect(backend.activations == 1)
    }
}

@MainActor private final class QuitAsker: NSObject, NSApplicationDelegate {
    var times = 0
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        times += 1
        return false
    }
}

@MainActor @Suite(.serialized) struct ActivationTests {
    @Test func theSystemsWordMakesTheAppActiveAndNotifiesInOrder() {
        _ = freshApp()
        let heard = ActivationEars()
        NSApp.delegate = heard
        defer { NSApp.delegate = nil; NSApp._systemActivatedApplication(false) }
        NSApp._systemActivatedApplication(false)
        heard.said = []
        NSApp._systemActivatedApplication(true)
        NSApp._systemActivatedApplication(true)
        #expect(NSApp.isActive)
        NSApp._systemActivatedApplication(false)
        #expect(!NSApp.isActive)
        #expect(heard.said == ["will become, false", "did become, true", "will resign, true", "did resign, false"])
    }

    /// With a system that doesn't say, a window's being active does; going
    /// from one window of the app to another keeps it active.
    @Test func otherwiseTheAppIsActiveWhileAWindowOfItIs() {
        _ = freshApp()
        defer { NSApp._systemActivatedApplication(false) }
        let a = window(), b = window()
        a.orderFront(nil); b.orderFront(nil)
        a._backendActivated(true)
        #expect(NSApp.isActive)
        b._backendActivated(true)
        a._backendActivated(false)
        #expect(NSApp.isActive)
        b._backendActivated(false)
        #expect(!NSApp.isActive)
    }

    @Test func hidingTheOthersAndShowingAllAreAskedOfTheSystem() {
        let system = freshApp()
        NSApp.hideOtherApplications(nil)
        NSApp.unhideAllApplications(nil)
        #expect(system.requestsOfOthers.suffix(2) == ["hide others", "unhide all"])
    }

    /// Reopening asks the delegate, says whether a window is on screen, and
    /// unless told no brings one back and comes forward.
    @Test func reopeningAsksTheDelegate() throws {
        let system = freshApp()
        let reopen = ReopenEars()
        NSApp.delegate = reopen
        defer { NSApp.delegate = nil }
        let w = window()
        w.makeKeyAndOrderFront(nil)
        let backend = try #require(system.backends.last)
        NSApp._reopen()
        #expect(reopen.visible == [true] && backend.activations == 1)
        w.miniaturize(nil)
        NSApp._reopen()
        #expect(reopen.visible == [true, true] && !w.isMiniaturized, "minimised counts, and comes back")
        reopen.visible.removeLast()
        w.orderOut(nil)
        reopen.answer = false
        NSApp._reopen()
        #expect(reopen.visible == [true, false] && backend.activations == 2)
    }

    /// An app that is behind doesn't call a window key until the system
    /// does (it may refuse to bring it forward).
    @Test func anAppBehindClaimsNoKeyWindowByAsking() throws {
        let system = freshApp()
        defer { system.reportsApplicationActive = false }
        let a = window(), b = window()
        a.makeKeyAndOrderFront(nil)
        b.makeKeyAndOrderFront(nil)
        system.reportsApplicationActive = true
        NSApp._systemActivatedApplication(false)
        b._backendActivated(false)
        a.makeKeyAndOrderFront(nil)
        #expect(NSApp.keyWindow == nil && !a.isKeyWindow)
        #expect(try #require(system.backends.first).activations == 1, "it was asked for")
        a._backendActivated(true)
        #expect(NSApp.keyWindow === a)
    }

    /// With no window there is still an application to ask for, and to say
    /// its menus' place of.
    @Test func anAppWithNoWindowSaysItsMenusAndAsksForItself() {
        let system = freshApp()
        NSApp._publishService()
        // Whatever was published, "" where a test has nowhere to publish
        // (the live test has the whole way).
        #expect(system.applicationMenuAddress == NSApp._menuAddress ?? "")
        let before = system.activationRequests
        NSApp.activate()
        #expect(system.activationRequests == before + 1)
        let w = window()
        w.makeKeyAndOrderFront(nil)
        NSApp.activate()
        #expect(system.activationRequests == before + 1, "a window asks for itself")
    }

    @Test func activateAsksForAWindowForward() throws {
        let system = freshApp()
        let w = window()
        w.makeKeyAndOrderFront(nil)
        let backend = try #require(system.backends.last)
        NSApp.activate()
        NSApp.activate(ignoringOtherApps: true)
        #expect(backend.activations == 2)
    }
}

@MainActor private final class ActivationEars: NSObject, NSApplicationDelegate {
    var said: [String] = []
    private func hear(_ what: String) { said.append("\(what), \(NSApp.isActive)") }
    func applicationWillBecomeActive(_ notification: Notification) { hear("will become") }
    func applicationDidBecomeActive(_ notification: Notification) { hear("did become") }
    func applicationWillResignActive(_ notification: Notification) { hear("will resign") }
    func applicationDidResignActive(_ notification: Notification) { hear("did resign") }
}

@MainActor private final class ReopenEars: NSObject, NSApplicationDelegate {
    var visible: [Bool] = []
    var answer = true
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        visible.append(flag)
        return answer
    }
}

@MainActor private final class Opener: NSObject, NSApplicationDelegate {
    var opened = 0
    func applicationOpenUntitledFile(_ sender: NSApplication) -> Bool {
        opened += 1
        return true
    }
}

/// A delegate that fills its menu as it opens, and says what it heard.
@MainActor private final class Filler: NSObject, NSMenuDelegate {
    var heard: [String] = []
    var filled = 0
    func menuNeedsUpdate(_ menu: NSMenu) {
        heard.append("update \(menu.title)")
        guard menu.title == "Recent", menu.numberOfItems == 0 else { return }
        filled += 1
        menu.addItem(withTitle: "One", action: Selector("openOne:"), keyEquivalent: "1")
    }
    func menuWillOpen(_ menu: NSMenu) { heard.append("will \(menu.title)") }
    func menuDidClose(_ menu: NSMenu) { heard.append("did \(menu.title)") }
}

@MainActor @Suite(.serialized) struct MenuDelegateTests {
    @Test func aMenuShownHereIsFilledOpenedAndClosed() throws {
        _ = freshApp()
        let w = window()
        w.orderFront(nil)
        let filler = Filler()
        let menu = NSMenu(title: "Recent")
        menu.delegate = filler
        var ended = false
        let tracker = try #require(MenuTracking.begin(menu, in: w, anchor: .zero, checked: nil) { _ in ended = true })
        #expect(menu.numberOfItems == 1 && filler.heard == ["update Recent", "will Recent"])
        tracker.clickedOutside()
        #expect(ended && filler.heard.last == "did Recent")
    }

    @Test func aSubmenuIsToldItClosedAndAKeyValidatesOnlyItsItem() throws {
        _ = freshApp()
        let w = window()
        w.orderFront(nil)
        let filler = Filler()
        let top = NSMenu(title: "Top"), under = NSMenu(title: "Under")
        under.delegate = filler
        under.addItem(withTitle: "x", action: nil, keyEquivalent: "")
        top.setSubmenu(under, for: top.addItem(withTitle: "Under", action: nil, keyEquivalent: ""))
        let tracker = try #require(MenuTracking.begin(top, in: w, anchor: .zero, checked: nil))
        #expect(tracker.openChild(0))
        tracker.clickedOutside()
        #expect(filler.heard == ["update Under", "will Under", "did Under"])

        let asked = Validator()
        let keys = NSMenu(title: "Keys")
        for (title, key) in [("a", "a"), ("b", "b")] {
            let item = keys.addItem(withTitle: title, action: Selector("run:"), keyEquivalent: key)
            item.target = asked
        }
        let press = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: .command,
                                                  timestamp: 0, windowNumber: 0, context: nil, characters: "b",
                                                  charactersIgnoringModifiers: "b", isARepeat: false, keyCode: 0))
        _ = keys.performKeyEquivalent(with: press)
        #expect(asked.asked == ["b"])
    }

    /// The menu bar's word reaches the delegate, and the published menus
    /// have what it filled in, a submenu's too.
    /// An item's picture is published fitted to a menu's square, at two
    /// pixels a point, and makes room in a menu drawn here.
    @Test func anItemsImageIsPublishedAndDrawn() throws {
        _ = freshApp()
        let red = NSImage(size: NSSize(width: 64, height: 32))
        red.lockFocus()
        NSColor.red.set()
        NSBezierPath(rect: NSRect(x: 0, y: 0, width: 64, height: 32)).fill()
        red.unlockFocus()
        let sent = try #require(MenuExport.picture(red))
        #expect(sent.width == 32 && sent.height == 16 && sent.scale == 2)
        // Premultiplied BGRA: opaque red.
        #expect(Array(sent.pixels[0..<4]) == [0, 0, 255, 255])

        let menu = NSMenu(title: "Pictures")
        let item = menu.addItem(withTitle: "Red", action: nil, keyEquivalent: "")
        let w = window()
        w.orderFront(nil)
        let plain = try #require(MenuTracking.begin(menu, in: w, anchor: .zero, checked: nil)).size.width
        item.image = red
        let pictured = try #require(MenuTracking.begin(menu, in: w, anchor: .zero, checked: nil)).size.width
        #expect(pictured == plain + MenuMetrics.imageRoom)
        MenuTracking.current?.clickedOutside()
    }

    @Test func theBarOpeningAMenuFillsWhatIsPublished() {
        _ = freshApp()
        let filler = Filler()
        let main = NSMenu(title: "Main"), file = NSMenu(title: "File"), recent = NSMenu(title: "Recent")
        file.delegate = filler
        recent.delegate = filler
        let fileItem = main.addItem(withTitle: "File", action: nil, keyEquivalent: "")
        main.setSubmenu(file, for: fileItem)
        let recentItem = file.addItem(withTitle: "Recent", action: nil, keyEquivalent: "")
        file.setSubmenu(recent, for: recentItem)
        NSApp.mainMenu = main
        defer { NSApp.mainMenu = nil }
        let export = MenuExport(app: NSApp)
        #expect(export.currentModel().commands.isEmpty)
        export.menu(0, willBeShown: true)
        #expect(filler.heard == ["update File", "update Recent", "will File"])
        export.menusChanged()
        #expect(export.currentModel().commands.map(\.title) == ["One"])
        export.menu(0, willBeShown: false)
        export.menu(7, willBeShown: true)
        #expect(filler.heard.last == "did File")
    }
}

@Responder @MainActor private final class Validator: NSResponder, NSMenuItemValidation {
    var asked: [String] = []
    @IBAction func run(_ sender: Any?) {}
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        asked.append(menuItem.title)
        return false
    }
}

