// SPDX-License-Identifier: BSD-2-Clause
//
// bootstrapd: the session's name service (PHASE3 P3.7). loginwindow starts it
// first, with its end of a control connection as descriptor 3:
//
//   bootstrapd [--socket PATH] [--control-fd N] [--hold SECONDS] [--max-clients N] [--verbose]
//
// The socket defaults to `<runtime dir>/bootstrap.sock`. Without a control
// connection, only per-process names can be claimed (development and tests).
// `--hold` is how long a connection waits for a service on its way (tests).

@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import BootstrapCore

#if canImport(Glibc)
import Glibc
#endif

func fail(_ s: String) -> Never {
    let b = Array("bootstrapd: \(s)\n".utf8)
    _ = unsafe b.withUnsafeBufferPointer { unsafe write(2, $0.baseAddress, $0.count) }
    exit(2)
}

var socketPath: String?
var controlFD: Int32?
var verbose = false
var hold = Bootstrapd.holdSeconds
var maxClients = Bootstrapd.maxClientConnections
var args = CommandLine.arguments.dropFirst()[...]
while let a = args.popFirst() {
    switch a {
    case "--socket":
        guard let p = args.popFirst() else { fail("--socket needs a path") }
        socketPath = p
    case "--control-fd":
        guard let v = args.popFirst(), let n = Int32(v), n >= 3, fcntl(n, F_GETFD) >= 0 else {
            fail("--control-fd needs an open descriptor of 3 or more")
        }
        _ = fcntl(n, F_SETFD, FD_CLOEXEC)
        controlFD = n
    case "--hold":
        guard let v = args.popFirst(), let n = Double(v), n > 0, n <= 600 else { fail("--hold needs seconds") }
        hold = n
    case "--max-clients":
        guard let v = args.popFirst(), let n = Int(v), n >= 1, n <= 65_536 else { fail("--max-clients needs a count") }
        maxClients = n
    case "--verbose": verbose = true
    default: fail("unknown argument \(a)")
    }
}

if socketPath == nil {
    do { _ = try IPC.runtimeDir() } catch { fail("\(error)") }
    socketPath = Bootstrap.socketPath
}
let stop: Int32
do { stop = try Platform.signalPipe([SIGTERM, SIGINT, SIGHUP]) } catch { fail("\(error)") }
// The daemon lives only inside this scope, so it is released, and its
// socket unlinked, before the process exits (exit(0) skips deinit).
do {
    let daemon = try Bootstrapd(socketPath: socketPath!, control: controlFD, holdFor: hold, maxClients: maxClients, echo: verbose)
    daemon.run(stop: stop)
} catch { fail("\(error)") }
exit(0)
