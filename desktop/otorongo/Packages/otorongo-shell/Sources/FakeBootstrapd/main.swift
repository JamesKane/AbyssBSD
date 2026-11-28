// SPDX-License-Identifier: BSD-2-Clause
//
// A stand-in bootstrapd for loginwindow's tests. It takes the real one's
// command line (`--socket P --control-fd N`), listens on P, and writes
// "grant <name>" to `--report PATH` for every grant loginwindow sends. It
// exits when the control connection closes, as the real one does, or with
// `--exit-after-grants N` after N grants.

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
    if poll(&fds, 2, -1) < 0 { if errno == EINTR { continue }; exit(3) }
    if fds[0].revents != 0, let c = try? server.accept() { _ = consume c }
    if fds[1].revents != 0 {
        guard var m = try? IPC.receive(on: control) else { exit(0) }   // loginwindow has gone
        if m.string("method") == "grant", let name = m.string("name"), !report.isEmpty {
            let fd = open(report, O_WRONLY | O_NONBLOCK)
            if fd >= 0 {
                let line = Array("grant \(name)\n".utf8)
                _ = line.withUnsafeBufferPointer { write(fd, $0.baseAddress, $0.count) }
                close(fd)
            }
        }
        m.closeFDs()
        grants += 1
        if exitAfter >= 0 && grants >= exitAfter { exit(0) }
    }
}
