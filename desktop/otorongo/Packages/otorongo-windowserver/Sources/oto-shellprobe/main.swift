// SPDX-License-Identifier: BSD-2-Clause
//
// oto-shellprobe: one process that is both a shell client and a service, as
// SystemUIServer will be, for the session smoke run (PHASE4 S1 exit). Under
// `loginwindow --shell-service com.otorongo.shellprobe=PATH` it binds
// otorongo_shell_v1 on the connection loginwindow hands it
// (`WAYLAND_SOCKET`), claims the system name through its grant
// (`OTO_BOOTSTRAP_FD`), prints one line saying so, and stays until the
// WindowServer goes. Not part of the product.

import Foundation
import CWaylandTestClient
@_spi(Otorongo) import OtoIPC

let serviceName = "com.otorongo.shellprobe"

func fail(_ why: String) -> Never {
    FileHandle.standardError.write(Data("oto-shellprobe: \(why)\n".utf8))
    exit(1)
}

guard let value = ProcessInfo.processInfo.environment["WAYLAND_SOCKET"], let displayFD = Int32(value) else {
    fail("no WAYLAND_SOCKET: loginwindow starts this as a shell process")
}
unsafe unsetenv("WAYLAND_SOCKET")
guard let client = unsafe tc_connect_fd(displayFD) else { fail("cannot connect on descriptor \(displayFD)") }

var global: UInt32 = 0
for _ in 0..<500 where global == 0 {
    guard unsafe tc_pump(client) else { fail("the WindowServer closed the connection") }
    global = unsafe tc_global_name(client, "otorongo_shell_v1")
    if global == 0 { usleep(2000) }
}
guard global != 0, unsafe tc_shell_bind(client, global) else { fail("no otorongo_shell_v1: not a privileged connection") }

let registration: Bootstrap.Registration
do { registration = try Bootstrap.checkIn(serviceName) } catch { fail("check in: \(error)") }
// Without a grant `checkIn` falls back to a socket of its own, which is not
// what this proves.
guard registration.viaBootstrap else { fail("\(serviceName) was not claimed through bootstrapd") }

// The first `focused` arrives on bind: proof the binding is live.
for _ in 0..<500 where unsafe tc_shell_focus_events(client) == 0 {
    guard unsafe tc_pump(client) else { fail("the WindowServer closed the connection") }
    usleep(2000)
}
guard unsafe tc_shell_focus_events(client) > 0 else { fail("otorongo_shell_v1 sent no focused event") }
FileHandle.standardOutput.write(Data("oto-shellprobe: shell bound and \(serviceName) claimed through bootstrapd\n".utf8))

while unsafe tc_pump(client) { usleep(20_000) }
unsafe tc_disconnect(client)
