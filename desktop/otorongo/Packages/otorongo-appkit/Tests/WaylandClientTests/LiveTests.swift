// SPDX-License-Identifier: BSD-2-Clause
//
// WaylandClient against a real compositor: a headless WindowServer, run as
// a process (WindowServerFixture). Skipped when it hasn't been built.

import Foundation
import Testing
@testable import WaylandClient

private final class Recorder: WindowDelegate, PopupDelegate {
    var configures: [ConfigureState.Change] = []
    var shown = 0
    var closeAsked = false
    var popupGone = false
    func render(_ window: Window, into buffer: PixelBuffer) {
        buffer.data.initializeMemory(as: UInt8.self, repeating: 0x80, count: Int(buffer.stride) * Int(buffer.height))
    }
    func render(_ popup: Popup, into buffer: PixelBuffer) {
        buffer.data.initializeMemory(as: UInt8.self, repeating: 0xff, count: Int(buffer.stride) * Int(buffer.height))
    }
    func windowDidConfigure(_ window: Window, change: ConfigureState.Change) { configures.append(change) }
    func windowDidRenderFrame(_ window: Window) { shown += 1 }
    func windowShouldClose(_ window: Window) { closeAsked = true }
    func popupDismissed(_ popup: Popup) { popupGone = true }
}

/// Pump `display` until `done()` or `ms` pass.
@discardableResult
private func pump(_ display: Display, ms: Int64 = 500, until done: () -> Bool) -> Bool {
    let end = Display.nowMs() + ms
    while !done() {
        guard Display.nowMs() < end, display.pump(timeoutMs: 5) else { return done() }
    }
    return true
}

@Suite(.enabled(if: WindowServerFixture.available, "build otorongo-windowserver first (swift build there)"))
struct LiveTests {
    @Test func oneRunLoopServesWaylandASocketAndTimers() throws {
        let server = try #require(RunningWindowServer())
        let probe = try #require(WindowServerFixture.ownExecutable("wc-runloop-probe"), "build the probe (swift build)")
        let p = Process()
        p.executableURL = URL(fileURLWithPath: probe)
        p.arguments = [server.socketPath]
        let out = Pipe()
        p.standardOutput = out
        try p.run()
        p.waitUntilExit()
        let text = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        #expect(p.terminationStatus == 0, "\(text)")
        #expect(text.contains("flush mechanism: run-loop observer"))
        #expect(text.contains("timer-driven commit shown: true"))
        #expect(text.contains("raw request without flush answered after"))
    }

    /// `otorongo-shell-v1` on the shell's connection: an ordinary one isn't
    /// offered it; the shell hears who is in front and where its menus are,
    /// lists applications, and hides, shows and activates them.
    @Test func theShellSeesApplicationsAndActsOnThem() throws {
        let server = try #require(RunningWindowServer(privileged: true))
        let shellDisplay = try #require(Display(socket: server.privilegedPath))
        let app = try #require(Display(socket: server.socketPath))
        #expect(app.bindShell() == nil, "an ordinary client")
        let shell = try #require(shellDisplay.bindShell())
        #expect(shellDisplay.bindShell() === shell)
        var heard: [ShellFocus] = []
        shell.onFocus = { heard.append($0) }
        #expect(pump(shellDisplay) { shell.front != nil })
        #expect(shell.front == ShellFocus(app: 0, appID: "", menuAddress: ""), "nothing yet")

        let r = Recorder()
        let w = try #require(Window(display: app, title: "One", appID: "org.otorongo.shelltest",
                                    width: 200, height: 120, delegate: r))
        w.setMenuAddress("menus.shelltest.1")
        #expect(pump(app) { r.shown > 0 })
        #expect(pump(shellDisplay) { shell.front?.menuAddress == "menus.shelltest.1" })
        let front = try #require(shell.front)
        #expect(front.app != 0 && front.appID == "org.otorongo.shelltest" && heard.last == front)

        // Two lists asked at once are answered in turn.
        var lists: [[ShellApplication]] = []
        shell.list { lists.append($0) }
        shell.hide(app: front.app)
        shell.list { lists.append($0) }
        #expect(pump(shellDisplay) { lists.count == 2 })
        #expect(lists.map { $0.map(\.isHidden) } == [[false], [true]], "\(lists)")
        #expect(lists.first?.first?.windows.map(\.title) == ["One"])
        #expect(lists.first?.first?.processID == getpid())
        #expect(pump(shellDisplay) { shell.front?.app == 0 })

        shell.showAll()
        #expect(pump(shellDisplay) { shell.front == front })
        shell.hideOthers(than: 0)
        #expect(pump(shellDisplay) { shell.front?.app == 0 })
        shell.activate(app: front.app)
        #expect(pump(shellDisplay) { shell.front == front })
        shell.hide(app: front.app)
        #expect(pump(shellDisplay) { shell.front?.app == 0 })
        shell.activate(window: try #require(lists.first?.first?.windows.first?.id))
        #expect(pump(shellDisplay) { shell.front == front })
        withExtendedLifetime(w) {}
    }

    /// The Dock's surface changes width as its tiles come and go.
    /// The compositor offers text-input v3: the client enables, updates and
    /// disables it, and the connection is still good (no protocol error).
    @Test func theSeatsTextInputTakesItsStateWithoutAProtocolError() throws {
        let server = try #require(RunningWindowServer())
        let d = try #require(Display(socket: server.socketPath))
        let t = try #require(d.textInput, "the compositor offers zwp_text_input_manager_v3")
        let state = TextInputState(surrounding: "héllo", cursor: 3, anchor: 3, cursorRect: CGRect(x: 10, y: 20, width: 1, height: 14), content: .multiline)
        t.enable(state)
        d.roundtrip()
        var moved = state; moved.cursor = 4; moved.anchor = 4
        t.update(moved)
        t.update(moved)   // unchanged: nothing sent
        d.roundtrip()
        t.disable()
        d.roundtrip()
        #expect(d.isConnected && !t.isEnabled)
    }

    @Test func aLayerSurfaceTakesAnotherSize() throws {
        let server = try #require(RunningWindowServer(privileged: true))
        let d = try #require(Display(socket: server.privilegedPath))
        let r = QuietLayer()
        let layer = try #require(LayerWindow(display: d, placement: LayerPlacement(
            level: .top, edges: [.bottom], exclusiveZone: 75, name: "dock"), width: 200, height: 75, delegate: r))
        #expect(pump(d) { layer.frameCount > 0 })
        #expect(layer.size == (200, 75))
        layer.setSize(width: 330, height: 75)
        #expect(pump(d) { layer.size == (330, 75) })
        withExtendedLifetime(layer) {}
    }

    /// A shell that watches is told of a window opening and closing without
    /// asking (otorongo-shell-v1 version 2).
    @Test func aWatchingShellHearsOfWindows() throws {
        let server = try #require(RunningWindowServer(privileged: true))
        let shellDisplay = try #require(Display(socket: server.privilegedPath))
        let shell = try #require(shellDisplay.bindShell())
        var listings: [[ShellApplication]] = []
        #expect(shell.watch { listings.append($0) })
        #expect(pump(shellDisplay) { listings.count == 1 })
        let d = try #require(Display(socket: server.socketPath))
        let r = Recorder()
        var window: Window? = try #require(Window(display: d, title: "Watched", appID: "org.otorongo.watched",
                                                  width: 200, height: 120, delegate: r))
        #expect(pump(d) { window?.isActivated == true })
        #expect(pump(shellDisplay) { listings.last?.first?.windows.map(\.title) == ["Watched"] })
        window = nil
        d.flush()
        #expect(pump(shellDisplay) { listings.last?.isEmpty == true })
    }

    /// An application with no window is listed once it says where its menus
    /// are, and is in front when it asks and nothing else is.
    @Test func anApplicationWithNoWindowIsListedAndMayComeForward() throws {
        let server = try #require(RunningWindowServer(privileged: true))
        let shellDisplay = try #require(Display(socket: server.privilegedPath))
        let shell = try #require(shellDisplay.bindShell())
        var listings: [[ShellApplication]] = []
        #expect(shell.watch { listings.append($0) })
        let d = try #require(Display(socket: server.socketPath))
        #expect(d.setApplicationMenuAddress("menus.bare.1"))
        #expect(d.requestApplicationActivation())
        d.flush()
        #expect(pump(shellDisplay) { listings.last?.count == 1 && listings.last?.first?.windows.isEmpty == true })
        #expect(pump(shellDisplay) { shell.front?.menuAddress == "menus.bare.1" })
        #expect(pump(d) { d.isApplicationActive == true })
        withExtendedLifetime(d) {}
    }

    /// A window under another asks to come forward (xdg-activation), and is
    /// made the active one.
    @Test func aWindowAskedForwardBecomesTheActiveOne() throws {
        let server = try #require(RunningWindowServer())
        let d = try #require(Display(socket: server.socketPath))
        let r = Recorder()
        let first = try #require(Window(display: d, title: "First", appID: "org.otorongo.test", width: 200,
                                        height: 120, delegate: r))
        #expect(pump(d) { first.isActivated })
        let second = try #require(Window(display: d, title: "Second", appID: "org.otorongo.test", width: 200,
                                         height: 120, delegate: r))
        #expect(pump(d) { second.isActivated && !first.isActivated })
        #expect(first.activate())
        #expect(pump(d) { first.isActivated && !second.isActivated })
        withExtendedLifetime((first, second)) {}
    }

    @Test func aWindowIsConfiguredShownAndDrawsItsOwnFrame() throws {
        let server = try #require(RunningWindowServer())
        let d = try #require(Display(socket: server.socketPath))
        #expect(d.offersDecorationChoice && d.fractionalScaling)
        let r = Recorder()
        let w = try #require(Window(display: d, title: "Test", appID: "org.otorongo.test", width: 200, height: 120, delegate: r))
        #expect(pump(d) { r.shown > 0 })
        #expect(w.configure.configured && r.configures.first?.first == true)
        #expect(w.size.width == 200 && w.size.height == 120)
        // The client asks for client-side frames, and the WindowServer
        // honours it: AppKit draws the Aqua frame, the server the shadow.
        #expect(pump(d) { w.clientSideDecoration }, "AppKit draws the Aqua frame")
        #expect(w.scale == 1)
        withExtendedLifetime(w) {}
    }

    /// `otorongo-menu-v1`: a window says where its app's menus live; the
    /// WindowServer takes a service name and refuses anything else with a
    /// protocol error, which ends the connection.
    @Test func aWindowPublishesItsMenuAddress() throws {
        let server = try #require(RunningWindowServer())
        let d = try #require(Display(socket: server.socketPath))
        #expect(d.offersMenuAddresses)
        let r = Recorder()
        let w = try #require(Window(display: d, title: "Menus", appID: "org.otorongo.test", width: 120, height: 80, delegate: r))
        #expect(pump(d) { r.shown > 0 })
        #expect(w.setMenuAddress("menus.org.otorongo.test.4242"))
        d.roundtrip()
        #expect(d.isConnected, "a service name is taken")
        #expect(w.setMenuAddress(""))
        d.roundtrip()
        #expect(d.isConnected, "withdrawing is taken")
        #expect(w.setMenuAddress("not a name!"))
        d.roundtrip()
        #expect(pump(d) { !d.isConnected }, "a bad address is a protocol error")
        withExtendedLifetime(w) {}
    }

    @Test func framesArePacedAndNoListenerIsAllocatedPerFrame() throws {
        let server = try #require(RunningWindowServer())
        let d = try #require(Display(socket: server.socketPath))
        let r = Recorder()
        let w = try #require(Window(display: d, title: "Pace", appID: "org.otorongo.test", width: 64, height: 64, delegate: r))
        #expect(pump(d) { r.shown > 0 && !w.framePending })
        let listeners = d.listeners.allocations, drawn = w.frameCount
        for _ in 0..<10 {
            w.setNeedsDisplay()                 // drawn now
            w.setNeedsDisplay()                 // while that frame is in flight:
            w.setNeedsDisplay()                 // one more draw, after its `done`
            #expect(pump(d) { !w.framePending && !w.needsRedraw })
        }
        #expect(w.frameCount == drawn + 20)
        #expect(d.listeners.allocations == listeners, "ADE allocated a listener per frame callback")
        withExtendedLifetime(w) {}
    }

    @Test func aClosedWindowGoesAndAnotherCanFollow() throws {
        let server = try #require(RunningWindowServer())
        let d = try #require(Display(socket: server.socketPath))
        let r = Recorder()
        let a = try #require(Window(display: d, title: "A", appID: "org.otorongo.test", width: 64, height: 64, delegate: r))
        #expect(pump(d) { r.shown > 0 })
        a.close()
        a.close()                               // idempotent
        let r2 = Recorder()
        let b = try #require(Window(display: d, title: "B", appID: "org.otorongo.test", width: 64, height: 64, delegate: r2))
        #expect(pump(d) { r2.shown > 0 })
        #expect(d.isConnected)
        withExtendedLifetime((a, b)) {}
    }

    @Test func aPopupIsShownOrDismissedAndTornDownCleanly() throws {
        let server = try #require(RunningWindowServer())
        let d = try #require(Display(socket: server.socketPath))
        let r = Recorder()
        let w = try #require(Window(display: d, title: "Menu", appID: "org.otorongo.test", width: 200, height: 100, delegate: r))
        #expect(pump(d) { r.shown > 0 })
        // No press has happened, so the compositor may refuse the grab and
        // dismiss at once; either way the popup is configured or gone.
        let p = try #require(w.openPopup(anchor: PopupAnchor(x: 10, y: 10, width: 40, height: 20),
                                         width: 120, height: 80, delegate: r))
        #expect(pump(d) { p.placement != nil || r.popupGone })
        p.close()
        #expect(d.activePopup == nil)
        _ = pump(d, ms: 20) { false }
        #expect(d.isConnected)
        withExtendedLifetime((w, p)) {}
    }

    @Test func losingTheCompositorIsReportedOnce() throws {
        let server = try #require(RunningWindowServer())
        let d = try #require(Display(socket: server.socketPath))
        var lost = 0
        d.onDisconnect = { lost += 1 }
        server.stop()
        #expect(pump(d) { !d.isConnected })
        #expect(!d.pump(timeoutMs: 0))
        #expect(lost == 1)
    }
}

private final class QuietLayer: LayerWindowDelegate {
    func render(_ layer: LayerWindow, into buffer: PixelBuffer) {}
    func layerDidConfigure(_ layer: LayerWindow) {}
    func pointerEntered(_ layer: LayerWindow, x: Double, y: Double) {}
    func pointerLeft(_ layer: LayerWindow) {}
    func pointerMoved(_ layer: LayerWindow, x: Double, y: Double) {}
    func pointerButton(_ layer: LayerWindow, button: UInt32, pressed: Bool, time: UInt32) {}
    func keyEvent(_ layer: LayerWindow, _ event: KeyEvent) {}
    func keyboardFocusChanged(_ layer: LayerWindow, focused: Bool) {}
    func layerScaleChanged(_ layer: LayerWindow) {}
    func layerClosed(_ layer: LayerWindow) {}
}
