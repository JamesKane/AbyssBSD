// SPDX-License-Identifier: BSD-2-Clause
//
// A stand-in bootstrapd for loginwindow's tests. It takes the real one's
// command line (`--socket P --control-fd N`), listens on P, and writes
// "<method> <name>" to `--report PATH` for everything loginwindow sends. A
// client that sends {ask, name} has it ask loginwindow to start `name`. It
// exits when the control connection closes, as the real one does, or with
// `--exit-after-grants N` after N grants.

@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

var socketPath = "", control: Int32 = -1, report = "", exitAfter = -1
var args = CommandLine.arguments.dropFirst()[...]
while let a = args.popFirst() {
    switch a {
    case "--socket": socketPath = args.popFirst() ?? ""
    case "--control-fd": control = Int32(args.popFirst() ?? "") ?? -1
    case "--report": report = args.popFirst() ?? ""
    case "--exit-after-grants": exitAfter = Int(args.popFirst() ?? "") ?? -1
    default: break
    }
}
guard control >= 0, let server = try? IPC.Server(path: socketPath, mode: 0o600) else { exit(2) }
try? server.setNonBlocking(true)

var grants = 0
while true {
    var fds = [pollfd(fd: server.fd, events: Int16(POLLIN), revents: 0),
               pollfd(fd: control, events: Int16(POLLIN), revents: 0)]
    if unsafe poll(&fds, 2, -1) < 0 { if errno == EINTR { continue }; exit(3) }
    if fds[0].revents != 0, let c = try? server.accept() {
        // Readiness probes say nothing and close; a test asks.
        var wait = pollfd(fd: c.raw, events: Int16(POLLIN), revents: 0)
        if unsafe poll(&wait, 1, 100) > 0, var request = try? IPC.receive(on: c.raw) {
            if let name = request.string("ask") {
                var start = Msg()
                start.set("method", "start")
                start.set("name", name)
                try? IPC.send(start, on: control)
            }
            request.closeFDs()
        }
    }
    if fds[1].revents != 0 {
        guard var m = try? IPC.receive(on: control) else { exit(0) }   // loginwindow has gone
        let method = m.string("method") ?? ""
        if let name = m.string("name"), !report.isEmpty {
            let fd = unsafe open(report, O_WRONLY | O_NONBLOCK)
            if fd >= 0 {
                let line = Array("\(method) \(name)\n".utf8)
                _ = unsafe line.withUnsafeBufferPointer { unsafe write(fd, $0.baseAddress, $0.count) }
                close(fd)
            }
        }
        m.closeFDs()
        if method == "grant" { grants += 1 }
        if exitAfter >= 0 && grants >= exitAfter { exit(0) }
    }
}
