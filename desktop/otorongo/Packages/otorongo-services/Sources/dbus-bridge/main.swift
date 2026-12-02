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
host.onControl = { bridge.adoptControl($0) }
say("ready: unix:path=\(listenPath)")

while !host.gone {
    for p in bridge.turn(extra: host.watched) { host.ready(p.fd) }
}
bridge.shutdown()
exit(1)
