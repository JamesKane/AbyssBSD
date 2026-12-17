// SPDX-License-Identifier: BSD-2-Clause
//
// `dbus-bridge` (PHASE4 S6.2, FOREIGN-APPS §3): what a foreign application
// takes for its session bus, and never a bus (ADR-0005). It answers
// org.freedesktop.DBus for each connection, ServiceUnknown for every other
// name, and serves GTK windows' menus as MenuWire.
//
//   dbus-bridge [--listen PATH]
//
// It listens at PATH, by default `<runtime dir>/bus`; the session gives
// applications `DBUS_SESSION_BUS_ADDRESS=unix:path=PATH`. `loginwindow`
// starts it as a kept-alive service (`--service com.otorongo.dbus-bridge=…`):
// the socket must be there before the first application starts. The
// WindowServer tells it of GTK windows over ForeignMenuWire.
//
// One thread, one poll(2) loop.

import Foundation
@_spi(Otorongo) import DBusBridgeCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

func say(_ line: String) {
    FileHandle.standardError.write(Data("dbus-bridge: \(line)\n".utf8))
}

func fail(_ line: String, code: Int32 = 1) -> Never {
    say(line)
    exit(code)
}

// A connection that has gone must be an error, not the end of the bridge.
signal(SIGPIPE, SIG_IGN)

var arguments = CommandLine.arguments.dropFirst()[...]
var path: String?
while let a = arguments.popFirst() {
    switch a {
    case "--listen":
        guard let p = arguments.popFirst() else { fail("--listen needs a path", code: 2) }
        path = p
    default:
        fail("unknown argument \(a)", code: 2)
    }
}

// First: the grant loginwindow gave is taken once.
let registration: Bootstrap.Registration
do { registration = try Bootstrap.checkIn(ForeignMenuWire.serviceName) } catch {
    fail("can't claim \(ForeignMenuWire.serviceName): \(error)")
}

let listenPath: String
if let path {
    listenPath = path
} else {
    do { listenPath = try IPC.runtimeDir() + "/bus" } catch { fail("\(error)") }
}

let server: DBusServer
do { server = try DBusServer(listeningAt: listenPath) } catch { fail("can't listen at \(listenPath): \(error)") }
server.say = say
let host = MenuServiceHost(registration: registration)
host.say = say
let bridge = DBusBridge(server: server, publisher: host)
bridge.say = say
// org.freedesktop.Notifications, shown by the banner (PHASE4 S7.N).
if let hub = NotificationHub(server: server) {
    hub.say = say
    bridge.notifications = hub
} else {
    say("can't serve org.freedesktop.Notifications")
}
// Owned from the start: Qt decides at its own start whether a global menu
// exists (PHASE4 S7.Q).
let registrar = AppMenuRegistrar(uniqueName: { [server] in server.uniqueName(of: $0) })
registrar.say = say
server.register(registrar)
bridge.registrar = registrar
host.onControl = { bridge.adoptControl($0) }
// The portals and FileManager1 (PHASE4 S7): answered here, done through lsd
// and the Finder without ever waiting for either.
let portalBackend = LaunchServicesBackend()
if !Portals.install(on: server, backend: portalBackend, say: say) { say("can't answer for the portals") }
// Stopped by a signal, it lets every application go (`End`) and removes its
// socket.
let stop: Int32
do { stop = try Platform.signalPipe([SIGTERM, SIGINT, SIGHUP]) } catch { fail("\(error)") }
say("ready: unix:path=\(listenPath)")

var stopping = false
while !host.gone && !stopping {
    let ready = bridge.turn(extra: [pollfd(fd: stop, events: Int16(POLLIN), revents: 0)] + host.watched
                                + portalBackend.watched, wakeAt: portalBackend.nextDeadline)
    for p in ready {
        if p.fd == stop { stopping = true } else if !portalBackend.ready(p.fd) { host.ready(p.fd) }
    }
    portalBackend.expire()
}
// What is queued for the applications (the `End`s) goes now, while their
// sockets have room; nothing waits for one that has none.
bridge.shutdown()
for _ in 0..<4 { bridge.turn(waitingAtMost: 0) }
host.shutdown()
exit(stopping ? 0 : 1)
