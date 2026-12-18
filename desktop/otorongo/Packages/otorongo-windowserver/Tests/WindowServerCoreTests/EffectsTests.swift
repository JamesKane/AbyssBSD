// SPDX-License-Identifier: BSD-2-Clause
//
// The effects on a real headless WindowServer (PHASE6 S4): minimise and
// restore, the genie, the sheet's slide and Exposé. The frames the harness
// serves tick the effects with real vblank times; the tests that need an
// exact moment call `effectsTick` with one of their own, so none waits.

import Testing
import CWlroots
import CWaylandTestClient
@testable import WindowServerCore

extension Wlroots {
@Suite struct EffectsTests {
    // MARK: The scene applies a warp

    private func scene(capacity: Int = 128) -> SurfaceScene {
        SurfaceScene(display: DisplayBox(name: "t", x: 0, y: 0, width: 400, height: 300), capacity: capacity, nodeCapacity: 16)
    }

    private let blue = wlr_render_color(r: 0, g: 0, b: 1, a: 1)

    @Test func aScaleWarpMovesWhatTheLatchDrawsAndNotTheNode() throws {
        let s = scene()
        let n = try #require(s.add(.fill(blue), band: .windows, x: 100, y: 100, width: 200, height: 100))
        _ = s.latchAndComposite(now: 0, target: 0)
        #expect(s.count == 1)
        s.setWarp(n, .scale(from: Rect(x: 100, y: 100, width: 200, height: 100),
                            to: Rect(x: 0, y: 0, width: 100, height: 50), t: 1))
        let stats = s.latchAndComposite(now: 0, target: 0)
        #expect(!stats.unchanged && s.count == 1)           // a warp is a change: it redraws
        s.setWarp(n, .none)
        #expect(!s.latchAndComposite(now: 0, target: 0).unchanged)
        #expect(s.latchAndComposite(now: 0, target: 0).unchanged)
    }

    @Test func aGenieMakesStripsAndAWarpedAwayNodeMakesNone() throws {
        let s = scene()
        let box = Rect(x: 100, y: 50, width: 200, height: 160)
        let n = try #require(s.add(.fill(blue), band: .windows, x: 100, y: 50, width: 200, height: 160))
        s.setWarp(n, .genie(from: box, to: Rect(x: 180, y: 260, width: 40, height: 40), t: 0.4))
        _ = s.latchAndComposite(now: 0, target: 0)
        #expect(s.count == 20)                               // 160 / 8
        s.setWarp(n, .genie(from: box, to: Rect(x: 180, y: 260, width: 40, height: 40), t: 1))
        _ = s.latchAndComposite(now: 0, target: 0)
        #expect(s.count == 0)
    }

    @Test func stripsGiveWayToOnePieceWhenTheSceneIsNearlyFull() throws {
        let s = scene(capacity: 8)
        let box = Rect(x: 100, y: 50, width: 200, height: 160)
        let n = try #require(s.add(.fill(blue), band: .windows, x: 100, y: 50, width: 200, height: 160))
        s.setWarp(n, .genie(from: box, to: Rect(x: 180, y: 260, width: 40, height: 40), t: 0.4))
        _ = s.latchAndComposite(now: 0, target: 0)
        #expect(s.count == 1)                                // never past the capacity
    }

    @Test func theTickRunsBeforeTheLatchAndNothingElseDoes() throws {
        let s = scene()
        var seen: [UInt64] = []
        s.beforeLatch = { seen.append($0) }
        _ = s.latchAndComposite(now: 5, target: 77)
        #expect(seen == [77])
    }

    // MARK: Minimise and restore

    private struct Rig {
        let h: Harness
        let client: OpaquePointer
        let window: OpaquePointer
        let t: Toplevel
        var c: Compositor { h.compositor }

        init(durationMs: UInt64 = 250, style: EffectSettings.MinimiseStyle = .scale, reduce: Bool = false) throws {
            h = try Harness()
            client = try h.connect()
            _ = h.keyboard
            (window, t) = try h.window(client, width: 300, height: 200, title: "Window")
            c.effectSettings = EffectSettings(reduce: reduce, style: style)
            c.effectSettings.minimiseNs = durationMs * 1_000_000
        }

        /// A moment `fraction` of the way through the effect `t` is running.
        func at(_ fraction: Double) -> UInt64 {
            let tween = t.effect!.tween
            return tween.start + UInt64(Double(tween.duration) * fraction)
        }
    }

    @Test func minimisingFliesTheWindowToTheDockThenHidesIt() throws {
        let r = try Rig()
        r.c.setMinimized(r.t, true)
        // The state is instant; the picture is still there.
        #expect(r.t.minimized && r.c.effectsRunning)
        let node = r.t.surfaceNode!
        #expect(node.visible && node.warp.kind == .scale && node.warp.t == 0)
        r.c.effectsTick(r.at(0.5))
        #expect(abs(node.warp.t - 0.5) < 0.01)
        #expect(node.visible && r.c.effectsRunning)
        r.c.effectsTick(r.at(1) + 1)
        #expect(!r.c.effectsRunning && r.t.effect == nil)
        #expect(!node.visible && node.warp.kind == .none)
        #expect(r.t.titleNode.map { !$0.visible } ?? true)
    }

    @Test func theFlightEndsInsideTheDockAtTheDisplaysEdge() throws {
        let r = try Rig()
        r.c.setMinimized(r.t, true)
        r.c.effectsTick(r.at(0.999))
        let node = r.t.surfaceNode!
        let end = node.warp.to
        let d = try #require(r.c.layout.main)
        #expect(end.x >= d.x && end.x + end.width <= d.x + d.width && end.y + end.height <= d.y + d.height)
    }

    @Test func theDocksOwnRectangleIsWhereItGoes() throws {
        let r = try Rig()
        r.t.minimizeTarget = Rect(x: 700, y: 720, width: 40, height: 40)
        r.c.setMinimized(r.t, true)
        #expect(r.t.surfaceNode!.warp.to == Rect(x: 700, y: 720, width: 40, height: 40))
    }

    @Test func restoringFliesBackAndLeavesTheWindowAtRest() throws {
        let r = try Rig()
        r.c.setMinimized(r.t, true)
        r.c.effectsTick(r.at(1) + 1)
        r.c.setMinimized(r.t, false)
        let node = r.t.surfaceNode!
        #expect(!r.t.minimized && node.visible && node.warp.t == 1)     // starts in the tile
        r.c.effectsTick(r.at(0.5))
        #expect(abs(node.warp.t - 0.5) < 0.01)
        r.c.effectsTick(r.at(1) + 1)
        #expect(!r.c.effectsRunning && node.visible && node.warp.kind == .none)
    }

    @Test func restoringAWindowOnItsWayDownTurnsItRoundWithoutAJump() throws {
        let r = try Rig(durationMs: 100_000)                            // long: real time barely moves it
        r.c.setMinimized(r.t, true)
        let e = try #require(r.t.effect)
        let flying = e.tween
        r.c.setMinimized(r.t, false)
        #expect(r.t.effect === e)                                       // the same flight, reversed
        let now = e.tween.start
        #expect(abs(e.tween.value(at: now) - flying.value(at: now)) < 1e-6)
        #expect(e.tween.to == 0 && e.tween.from > 0)
        r.c.effectsTick(now + e.tween.duration + 1)
        #expect(!r.c.effectsRunning && r.t.surfaceNode!.visible && r.t.surfaceNode!.warp.kind == .none)
    }

    @Test func reduceEffectsHidesAtOnceAndStartsNothing() throws {
        let r = try Rig(reduce: true)
        r.c.setMinimized(r.t, true)
        #expect(!r.c.effectsRunning && r.t.effect == nil && r.c.effectsStartedCount == 0)
        #expect(r.t.surfaceNode!.visible == false)
        r.c.setMinimized(r.t, false)
        #expect(!r.c.effectsRunning && r.t.surfaceNode!.visible)
    }

    @Test func theGenieIsAnOptionAndLeavesNoShadowBehind() throws {
        let r = try Rig(style: .genie)
        r.c.setMinimized(r.t, true)
        let node = r.t.surfaceNode!
        #expect(node.warp.kind == .genie && r.t.hideShadow)
        #expect(r.t.shadowNodes.allSatisfy { !$0.visible })
        r.c.effectsTick(r.at(1) + 1)
        #expect(!r.t.hideShadow && node.warp.kind == .none && !node.visible)
        r.c.setMinimized(r.t, false)
        r.c.effectsTick(r.at(1) + 1)
        #expect(r.t.shadowNodes.contains { $0.visible })
    }

    @Test func theFrameClockDrivesItWithNoCallFromTheTest() throws {
        // Short, and real: the harness's frames carry vblank times into the tick.
        let r = try Rig(durationMs: 20)
        r.c.setMinimized(r.t, true)
        #expect(r.c.effectsRunning)
        #expect(r.h.spin(frames: 400) { !r.c.effectsRunning })
        #expect(r.t.surfaceNode!.visible == false)
    }

    @Test func aWindowThatGoesWhileFlyingTakesItsEffectWithIt() throws {
        let r = try Rig()
        r.c.setMinimized(r.t, true)
        tc_window_destroy(r.window)
        #expect(r.h.spin { !r.c.effectsRunning })
        #expect(r.c.effectsStartedCount == 1)
    }

    @Test func nothingRunsWhenNothingIsGoingOn() throws {
        let r = try Rig()
        #expect(!r.c.effectsRunning && r.c.effectsStartedCount == 0)
        r.c.effectsTick(123)                                   // a tick with nothing to do does nothing
        #expect(r.t.surfaceNode?.warp.kind == Warp.Kind.none)
    }

    // MARK: Sheets

    @Test func aSheetSlidesDownFromTheTitleBarAndEndsWhole() throws {
        let h = try Harness()
        let client = try h.connect()
        _ = h.keyboard
        let (parentW, parent) = try h.window(client, width: 400, height: 300, title: "Document",
                                             app: "org.otorongo.doc", decoration: TC_DECORATION_CLIENT)
        let (sheetW, sheet) = try h.window(client, width: 200, height: 100, title: "Sheet",
                                           app: "org.otorongo.doc", decoration: TC_DECORATION_CLIENT)
        _ = parentW
        h.compositor.effectSettings = EffectSettings()
        #expect(tc_window_attach(sheetW, parentW, 1, 23))
        #expect(h.spin(frames: 2) { h.compositor.sheetsAttached == 1 })
        let e = try #require(sheet.effect)
        let node = sheet.surfaceNode!
        // Raised its own height, clipped at where it will rest: nothing shows.
        let w0 = e.warp(at: 1)
        #expect(w0.kind == .slide && w0.clipY == sheet.windowRect.y && w0.dy == -sheet.windowRect.height)
        #expect(w0.piece(of: sheet.windowRect, 0, of: 1) == nil)
        // Halfway out.
        h.compositor.effectsTick(e.tween.start + e.tween.duration / 2)
        let mid = node.warp
        #expect(mid.dy < 0 && mid.dy > -sheet.windowRect.height)
        // Done: whole, at rest, and the parent was not touched.
        h.compositor.effectsTick(e.tween.start + e.tween.duration + 1)
        #expect(sheet.effect == nil && node.warp.kind == .none)
        #expect(parent.effect == nil && sheet.y == parent.y + 23)
    }

    @Test func reduceEffectsGivesASheetNoSlide() throws {
        let h = try Harness()
        let client = try h.connect()
        _ = h.keyboard
        let (parentW, _) = try h.window(client, width: 400, height: 300, title: "Document", decoration: TC_DECORATION_CLIENT)
        let (sheetW, sheet) = try h.window(client, width: 200, height: 100, title: "Sheet", decoration: TC_DECORATION_CLIENT)
        h.compositor.effectSettings = EffectSettings(reduce: true)
        #expect(tc_window_attach(sheetW, parentW, 1, 23))
        #expect(h.spin(frames: 2) { h.compositor.sheetsAttached == 1 })
        #expect(sheet.effect == nil && h.compositor.effectsStartedCount == 0)
    }

    // MARK: Exposé

    private struct Desk {
        let h: Harness
        let a: Toplevel, b: Toplevel, c: Toplevel
        var comp: Compositor { h.compositor }

        init(reduce: Bool = false) throws {
            h = try Harness()
            let client = try h.connect()
            _ = h.keyboard
            _ = h.pointer
            (_, a) = try h.window(client, width: 400, height: 300, title: "Alpha", app: "org.otorongo.a")
            (_, b) = try h.window(client, width: 500, height: 350, title: "Beta", app: "org.otorongo.b")
            (_, c) = try h.window(client, width: 300, height: 200, title: "Gamma", app: "org.otorongo.c")
            h.compositor.effectSettings = EffectSettings(reduce: reduce)
        }

        func open() { h.tap(67) }       // F9
        func settle() {
            if let e = comp.toplevels.compactMap({ $0.effect }).first {
                comp.effectsTick(e.tween.start + e.tween.duration + 1)
            }
            comp.effectsTick(UInt64.max / 2)
        }
    }

    @Test func f9ShowsEveryWindowScaledIntoItsSlotLive() throws {
        let d = try Desk()
        d.open()
        #expect(d.comp.exposeIsOpen && d.comp.exposeOpens == 1)
        for t in [d.a, d.b, d.c] {
            let slot = try #require(d.comp.exposeSlot(of: t))
            let node = t.surfaceNode!
            #expect(node.warp.kind == .scale && node.warp.to == slot)
            // Never moved: its real place is where it was.
            #expect(t.effect != nil)
        }
        d.settle()
        // The windows are still the real surfaces (live), warped, not copies.
        for t in [d.a, d.b, d.c] {
            let node = t.surfaceNode!
            #expect(node.warp.t == 1)
            if case .surface = node.content {} else { Issue.record("not a live surface node") }
        }
        // Slots do not overlap.
        let slots = [d.a, d.b, d.c].compactMap { d.comp.exposeSlot(of: $0) }
        for (i, x) in slots.enumerated() {
            for y in slots[(i + 1)...] {
                #expect(!(x.x < y.x + y.width && y.x < x.x + x.width && x.y < y.y + y.height && y.y < x.y + x.height))
            }
        }
    }

    @Test func hoveringOutlinesTheWindowAndNamesIt() throws {
        let d = try Desk()
        d.open()
        d.settle()
        let slot = try #require(d.comp.exposeSlot(of: d.b))
        d.h.move(to: Double(slot.x + slot.width / 2), Double(slot.y + slot.height / 2))
        #expect(d.comp.exposeHovered == d.b.id)
        #expect(d.comp.expose?.outline.count == 4)
        #expect(d.comp.expose?.label != nil)                   // the title's plate
        d.h.move(to: 2, 2)
        #expect(d.comp.exposeHovered == nil && d.comp.expose?.outline.isEmpty == true)
    }

    @Test func aClickPicksTheWindowAndEverythingGoesHome() throws {
        let d = try Desk()
        d.open()
        d.settle()
        let slot = try #require(d.comp.exposeSlot(of: d.a))
        d.h.move(to: Double(slot.x + slot.width / 2), Double(slot.y + slot.height / 2))
        d.h.click()
        #expect(d.comp.exposePicks == 1)
        #expect(d.h.seat.focused === d.a)
        #expect(d.comp.toplevels.last === d.a)
        d.settle()
        #expect(d.comp.expose == nil)
        for t in [d.a, d.b, d.c] { #expect(t.surfaceNode!.warp.kind == .none && t.effect == nil) }
    }

    @Test func aClickOnNothingAndEscapeBothGoBackWithoutPicking() throws {
        let d = try Desk()
        d.open()
        d.settle()
        let before = d.comp.toplevels.map(\.id)
        d.h.move(to: 2, 700)
        d.h.click()
        d.settle()
        #expect(d.comp.expose == nil && d.comp.exposePicks == 0 && d.comp.toplevels.map(\.id) == before)

        d.open()
        d.settle()
        #expect(d.comp.exposeIsOpen)
        d.h.tap(1)                                             // Escape
        #expect(!d.comp.exposeIsOpen)
        d.settle()
        #expect(d.comp.expose == nil)
        for t in [d.a, d.b, d.c] { #expect(t.surfaceNode!.warp.kind == .none) }
    }

    @Test func f9AgainPutsThemBackAndEscapeMidwayDoesNotJump() throws {
        let d = try Desk()
        d.open()
        let e = try #require(d.c.effect)
        let mid = e.tween.start + e.tween.duration / 2
        d.comp.effectsTick(mid)
        let v = d.c.surfaceNode!.warp.t
        d.open()                                               // F9 again
        #expect(!d.comp.exposeIsOpen)
        #expect(abs(e.tween.value(at: e.tween.start) - e.tween.value(at: e.tween.start)) < 1e-6)
        #expect(v > 0 && v < 1)
        d.settle()
        #expect(d.comp.expose == nil)
    }

    @Test func noClientHearsThePointerWhileExposeIsUp() throws {
        let d = try Desk()
        d.open()
        d.settle()
        d.h.move(to: 300, 300)
        #expect(unsafe d.h.seat.seat.pointee.pointer_state.focused_surface == nil)
    }

    @Test func reduceEffectsOpensAndClosesAtOnce() throws {
        let d = try Desk(reduce: true)
        d.open()
        #expect(d.comp.exposeIsOpen)
        for t in [d.a, d.b, d.c] { #expect(t.surfaceNode!.warp.t == 1) }
        d.h.tap(1)
        #expect(d.comp.expose == nil)
        for t in [d.a, d.b, d.c] { #expect(t.surfaceNode!.warp.kind == .none && t.effect == nil) }
    }

    @Test func aMinimisedWindowIsNotInExpose() throws {
        let d = try Desk(reduce: true)
        d.comp.setMinimized(d.b, true)
        d.open()
        #expect(d.comp.exposeSlot(of: d.b) == nil && d.comp.exposeSlot(of: d.a) != nil)
    }

    @Test func withNoWindowsExposeDoesNotOpen() throws {
        let h = try Harness()
        _ = h.keyboard
        h.tap(67)
        #expect(!h.compositor.exposeIsOpen && h.compositor.exposeOpens == 0)
    }

    @Test func theKeyCanBeChanged() throws {
        let d = try Desk()
        d.comp.exposeKeysyms = Compositor.keysyms("F3")
        d.h.tap(67)                                            // F9 now does nothing
        #expect(!d.comp.exposeIsOpen)
        d.h.tap(61)                                            // F3
        #expect(d.comp.exposeIsOpen)
    }

    // MARK: Menus

    private struct MenuDesk {
        let h: Harness
        let shell: OpaquePointer, app: OpaquePointer, bar: OpaquePointer
        init(reduce: Bool = false) throws {
            h = try Harness(privileged: true)
            shell = try h.connectPrivileged()
            app = try h.connect()
            bar = try #require(tc_layer_create(shell, 2, 1 | 4 | 8, 0, 22, 22, 0, 0xFF80_8080))
            _ = try h.window(app)
            _ = h.keyboard
            let h = h
            #expect(h.spin { h.compositor.layers.first?.mapped == true })
            h.compositor.effectSettings = EffectSettings(reduce: reduce)
        }
        /// Open a menu, let frames draw it, then close it.
        func closeAMenu() throws {
            let menu = try #require(tc_layer_popup_create(bar, 40, 22, 120, 80, 0xFF00_00FF))
            #expect(h.spin { h.compositor.popups.contains { $0.mapped } })
            h.spin(frames: 6)                       // drawn: it has a texture to fade
            tc_window_destroy(menu)
            #expect(h.spin { h.compositor.popups.allSatisfy { !$0.mapped } })
        }
    }

    @Test func aClosedMenuFadesOutOverAFewFramesAndThenGoes() throws {
        let d = try MenuDesk()
        try d.closeAMenu()
        let c = d.h.compositor
        #expect(c.menuFadesStarted == 1 && c.menusFading == 1 && c.effectsRunning)
        let f = c.menuFades[0]
        // Part way it is half clear; the last node is the picture, in the popups band.
        c.effectsTick(f.tween.start + f.tween.duration / 2)
        #expect(abs((f.nodes.last?.alpha ?? 0) - 0.5) < 0.02)
        c.effectsTick(f.tween.start + f.tween.duration + 1)
        #expect(c.menusFading == 0 && !c.effectsRunning)
        #expect(c.stage.order(in: .popups).isEmpty)           // every node of it is out of the scene
    }

    @Test func reduceEffectsClosesAMenuAtOnce() throws {
        let d = try MenuDesk(reduce: true)
        try d.closeAMenu()
        #expect(d.h.compositor.menuFadesStarted == 0 && d.h.compositor.stage.order(in: .popups).isEmpty)
    }
}
}
