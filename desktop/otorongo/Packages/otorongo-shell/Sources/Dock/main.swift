// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock (PHASE4 S3.6). loginwindow starts it as a shell process and a
// service (`--shell-service com.otorongo.Dock=PATH`).
//
// What is kept in it is `persistent-apps`, a list of bundle identifiers, in
// the preferences domain `org.otorongo.dock`, which also has what Dock
// preferences saves (`tilesize`, `magnification`, `largesize`, `orientation`,
// `mineffect`, `launchanim`, `autohide`); it is read at start, and taken again when the
// pane posts `org.otorongo.dock.prefchanged` through notifyd. The minimise
// effect is told to the WindowServer over otorongo_shell_v1.
//
// It exits if it can't be the Dock, and when the WindowServer goes. With
// OTO_DOCK_TRACE=1 it writes a line to standard output for each change of
// state, for the tests and the smoke run.

import Foundation
@_spi(Otorongo) import AppKit
import WaylandClient
@_spi(Otorongo) import OtoIPC
import DockCore

let serviceName = "com.otorongo.Dock"

func fail(_ why: String) -> Never {
    FileHandle.standardError.write(Data("Dock: \(why)\n".utf8))
    exit(1)
}

let tracing = ProcessInfo.processInfo.environment["OTO_DOCK_TRACE"] == "1"
@Sendable func trace(_ line: String) {
    if tracing { FileHandle.standardOutput.write(Data("dock: \(line)\n".utf8)) }
}

@MainActor final class Shell: DockShell {
    let client: ShellClient
    /// The standard window list (`set_rectangle`), and the Dock's own surface to measure from.
    var foreign: ForeignToplevelClient?
    var layer: LayerWindow?
    init(_ client: ShellClient) { self.client = client }
    func setTile(of toplevel: UInt32, _ r: DockTargets.Rectangle) {
        guard let foreign, let layer else { return }
        foreign.setRectangle(of: toplevel, on: layer, x: r.x, y: r.y, width: r.width, height: r.height)
    }
    func activate(app: UInt32) { client.activate(app: app) }
    func activate(window: UInt32) { client.activate(window: window) }
}

@MainActor func run() -> Never {
    let app = NSApplication.shared
    guard let provider = app._backend as? WaylandBackendProvider else { fail("no Wayland compositor answered") }
    provider.display.onDisconnect = { exit(0) }
    guard let client = provider.display.bindShell() else { fail("no otorongo_shell_v1: not the shell's connection") }
    let registration: Bootstrap.Registration
    do { registration = try Bootstrap.checkIn(serviceName) } catch { fail("check in \(serviceName): \(error)") }

    let preferences = UserDefaults(suiteName: "org.otorongo.dock")
    let chosen = DockSettings { preferences?.object(forKey: $0) }
    // The exclusive zone is the shelf's; the surface has room beside it too.
    let zone = DockLayout.shelfHeight(forTile: CGFloat(chosen.tileSize))
    let height = zone + (chosen.position.isVertical ? DockView.sideLabelRoom : DockView.labelRoom)
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1, height: height), styleMask: [],
                          backing: .buffered, defer: false)
    window.backgroundColor = .clear
    window._layerPlacement = LayerPlacement(level: .top, edges: LayerEdges(rawValue: chosen.position.edgeBit),
                                            exclusiveZone: chosen.autohides ? 0 : Int32(zone), keyboard: .never, name: "dock")
    let view = DockView(frame: NSRect(x: 0, y: 0, width: 1, height: height))
    view.autoresizingMask = [.width, .height]
    window.contentView = view
    let shell = Shell(client)
    let dock = Dock(window: window, view: view, services: SessionServices(), shell: shell,
                    displayWidth: NSScreen.main?.frame.width ?? 1024, displayHeight: NSScreen.main?.frame.height ?? 768)
    dock.trace = trace
    // Effects off (`OTO_REDUCE_EFFECTS`, as the WindowServer reads it): the Dock hides and comes back at once.
    if let v = ProcessInfo.processInfo.environment["OTO_REDUCE_EFFECTS"], !v.isEmpty, v != "0" { dock.reduceEffects = true }
    dock.onPlacement = { [weak shell] position, zone in
        shell?.layer?.setPlacement(edges: LayerEdges(rawValue: position.edgeBit), exclusiveZone: zone)
    }
    dock.onMinimizeEffect = { [weak shell] effect in
        _ = shell?.client.setMinimizeEffect(genie: effect == .genie)
    }
    // What Dock preferences saved, before the surface is made: its edge and size are right from the first.
    dock.apply(chosen)
    window.orderFront(nil)
    guard let layer = (window._backend as? WaylandWindowBackend)?.layer else { fail("no layer surface for the Dock") }
    shell.layer = layer
    // Where each window's tile is, for minimise and restore. Not fatal: the
    // WindowServer aims at an estimate without it.
    if let foreign = provider.display.bindForeignToplevels() {
        shell.foreign = foreign
        foreign.onChange = { list in MainActor.assumeIsolated { dock.foreignToplevels(list) } }
    } else {
        trace("no foreign-toplevel list: minimise aims at an estimate")
    }

    client.onFocus = { focus in MainActor.assumeIsolated { dock.inFront(focus.app) } }
    if let front = client.front { dock.inFront(front.app) }
    client.onSwitchApplications = { forward in MainActor.assumeIsolated { dock.switchApplications(forward: forward) } }
    client.onSwitchEnded = { cancelled in MainActor.assumeIsolated { dock.switchingEnded(cancelled: cancelled) } }
    guard client.takeSwitching() else { fail("the WindowServer keeps ⌘-Tab") }
    guard client.watch({ list in MainActor.assumeIsolated { dock.running(list) } }) else {
        fail("the WindowServer pushes no listing")
    }
    dock.onKeptChange = { identifiers in
        preferences?.set(identifiers, forKey: "persistent-apps")
        preferences?.synchronize()
    }
    // What it posts later: the whole choice, as the notification's object.
    let follower = DistributedNotificationCenter.default().addObserver(
        forName: DockSettings.changedNotification, object: nil, queue: nil) { note in
        guard let line = note.object as? String else { return }
        MainActor.assumeIsolated { dock.apply(DockSettings(encoded: line)) }
    }
    dock.keep(preferences?.stringArray(forKey: "persistent-apps") ?? [])
    dock.watchTrash()
    trace("claimed \(serviceName) through \(registration.viaBootstrap ? "bootstrapd" : "a socket of its own")")
    trace("ready")
    withExtendedLifetime((registration, dock, view, window, shell, follower)) { app.run() }
    exit(0)
}

MainActor.assumeIsolated { run() }
