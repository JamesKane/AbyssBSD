// SPDX-License-Identifier: BSD-2-Clause
//
// A stand-in WindowServer for loginwindow's tests. It takes the real one's
// command line (`<mode> --socket P --privileged-socket Q`), listens on both
// sockets, accepts connections and keeps them, and exits on SIGTERM. Test
// options:
//   --exit-after-privileged N   exit after accepting N privileged connections
//   --fail                      exit 1 at once, listening on nothing

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

var socketPath = "", privilegedPath = "", exitAfter = -1
var args = CommandLine.arguments.dropFirst(2)[...]
while let a = args.popFirst() {
    switch a {
    case "--socket": socketPath = args.popFirst() ?? ""
    case "--privileged-socket": privilegedPath = args.popFirst() ?? ""
    case "--exit-after-privileged": exitAfter = Int(args.popFirst() ?? "") ?? -1
    case "--fail": exit(1)
    default: break
    }
}

func listenOn(_ path: String) -> Int32 {
    #if os(Linux)
    let fd = socket(AF_UNIX, Int32(SOCK_STREAM.rawValue), 0)
    #else
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    #endif
    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(path.utf8)
    unsafe withUnsafeMutableBytes(of: &addr.sun_path) { raw in for (i, b) in bytes.enumerated() where i < raw.count - 1 { unsafe raw[i] = b } }
    unsafe unlink(path)
    let ok = unsafe withUnsafePointer(to: &addr) {
        unsafe $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { unsafe bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
    }
    guard fd >= 0, ok == 0, listen(fd, 16) == 0 else { exit(2) }
    return fd
}

let ordinary = listenOn(socketPath), privileged = listenOn(privilegedPath)
var kept: [Int32] = []
var privilegedCount = 0
while true {
    var fds = [pollfd(fd: ordinary, events: Int16(POLLIN), revents: 0),
               pollfd(fd: privileged, events: Int16(POLLIN), revents: 0)]
    if unsafe poll(&fds, 2, -1) < 0 { if errno == EINTR { continue }; exit(3) }
    if fds[0].revents != 0 { let c = accept(ordinary, nil, nil); if c >= 0 { close(c) } }
    if fds[1].revents != 0 {
        let c = accept(privileged, nil, nil)
        if c >= 0 { kept.append(c); privilegedCount += 1 }
        if exitAfter >= 0 && privilegedCount >= exitAfter { exit(0) }
    }
}
