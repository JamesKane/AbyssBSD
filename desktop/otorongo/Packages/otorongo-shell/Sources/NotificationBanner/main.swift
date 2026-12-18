// SPDX-License-Identifier: BSD-2-Clause
//
// NotificationBanner (PHASE4 S7.N): the floating banners that show what
// applications say to org.freedesktop.Notifications. loginwindow starts it as
// a shell process and a service (`--shell-service
// com.otorongo.notifications=PATH`): the layer surface needs the privileged
// connection it is handed (`WAYLAND_SOCKET`).
//
// It connects to `dbus-bridge`, which owns every notification's life, shows
// what the bridge posts and tells it what the person did. It exits when the
// WindowServer goes, and when the bridge does (loginwindow starts it again).
// With OTO_BANNER_TRACE=1 it writes a line to standard output for each change
// of state, for the tests and the smoke run.

import Foundation
@_spi(Otorongo) import AppKit
import WaylandClient
@_spi(Otorongo) import OtoIPC
import BannerCore

#if canImport(Glibc)
import Glibc
#endif

let serviceName = NotificationWire.serviceName

func fail(_ why: String) -> Never {
    FileHandle.standardError.write(Data("NotificationBanner: \(why)\n".utf8))
    exit(1)
}

let tracing = ProcessInfo.processInfo.environment["OTO_BANNER_TRACE"] == "1"
@Sendable func trace(_ line: String) {
    if tracing { FileHandle.standardOutput.write(Data("banner: \(line)\n".utf8)) }
}

@MainActor func run() -> Never {
    let app = NSApplication.shared
    guard let provider = app._backend as? WaylandBackendProvider else { fail("no Wayland compositor answered") }
    provider.display.onDisconnect = { exit(0) }
    guard provider.display.bindShell() != nil else { fail("no otorongo_shell_v1: not the shell's connection") }
    let registration: Bootstrap.Registration
    do { registration = try Bootstrap.checkIn(serviceName) } catch { fail("check in \(serviceName): \(error)") }

    // The bridge is a session service started first, but may not have its
    // name yet: a few tries, each short, and then loginwindow's restart.
    var link: BridgeLink?
    for _ in 0..<50 {
        link = BridgeLink.connect()
        if link != nil { break }
        usleep(100_000)
    }
    guard let link else { fail("no dbus-bridge to take notifications from") }
    link.report = { FileHandle.standardError.write(Data("NotificationBanner: \($0)\n".utf8)) }
    link.onLost = {
        trace("the bridge has gone")
        exit(1)
    }

    let banner = Banner()
    banner.trace = trace
    banner.onReport = { link.send($0) }
    link.onMessage = { message in
        if !banner.handle(message) { trace("a message that makes no sense") }
    }
    link.start()
    trace("claimed \(serviceName) through \(registration.viaBootstrap ? "bootstrapd" : "a socket of its own")")
    trace("ready")
    withExtendedLifetime((registration, banner, link)) { app.run() }
    exit(0)
}

MainActor.assumeIsolated { run() }
