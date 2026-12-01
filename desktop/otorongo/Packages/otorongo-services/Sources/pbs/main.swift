// SPDX-License-Identifier: BSD-2-Clause
//
// `pbs`, the pasteboard server (PHASE4 S4.2, D8). `loginwindow` starts it as
// a shell process and a service (`--shell-service com.otorongo.pbs=PATH`):
// the selection is behind the privileged socket. It exits when the
// WindowServer goes.

import Foundation
import PasteboardCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

func say(_ line: String) {
    FileHandle.standardError.write(Data("pbs: \(line)\n".utf8))
}

let server: PasteboardServer
do { server = try PasteboardServer() } catch {
    say(error.why)
    exit(1)
}
server.say = say

let registration: Bootstrap.Registration
do { registration = try Bootstrap.checkIn(PasteboardService.name) } catch {
    say("can't claim \(PasteboardService.name): \(error)")
    exit(1)
}
say("ready")

server.run(listener: registration.fd) {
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
}
say("the session is over")
