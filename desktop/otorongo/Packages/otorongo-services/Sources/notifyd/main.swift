// SPDX-License-Identifier: BSD-2-Clause
//
// `notifyd`, the distributed notification server (PHASE4 S4.3, D9).
// `loginwindow` starts it as an ordinary service
// (`--service com.otorongo.notifyd=PATH`).

import Foundation
import NotifyCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

func say(_ line: String) {
    FileHandle.standardError.write(Data("notifyd: \(line)\n".utf8))
}

// A connection that has gone must be an error, not the end of the daemon.
signal(SIGPIPE, SIG_IGN)
let server = NotifyServer()
server.say = say

let registration: Bootstrap.Registration
do { registration = try Bootstrap.checkIn(NotifyWire.serviceName) } catch {
    say("can't claim \(NotifyWire.serviceName): \(error)")
    exit(1)
}
say("ready")

while server.turn(listener: registration.fd, accept: {
    do {
        guard let client = try registration.accept() else { return true }
        if client.credentials.uid == getuid() {
            server.adopt(client.fd)
        } else {
            close(client.fd)
        }
        return true
    } catch {
        // bootstrapd has gone, and the name with it.
        say("\(error)")
        return false
    }
}) {}
