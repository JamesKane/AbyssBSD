// SPDX-License-Identifier: BSD-2-Clause
//
// A VT switch on DRM destroys every output and announces new ones on the way
// back; an unplugged monitor destroys one (ADE HANDOFF §2.114, wlroots 0.20
// backend/drm). A display is its name, its windows, its layer surfaces and
// its scene: they outlive the `wlr_output`, and the output of the same name
// is bound to them again. The headless backend has no session, so the
// stand-in VT (`WlrootsSession.standInVTAway`) destroys and re-announces
// its outputs the way the DRM backend does.
//
// Run once under `swift test --sanitize=address`: a pointer left dangling by
// a destroyed output is read here (a layer surface's `output`) and reads
// of freed memory pass silently without it.

import Testing
import CWlroots
import CWaylandTestClient
@testable import WindowServerCore

private let grey: UInt32 = 0xFF80_8080

extension Wlroots {
@Suite struct SessionPauseTests {
    /// A bar on the main display (a layer surface that named no output), an
    /// application's window, and a keyboard, on one or two outputs.
    private struct Desk {
        let h: Harness
        let shell: OpaquePointer, app: OpaquePointer
        let bar: OpaquePointer, window: OpaquePointer
        let top: Toplevel, layer: LayerSurface
        var session: WlrootsSession { h.server.session }

        init(second: Bool = false) throws {
            h = try Harness(privileged: true, outputs: second ? [.init(1024, 768), .init(800, 600)] : [.init(1024, 768)])
            shell = try h.connectPrivileged()
            app = try h.connect()
            bar = try #require(tc_layer_create(shell, 2, 1 | 4 | 8, 0, 22, 22, 0, grey))
            (window, top) = try h.window(app)
            _ = h.keyboard
            let (h, app, window) = (h, app, window)
            #expect(h.spin { h.compositor.layers.first?.mapped == true && tc_keyboard_focus_is(app, window) })
            layer = try #require(h.compositor.layers.first)
        }

        func wlrOutputInLayout(_ name: String) -> Bool {
            guard let o = session.output(named: name), let ol = h.compositor.outputLayout else { return false }
            return wlr_output_layout_get(ol, o) != nil
        }
    }

    @Test func aPauseParksTheLayerSurfacesAndKeepsTheWindows() throws {
        let d = try Desk()
        let rect = d.top.windowRect
        let main = d.h.compositor.layout.main!.name
        #expect(d.layer.outputName == main)
        #expect(d.session.standInVTAway())
        // Nothing may point at the destroyed output: wlroots does not clear
        // a layer surface's `output` itself.
        #expect(d.layer.handle.pointee.output == nil)
        #expect(d.top.outputsOn.isEmpty)
        d.h.spin(frames: 6)
        #expect(d.layer.mapped && d.top.mapped)
        #expect(d.top.windowRect == rect)
        #expect(tc_window_closes(d.bar) == 0, "a pause is not a close")
        #expect(d.h.compositor.layout.displays.count == 1, "the display waits, in the layout")
        #expect(d.h.compositor.layers.count == 1)
        #expect(tc_keyboard_focus_is(d.app, d.window))
        #expect(d.h.server.outputs[0].commitsMade >= 0)
        let drawnBefore = d.h.server.outputs[0].commitsMade
        d.h.spin(frames: 6)
        #expect(d.h.server.outputs[0].commitsMade == drawnBefore, "nothing is drawn while away")
    }

    @Test func theSameNameComesBackToTheSameDisplay() throws {
        let d = try Desk()
        let rect = d.top.windowRect
        let main = d.h.compositor.layout.main!.name
        #expect(d.wlrOutputInLayout(main))
        #expect(d.session.standInVTAway())
        d.h.spin(frames: 4)
        #expect(!d.wlrOutputInLayout(main))
        let before = d.h.server.outputs[0].commitsMade
        #expect(d.session.standInVTBack())
        let o = try #require(d.session.output(named: main))
        #expect(d.layer.handle.pointee.output == o, "the bar is bound to the new output")
        #expect(d.wlrOutputInLayout(main), "wlroots' layout has it again (xdg-output, the pointer's clamp)")
        #expect(d.top.outputsOn == [o], "the window is on the new output")
        d.h.spin(frames: 8)
        #expect(d.top.windowRect == rect)
        #expect(d.layer.rect.width == 1024, "the bar is laid out again")
        #expect(tc_window_closes(d.bar) == 0)
        #expect(tc_keyboard_focus_is(d.app, d.window))
        #expect(d.h.server.outputs[0].attached && d.h.server.outputs[0].commitsMade > before, "frames again")
        #expect(d.h.server.parkedForPause.isEmpty && d.h.server.absent.isEmpty)
    }

    /// A pause and return, twice and with a window made while away: nothing
    /// is left that the second pause trips over.
    @Test func aWindowMadeWhileAwayAndASecondPause() throws {
        let d = try Desk()
        #expect(d.session.standInVTAway())
        d.h.spin(frames: 3)
        let (_, late) = try d.h.window(d.app, title: "Late")
        #expect(d.session.standInVTBack())
        d.h.spin(frames: 4)
        #expect(late.mapped)
        #expect(late.outputsOn.count == 1)
        #expect(d.session.standInVTAway())
        #expect(late.outputsOn.isEmpty && d.layer.mapped)
        #expect(d.session.standInVTBack())
        d.h.spin(frames: 4)
        #expect(d.layer.handle.pointee.output == d.session.output(named: d.layer.homeName))
    }

    @Test func aConnectorBackUnderAnotherNameIsTheSameDisplay() throws {
        let d = try Desk()
        let rect = d.top.windowRect
        let old = d.h.compositor.layout.main!.name
        #expect(d.session.standInVTAway())
        #expect(d.session.standInVTBack(rename: [old: "DP-9"]))
        d.h.spin(frames: 6)
        let layout = d.h.compositor.layout
        #expect(layout.displays.map(\.name) == ["DP-9"], "one display, renamed: \(layout.summary)")
        #expect(d.layer.outputName == "DP-9")
        #expect(d.top.windowRect == rect)
        #expect(d.h.server.outputs.count == 1 && d.h.server.outputs[0].name == "DP-9" && d.h.server.outputs[0].attached)
        #expect(d.wlrOutputInLayout("DP-9"))
        #expect(d.layer.handle.pointee.output == d.session.output(named: "DP-9"))
        #expect(d.layer.rect.width == 1024)
    }

    @Test func aDisplayThatDoesNotComeBackAfterAPauseIsGone() throws {
        let d = try Desk(second: true)
        let names = d.h.compositor.layout.displays.map(\.name)
        let (main, second) = (names[0], names[1])
        let box = d.h.compositor.layout.named(second)!
        d.top.x = box.x + 100; d.top.y = box.y + 100
        d.h.compositor.relayout(d.top)
        let home = (d.top.x, d.top.y)
        #expect(d.session.standInVTAway())
        #expect(d.h.compositor.layout.displays.count == 2, "while away, both are kept")
        #expect(d.session.standInVTBack(dropping: [second]))
        d.h.spin(frames: 4)
        #expect(d.h.compositor.layout.displays.map(\.name) == [main])
        #expect(d.h.compositor.layout.display(for: d.top.windowRect)?.name == main)
        #expect(d.h.server.parkedForPause.isEmpty && d.h.server.absent[second] != nil)
        #expect(d.session.standInPlug(second, width: 800, height: 600))
        d.h.spin(frames: 4)
        #expect((d.top.x, d.top.y) == home)
        #expect(d.h.compositor.layout.displays.map(\.name) == [main, second])
    }

    @Test func anUnpluggedDisplayMovesItsWindowsAndTakesThemBackWhenItReturns() throws {
        let d = try Desk(second: true)
        let names = d.h.compositor.layout.displays.map(\.name)
        let (main, second) = (names[0], names[1])
        let box = d.h.compositor.layout.named(second)!
        d.top.x = box.x + 100; d.top.y = box.y + 100
        d.h.compositor.relayout(d.top)
        let home = (d.top.x, d.top.y)
        #expect(d.h.compositor.layout.display(for: d.top.windowRect)?.name == second)
        let o2 = try #require(d.session.output(named: second))
        #expect(d.top.outputsOn == [o2])

        #expect(d.session.standInUnplug(second))
        d.h.spin(frames: 4)
        #expect(d.h.compositor.layout.displays.map(\.name) == [main])
        #expect(d.h.compositor.layout.display(for: d.top.windowRect)?.name == main, "the window is where it can be seen")
        #expect(d.top.mapped && d.layer.mapped && d.layer.handle.pointee.output == d.session.output(named: main))
        #expect(d.top.outputsOn == [d.session.output(named: main)!])
        #expect(d.h.server.absent[second] != nil)

        #expect(d.session.standInPlug(second, width: 800, height: 600))
        d.h.spin(frames: 4)
        #expect(d.h.compositor.layout.displays.map(\.name) == [main, second])
        #expect(d.h.compositor.layout.named(second) == box, "the same place")
        #expect((d.top.x, d.top.y) == home, "the window went home")
        #expect(d.h.server.absent.isEmpty)
        #expect(d.wlrOutputInLayout(second))
        #expect(d.h.server.outputs.count == 2 && d.h.server.outputs.allSatisfy(\.attached))
    }

    @Test func aWindowTheUserMovedWhileItsDisplayWasGoneStaysWhereItWasPut() throws {
        let d = try Desk(second: true)
        let second = d.h.compositor.layout.displays[1]
        d.top.x = second.x + 100; d.top.y = second.y + 100
        d.h.compositor.relayout(d.top)
        #expect(d.session.standInUnplug(second.name))
        d.top.x += 30
        d.h.compositor.relayout(d.top)
        let put = (d.top.x, d.top.y)
        #expect(d.session.standInPlug(second.name, width: 800, height: 600))
        d.h.spin(frames: 3)
        #expect((d.top.x, d.top.y) == put)
    }

    @Test func theMainDisplayUnpluggedMakesTheNextOneMainAndTheBarFollows() throws {
        let d = try Desk(second: true)
        let names = d.h.compositor.layout.displays.map(\.name)
        let (main, second) = (names[0], names[1])
        #expect(d.layer.outputName == main)
        #expect(d.session.standInUnplug(main))
        d.h.spin(frames: 6)
        #expect(d.h.compositor.layout.main?.name == second)
        #expect(d.layer.outputName == second && d.layer.mapped)
        #expect(d.layer.handle.pointee.output == d.session.output(named: second))
        #expect(d.layer.rect.width == 800, "laid out on the new main display")
        #expect(d.h.compositor.layout.display(for: d.top.windowRect)?.name == second)
        #expect(d.session.standInPlug(main, width: 1024, height: 768))
        d.h.spin(frames: 6)
        #expect(d.h.compositor.layout.main?.name == main, "the old main display is main again")
        #expect(d.layer.outputName == main && d.layer.rect.width == 1024)
        #expect(d.layer.handle.pointee.output == d.session.output(named: main))
    }

    @Test func theLastDisplayIsKeptWhenItsMonitorGoes() throws {
        let d = try Desk()
        let main = d.h.compositor.layout.main!.name
        let rect = d.top.windowRect
        #expect(d.session.standInUnplug(main))
        d.h.spin(frames: 4)
        #expect(d.h.compositor.layout.displays.map(\.name) == [main], "a layout is never empty")
        #expect(d.top.windowRect == rect && d.layer.mapped)
        #expect(d.layer.handle.pointee.output == nil)
        #expect(d.session.standInPlug(main, width: 1024, height: 768))
        d.h.spin(frames: 4)
        #expect(d.layer.handle.pointee.output == d.session.output(named: main))
        #expect(d.h.server.outputs[0].attached)
    }

    @Test func aDifferentMonitorInPlaceOfTheLastOneTakesItsPlace() throws {
        let d = try Desk()
        let rect = d.top.windowRect
        let main = d.h.compositor.layout.main!.name
        #expect(d.session.standInUnplug(main))
        #expect(d.session.standInPlug("HDMI-A-1", width: 1024, height: 768))
        d.h.spin(frames: 4)
        #expect(d.h.compositor.layout.displays.map(\.name) == ["HDMI-A-1"])
        #expect(d.layer.outputName == "HDMI-A-1" && d.top.windowRect == rect)
    }

    /// The Ctrl-Alt-F2 key itself: its release happens on another VT, and
    /// must not stay owed here.
    @Test func whatTheSeatHeldIsLetGoOnAPause() throws {
        let d = try Desk()
        d.h.key(67, true)   // F9: Exposé, a key the WindowServer takes
        #expect(d.h.seat.consumedKeyCount == 1)
        #expect(d.session.standInVTAway())
        #expect(d.h.seat.consumedKeyCount == 0)
        #expect(d.session.standInVTBack())
        d.h.spin(frames: 2)
    }

    /// The lock holds across a VT switch: wlroots destroys the lock surface
    /// with its output, the scenes stay locked (the desktop is never shown),
    /// and a display that appears under the lock is locked too.
    @Test func theSessionStaysLockedAcrossAPauseAndForANewDisplay() throws {
        let d = try Desk()
        let locker = try d.h.connectPrivileged()
        #expect(tc_lock(locker))
        _ = try #require(tc_lock_surface(locker, grey))
        #expect(d.h.spin { tc_locked(locker) == 1 })
        #expect(d.h.compositor.locked && d.h.server.scenes.allSatisfy(\.locked))
        #expect(d.session.standInVTAway())
        d.h.spin(frames: 4)
        #expect(d.h.compositor.locked && d.h.server.scenes.allSatisfy(\.locked), "locked while away")
        #expect(d.session.standInVTBack())
        d.h.spin(frames: 4)
        #expect(d.h.compositor.locked && d.h.server.scenes.allSatisfy(\.locked), "locked on return")
        #expect(d.session.standInPlug("HDMI-A-2", width: 800, height: 600))
        d.h.spin(frames: 4)
        #expect(d.h.server.scenes.count == 2 && d.h.server.scenes.allSatisfy(\.locked), "the new display is locked too")
        tc_unlock(locker)
        #expect(d.h.spin { !d.h.compositor.locked })
        #expect(d.h.server.scenes.allSatisfy { !$0.locked })
    }

    /// If a backend says the seat is back before it announces the outputs,
    /// nothing is given up in the meantime: the displays are matched when
    /// they arrive, and nothing is moved or closed.
    @Test func outputsAnnouncedAfterTheSeatIsBackAreNotTakenForUnplugged() throws {
        let d = try Desk(second: true)
        let names = d.h.compositor.layout.displays.map(\.name)
        let box = d.h.compositor.layout.named(names[1])!
        d.top.x = box.x + 100; d.top.y = box.y + 100
        d.h.compositor.relayout(d.top)
        let at = (d.top.x, d.top.y)
        #expect(d.session.standInVTAway())
        #expect(d.session.standInVTBack(lateActive: true))
        d.h.spin(frames: 3)
        #expect(d.h.compositor.layout.displays.map(\.name) == names)
        #expect((d.top.x, d.top.y) == at && d.h.server.absent.isEmpty && d.layer.mapped)
        d.h.spin(frames: Server.settleGraceFrames + 5)
        #expect(d.h.compositor.layout.displays.map(\.name) == names, "both arrived in time")
        #expect(d.h.server.outputs.allSatisfy(\.attached) && d.h.server.parkedForPause.isEmpty)
        #expect(d.layer.homeName == names[0] && (d.top.x, d.top.y) == at)
    }

    @Test func aDisplayThatNeverAnnouncesAfterALateSeatSignalIsGivenUpAfterTheGrace() throws {
        let d = try Desk(second: true)
        let names = d.h.compositor.layout.displays.map(\.name)
        #expect(d.session.standInVTAway())
        #expect(d.session.standInVTBack(dropping: [names[1]], lateActive: true))
        d.h.spin(frames: 3)
        #expect(d.h.compositor.layout.displays.count == 2, "not given up yet")
        d.h.spin(frames: Server.settleGraceFrames + 5)
        #expect(d.h.compositor.layout.displays.map(\.name) == [names[0]])
        #expect(d.h.server.absent[names[1]] != nil)
    }
}
}
