// SPDX-License-Identifier: BSD-2-Clause
//
// `lsd`: the session's one launcher (PHASE4 S3.3, D7). `loginwindow` starts
// it as an ordinary service, **not** a shell process: it has no privileged
// display to pass on.
//
// It answers one request at a time. A client that says nothing is dropped at
// the request's timeout.

import Foundation
import LaunchServicesCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

func say(_ line: String) {
    FileHandle.standardError.write(Data("lsd: \(line)\n".utf8))
}

let environment = ProcessInfo.processInfo.environment
var service = LaunchService(index: ApplicationIndex(environment: environment),
                            launcher: Launcher(home: environment["HOME"] ?? "/"))
service.index.scan()

let registration: Bootstrap.Registration
do { registration = try Bootstrap.checkIn(LaunchWire.serviceName) } catch {
    say("can't claim \(LaunchWire.serviceName): \(error)")
    exit(1)
}
say("ready, \(service.index.applications.count) applications")

while true {
    var waiting = pollfd(fd: registration.fd, events: Int16(POLLIN), revents: 0)
    if unsafe poll(&waiting, 1, -1) < 0 {
        if errno == EINTR { continue }
        say(unsafe "poll: \(String(cString: strerror(errno)))")
        exit(1)
    }
    let client: Bootstrap.Accepted
    do {
        guard let accepted = try registration.accept() else { continue }
        client = accepted
    } catch {
        // bootstrapd has gone, and the name with it.
        say("\(error)")
        exit(1)
    }
    defer { close(client.fd) }
    guard client.credentials.uid == getuid() else { continue }
    Bootstrap.applyTimeouts(client.fd, seconds: Bootstrap.requestTimeout)
    do {
        var request = try IPC.receive(on: client.fd)
        defer { request.closeFDs() }
        let reply = service.reply(to: request)
        if let pid = reply.uint64("pid0") { say("started pid \(pid)") }
        try IPC.send(reply, on: client.fd)
    } catch {
        say("a request: \(error)")
    }
}
