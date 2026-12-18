// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock's auto-hide (PHASE7 S7): the state machine with numbers for a clock, and the Dock with an injected
// clock. Nothing sleeps.

import Testing
import FinderCore
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
import WaylandClient
@testable import DockCore

@Suite struct DockAutoHideMathTests {
    @Test func offByDefaultAndInViewWhenOff() {
        let h = DockAutoHide()
        #expect(!h.enabled && h.slide(at: 5) == 0 && !h.isHidden(at: 5))
    }

    @Test func turnedOnItIsOutOfSightAtOnce() {
        var h = DockAutoHide()
        h.setEnabled(true, at: 0)
        #expect(h.slide(at: 0) == 1 && h.isHidden(at: 0) && h.wake(at: 0) == nil)
        h.setEnabled(false, at: 1)
        #expect(h.slide(at: 1) == 0 && !h.isHidden(at: 1))
    }

    @Test func thePointerBringsItInOverTheDurationAndItGoesAfterTheDelay() {
        var h = DockAutoHide()
        h.setEnabled(true, at: 0)
        h.pointerEntered(at: 10)
        #expect(h.slide(at: 10) == 1 && h.wake(at: 10) == 1.0 / 60)
        let mid = h.slide(at: 10 + DockAutoHide.duration / 2)
        #expect(abs(mid - 0.5) < 1e-9, "eased, and half way at half the time")
        #expect(h.slide(at: 10 + DockAutoHide.duration) == 0 && h.slide(at: 99) == 0)
        h.tick(at: 10.5)
        #expect(h.wake(at: 10.5) == nil, "in view and the pointer on it: nothing to wait for")
        h.pointerLeft(at: 11)
        #expect(abs((h.wake(at: 11) ?? -1) - DockAutoHide.hideDelay) < 1e-9)
        #expect(h.slide(at: 11.2) == 0)
        let early = h.tick(at: 11.2)
        #expect(!early)
        let due = h.tick(at: 11 + DockAutoHide.hideDelay)
        #expect(due)
        #expect(h.slide(at: 11 + DockAutoHide.hideDelay + DockAutoHide.duration) == 1)
        h.tick(at: 12)
        #expect(h.isHidden(at: 12) && h.wake(at: 12) == nil)
    }

    @Test func comingBackBeforeItGoesCancelsTheHide() {
        var h = DockAutoHide()
        h.setEnabled(true, at: 0)
        h.pointerEntered(at: 1)
        h.tick(at: 2)
        h.pointerLeft(at: 3)
        h.pointerEntered(at: 3.2)
        h.tick(at: 4)
        #expect(h.slide(at: 5) == 0, "it did not go")
    }

    @Test func aSlideTurnedAroundStartsFromWhereItIs() {
        var h = DockAutoHide()
        h.setEnabled(true, at: 0)
        h.pointerEntered(at: 0)
        let half = DockAutoHide.duration / 2
        let here = h.slide(at: half)
        h.pointerLeft(at: half)
        h.tick(at: half + DockAutoHide.hideDelay)
        // Turned back from the point it had reached (in view by then): no jump.
        #expect(h.slide(at: half + DockAutoHide.hideDelay) == 0 && here > 0 && here < 1)
        let again = DockAutoHide.hideDelay + half + DockAutoHide.duration / 4
        #expect(h.slide(at: again) > 0 && h.slide(at: again) < 1)
    }

    @Test func reduceEffectsGivesNoSlideAndNoDelay() {
        var h = DockAutoHide()
        h.reduce = true
        h.setEnabled(true, at: 0)
        h.pointerEntered(at: 1)
        #expect(h.slide(at: 1) == 0 && h.wake(at: 1) == nil)
        h.pointerLeft(at: 2)
        #expect(h.wake(at: 2) == 0)
        h.tick(at: 2)
        #expect(h.slide(at: 2) == 1 && h.isHidden(at: 2))
    }

    @Test func pointerEventsDoNothingWithHidingOff() {
        var h = DockAutoHide()
        h.pointerLeft(at: 0)
        h.pointerEntered(at: 1)
        #expect(h.wake(at: 1) == nil && h.slide(at: 1) == 0)
    }
}

@MainActor private final class Services: DockServices {
    func find(_ identifier: String, reply: @escaping @MainActor (DockApplication?) -> Void) {
        reply(DockApplication(identifier: identifier, name: identifier))
    }
    func identify(_ process: Int32, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(nil) }
    func launch(_ identifier: String, reply: @escaping @MainActor (String?) -> Void) { reply(nil) }
    func reopen(_ process: Int32) {}
    func quit(_ process: Int32) {}
    func showTrash() {}
    func trash(_ files: [FilePath], reply: @escaping @MainActor (String?) -> Void) { reply(nil) }
    func trashIsEmpty(reply: @escaping @MainActor (Bool) -> Void) { reply(true) }
}

@MainActor private final class Shell: DockShell {
    func activate(app: UInt32) {}
    func activate(window: UInt32) {}
}

@MainActor @Suite struct DockAutoHideTests {
    @MainActor private final class Rig {
        let window: NSWindow, view: DockView, dock: Dock
        var now: TimeInterval = 100
        var zones: [(DockPosition, Int32)] = []
        var wakes: [TimeInterval] = []
        var lines: [String] = []
        init() {
            NSApplication.shared._backend = OffscreenBackendProvider()
            window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: 105), styleMask: [], backing: .buffered, defer: false)
            view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: 105))
            view.autoresizingMask = [.width, .height]
            window.contentView = view
            dock = Dock(window: window, view: view, services: Services(), shell: Shell(), displayWidth: 1024, displayHeight: 768)
            dock.clock = { [unowned self] in self.now }
            dock.scheduleWake = { [unowned self] in self.wakes.append($0) }
            dock.onPlacement = { [unowned self] in self.zones.append(($0, $1)) }
            dock.trace = { [unowned self] in self.lines.append($0) }
            window.orderFront(nil)
        }
        func enter() { window._onPointerEnter?(NSPoint(x: 10, y: 3)) }
        func leave() { window._onPointerExit?() }
        func later(_ s: TimeInterval) { now += s; dock.tick() }
    }

    private func hiding(_ position: DockPosition = .bottom) -> Rig {
        let r = Rig()
        var s = DockSettings()
        s.position = position
        s.autohides = true
        r.dock.apply(s)
        return r
    }

    @Test func turningHidingOnReleasesTheExclusiveZoneAndLeavesOnlyAStrip() {
        let r = Rig()
        var s = DockSettings()
        s.tileSize = 64
        s.magnification = true
        r.dock.apply(s)
        s.autohides = true
        r.dock.apply(s)
        #expect(r.zones.map(\.1) == [0], "no exclusive zone while hiding is on")
        #expect(r.dock.hiddenAmount == 1 && r.view.slide == 1)
        let input = r.window._layerInputRect
        #expect(input?.height == DockAutoHide.triggerDepth && input?.minY == 0 && input?.width == r.window.frame.width)
        #expect(r.lines.contains("hidden"))
        s.autohides = false
        r.dock.apply(s)
        #expect(r.zones.map(\.1) == [0, 75] && r.view.slide == 0 && r.window._layerInputRect == r.view.inputRect)
        #expect(r.view.inputRect.height == 75)
    }

    @Test func thePointerAtTheEdgeSlidesItInAndLeavingSlidesItAwayAfterTheDelay() {
        let r = hiding()
        r.enter()
        #expect(r.view.slide == 1 && r.wakes.last == 1.0 / 60)
        #expect(r.window._layerInputRect == r.view.inputRect && r.view.inputRect.height == 75, "the shelf takes the pointer at once")
        r.later(DockAutoHide.duration / 2)
        #expect(abs(r.view.slide - 0.5) < 1e-9)
        r.later(DockAutoHide.duration)
        #expect(r.view.slide == 0 && r.lines.last == "revealed")
        r.leave()
        #expect(abs((r.wakes.last ?? -1) - DockAutoHide.hideDelay) < 1e-9)
        r.later(DockAutoHide.hideDelay - 0.01)
        #expect(r.view.slide == 0, "not yet")
        r.later(0.01)
        r.later(DockAutoHide.duration + 0.01)
        #expect(r.view.slide == 1 && r.lines.last == "hidden")
        #expect(r.view.inputRect.height == DockAutoHide.triggerDepth)
    }

    @Test func thePointerComingBackKeepsItInView() {
        let r = hiding()
        r.enter(); r.later(1)
        r.leave(); r.later(0.2)
        r.enter()
        r.later(2)
        #expect(r.view.slide == 0)
    }

    @Test func theStripIsAtTheEdgeWhicheverEdge() {
        let left = hiding(.left)
        #expect(left.window._layerInputRect?.minX == 0 && left.window._layerInputRect?.width == DockAutoHide.triggerDepth)
        #expect(left.zones.last?.0 == .left && left.zones.last?.1 == 0)
        let right = hiding(.right)
        #expect(right.window._layerInputRect?.maxX == right.window.frame.width
                && right.window._layerInputRect?.width == DockAutoHide.triggerDepth)
        #expect(right.window._layerInputRect?.height == right.window.frame.height)
        right.enter()
        #expect(right.view.inputRect.width == 75 && right.view.inputRect.maxX == right.window.frame.width)
    }

    @Test func reduceEffectsComesAndGoesAtOnce() {
        let r = Rig()
        r.dock.reduceEffects = true
        var s = DockSettings()
        s.autohides = true
        r.dock.apply(s)
        r.enter()
        #expect(r.view.slide == 0 && r.wakes.isEmpty)
        r.leave()
        #expect(r.wakes.last == 0)
        r.dock.tick()
        #expect(r.view.slide == 1)
    }

    @Test func withHidingOffThePointerChangesNothing() {
        let r = Rig()
        r.dock.apply(DockSettings())
        r.enter(); r.leave()
        #expect(r.view.slide == 0 && r.wakes.isEmpty && !r.lines.contains("hidden"))
    }

    @Test func aHiddenDockStillTakesTheTileSizeAndStaysAtZoneZero() {
        let r = hiding()
        var s = r.dock.settings
        s.tileSize = 32
        r.dock.apply(s)
        #expect(r.zones.last?.1 == 0 && r.view.slide == 1)
    }
}
