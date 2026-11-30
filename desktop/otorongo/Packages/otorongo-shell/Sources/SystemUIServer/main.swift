// SPDX-License-Identifier: BSD-2-Clause
//
// SystemUIServer: the menu bar (PHASE4 S2.5). loginwindow starts it as a
// shell process and a service (`--shell-service
// com.otorongo.SystemUIServer=PATH`): it takes the privileged connection it
// is handed (`WAYLAND_SOCKET`) and claims that name through its grant. The
// menu extras will talk to it there (S2.6); nothing is served yet.
//
// It exits if it can't be the bar, so that loginwindow hears of it, and when
// the WindowServer goes. With OTO_MENUBAR_TRACE=1 it writes a line to
// standard output for each change of state, for the tests and the smoke run.
//
// It sets no main menu, so it publishes no menus of its own.

import Foundation
@_spi(Otorongo) import AppKit
import WaylandClient
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
import MenuBarCore

let serviceName = "com.otorongo.SystemUIServer"

func fail(_ why: String) -> Never {
    FileHandle.standardError.write(Data("SystemUIServer: \(why)\n".utf8))
    exit(1)
}

let tracing = ProcessInfo.processInfo.environment["OTO_MENUBAR_TRACE"] == "1"
@Sendable func trace(_ line: String) {
    if tracing { FileHandle.standardOutput.write(Data("menubar: \(line)\n".utf8)) }
}

/// Start the menu extras' helpers: those OTO_MENUBAR_EXTRAS names (paths
/// separated by ":", none when empty), else the ones built beside this. A
/// helper that dies takes its item with it and is not started again (until
/// Launch Services can, S3).
func startExtras() {
    let named = ProcessInfo.processInfo.environment["OTO_MENUBAR_EXTRAS"]
    var paths = named?.split(separator: ":").map(String.init) ?? []
    if named == nil, let own = try? Platform.selfExecutable() {
        let beside = (own as NSString).deletingLastPathComponent
        paths = ["oto-menuextra-volume", "oto-menuextra-clock"].map { beside + "/" + $0 }
    }
    for path in paths where FileManager.default.isExecutableFile(atPath: path) {
        // Detached: it gets no privileged connection and no grant (D7).
        do { try Spawn.detached([path]) } catch {
            FileHandle.standardError.write(Data("SystemUIServer: \(path): \(error)\n".utf8))
        }
    }
}

@MainActor func run() -> Never {
    let app = NSApplication.shared
    guard let provider = app._backend as? WaylandBackendProvider else { fail("no Wayland compositor answered") }
    provider.display.onDisconnect = { exit(0) }
    guard let shell = provider.display.bindShell() else {
        fail("no otorongo_shell_v1: not the shell's connection")
    }
    let registration: Bootstrap.Registration
    do { registration = try Bootstrap.checkIn(serviceName) } catch { fail("check in \(serviceName): \(error)") }

    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: MenuBarMetrics.height), styleMask: [],
                          backing: .buffered, defer: false)
    window._layerPlacement = LayerPlacement(level: .top, edges: [.top, .left, .right],
                                            exclusiveZone: Int32(MenuBarMetrics.height), keyboard: .never,
                                            name: "menubar")
    let extras = ExtraHost()
    extras.report = { why in FileHandle.standardError.write(Data("SystemUIServer: \(why)\n".utf8)) }
    let bar = MenuBar(window: window, calls: WireMenuCalls(), extras: extras)
    let view = MenuBarView(bar: bar, frame: NSRect(x: 0, y: 0, width: 1, height: MenuBarMetrics.height))
    view.autoresizingMask = [.width, .height]
    window.contentView = view
    window.acceptsMouseMovedEvents = true
    _ = window.makeFirstResponder(view)
    bar.onChange = { view.needsDisplay = true }
    bar.trace = trace
    let panels = SystemPanels(logOut: {
        trace("logging out")
        LoginWindow.logOut { why in
            guard let why else { return }
            FileHandle.standardError.write(Data("SystemUIServer: log out: \(why)\n".utf8))
        }
    })
    bar.onSystemCommand = { panels.run($0) }
    // A panel of the bar's has the keyboard.
    _ = NotificationCenter.default.addObserver(forName: NSWindow.didBecomeKeyNotification, object: nil,
                                           queue: nil) { note in
        // Posted where windows live, on the main actor.
        nonisolated(unsafe) let object = note.object
        MainActor.assumeIsolated {
            if let panel = object as? NSPanel { trace("key \(panel.title)") }
        }
    }
    window.orderFront(nil)
    // The extras hang from the right end, wherever the display puts it.
    _ = NotificationCenter.default.addObserver(forName: NSWindow.didResizeNotification, object: window,
                                           queue: nil) { _ in
        MainActor.assumeIsolated { bar.resized() }
    }
    guard (window._backend as? WaylandWindowBackend)?.layer != nil else { fail("no layer surface for the bar") }

    shell.onFocus = { focus in MainActor.assumeIsolated { bar.follow(focus) } }
    if let front = shell.front { bar.follow(front) }
    shell.onSwitchApplications = { forward in
        shell.list { list in
            guard let next = ApplicationSwitch.next(in: list, front: shell.front?.app ?? 0, forward: forward,
                                                    own: getpid()) else { return }
            shell.activate(app: next)
        }
    }
    // The Force Quit window is S3's.
    shell.onForceQuitRequested = { _ in trace("force quit asked for; its window is not here yet") }

    extras.serve(registration)
    startExtras()
    trace("claimed \(serviceName) through \(registration.viaBootstrap ? "bootstrapd" : "a socket of its own")")
    trace("ready")
    withExtendedLifetime((registration, extras, bar, view, window, panels)) { app.run() }
    exit(0)
}

MainActor.assumeIsolated { run() }
