// SPDX-License-Identifier: BSD-2-Clause
//
// The transport: where sockets live, how a message is framed, and the
// service/client pair.
//
// Imported from ADE's CurrentIPC (AbyssBSD desktop/de/currentipc/Current.swift,
// e329b0c2^), relicensed BSD-2-Clause by the owner. Changes: the runtime
// directory is $OTO_RUNTIME_DIR, else $XDG_RUNTIME_DIR/otorongo; a second
// transport, SOCK_SEQPACKET, carries one message per record
// (docs/design/SERVICES-IPC-BUNDLES.md §3) and is the default; sockets are
// close-on-exec.
//
// Two framings:
//
//  - **.seqpacket** (default): one message is one record, sent with its
//    descriptors in a single sendmsg ending in MSG_EOR. Records are capped at
//    `maxRecord`; bigger payloads travel as a sealed shm descriptor. A record
//    that does not fit is a protocol error, and the connection is shut down:
//    FreeBSD 15.1 does not flag the truncation (no MSG_TRUNC) and delivers the
//    rest as the next record, so reading on would misparse it (found in P1.2).
//  - **.stream**: ADE's framing. A 4-byte big-endian length goes out in its own
//    sendmsg carrying the descriptors, so the receiver's 4-byte recvmsg is the
//    one that collects them, then the body follows with plain writes.

import COtoPlatform
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

@_spi(Otorongo)
public enum IPC {
    public enum Transport: Sendable {
        case seqpacket, stream
    }

    /// The largest record the .seqpacket framing sends or accepts.
    public static let maxRecord = 64 * 1024

    /// The per-user runtime directory holding service sockets, created 0700.
    ///
    /// `$OTO_RUNTIME_DIR`, else `$XDG_RUNTIME_DIR/otorongo`, else
    /// `/var/run/user/<uid>/otorongo`.
    public static func runtimeDir() throws(IPCError) -> String {
        let dir: String
        if let d = getenv("OTO_RUNTIME_DIR"), d.pointee != 0 {
            dir = String(cString: d)
        } else if let x = getenv("XDG_RUNTIME_DIR"), x.pointee != 0 {
            dir = String(cString: x) + "/otorongo"
        } else {
            dir = "/var/run/user/\(geteuid())/otorongo"
        }
        if mkdir(dir, 0o700) != 0 && errno != EEXIST {
            throw .system(errno, "mkdir \(dir)")
        }
        if chmod(dir, 0o700) != 0 {
            throw .system(errno, "chmod 0700 \(dir)")
        }
        return dir
    }

    /// The socket path for a named service.
    public static func socketPath(_ service: String) throws(IPCError) -> String {
        try runtimeDir() + "/" + service + ".sock"
    }

    // MARK: - Client

    /// Connect to a service. The caller owns the socket and closes it.
    public static func connect(_ service: String, transport: Transport = .seqpacket) throws(IPCError) -> Int32 {
        try connect(path: socketPath(service), transport: transport)
    }

    /// Connect to a socket at an explicit path.
    public static func connect(path: String, transport: Transport = .seqpacket) throws(IPCError) -> Int32 {
        let sock = socket(AF_UNIX, socketType(transport), 0)
        guard sock >= 0 else { throw .system(errno, "socket") }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        do throws(IPCError) {
            try setSunPath(&addr, path)
        } catch {
            close(sock)
            throw error
        }
        let rc = withUnsafePointer(to: &addr) { p -> Int32 in
            p.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Glibc.connect(sock, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard rc == 0 else {
            let e = errno
            close(sock)
            throw .system(e, "connect \(path)")
        }
        try? UnixSocket.disableSIGPIPE(sock)
        return sock
    }

    /// One request, one reply: connect, send, read the reply, close.
    public static func call(_ service: String, _ request: Msg, transport: Transport = .seqpacket) throws(IPCError) -> Msg {
        let sock = try connect(service, transport: transport)
        defer { close(sock) }
        try send(request, on: sock, transport: transport)
        return try receive(on: sock, transport: transport)
    }

    // MARK: - Framing

    /// Send one message, and its descriptors, on a connected socket.
    public static func send(_ msg: Msg, on sock: Int32, transport: Transport = .seqpacket) throws(IPCError) {
        let body = try msg.pack()
        let fds = msg.attachedFDs
        switch transport {
        case .seqpacket:
            guard body.count <= maxRecord else { throw .tooLarge(body.count) }
            let sent: Int
            do {
                sent = try UnixSocket.send(sock, body, descriptors: fds, endOfRecord: true)
            } catch {
                throw error.errno == EPIPE ? .closed : .system(error.errno, "sendmsg")
            }
            guard sent == body.count else { throw .malformed("short record: \(sent) of \(body.count)") }
        case .stream:
            guard body.count + 4 <= Msg.maxFrame else { throw .tooLarge(body.count) }
            let header = be32(UInt32(body.count))
            let sent: Int
            do {
                sent = try UnixSocket.send(sock, header, descriptors: fds)
            } catch {
                throw error.errno == EPIPE ? .closed : .system(error.errno, "sendmsg")
            }
            guard sent == 4 else { throw .closed }
            do {
                try UnixSocket.sendAll(sock, body)
            } catch {
                throw error.errno == EPIPE ? .closed : .system(error.errno, "send")
            }
        }
    }

    /// Receive one message. Descriptors that arrive are owned by the returned
    /// message (see `Msg.takeFD`). With .seqpacket, a record larger than
    /// `capacity` (at most `maxRecord`) is a protocol error and the socket is
    /// shut down (the caller still closes it).
    public static func receive(on sock: Int32, transport: Transport = .seqpacket,
                               capacity: Int = IPC.maxRecord) throws(IPCError) -> Msg {
        switch transport {
        case .seqpacket:
            guard capacity > 0, capacity <= maxRecord else { throw .tooLarge(capacity) }
            let got: UnixSocket.Received
            do {
                got = try UnixSocket.receive(sock, capacity: capacity, maxDescriptors: Msg.maxFDs)
            } catch {
                throw .system(error.errno, "recvmsg")
            }
            if got.peerClosed { throw .closed }
            if got.truncated {
                for f in got.descriptors { close(f) }
                // The rest of an oversized record may arrive as the next one
                // (FreeBSD). Make the connection unusable rather than misread it.
                _ = shutdown(sock, shutRDWR)
                throw .tooLarge(got.bytes.count)
            }
            return try Msg.unpack(got.bytes, fds: got.descriptors)
        case .stream:
            let (header, fds) = try receiveHeader(sock)
            let length = Int(header.reduce(UInt32(0)) { $0 << 8 | UInt32($1) })
            guard length + 4 <= Msg.maxFrame else {
                for f in fds { close(f) }
                throw .tooLarge(length)
            }
            let body: [UInt8]
            do throws(IPCError) {
                body = try readAll(sock, length)
            } catch {
                for f in fds { close(f) }
                throw error
            }
            return try Msg.unpack(body, fds: fds)
        }
    }

    /// Exactly four bytes, and the descriptors that rode with them. Not
    /// `UnixSocket.receive`, which reads one byte past its capacity to detect
    /// truncated records, and would steal a byte of the body from a stream.
    private static func receiveHeader(_ sock: Int32) throws(IPCError) -> ([UInt8], [Int32]) {
        var header = [UInt8](repeating: 0, count: 4)
        var fds = [Int32](repeating: -1, count: Msg.maxFDs)
        var nfds: Int32 = 0, truncated: Int32 = 0
        let n = header.withUnsafeMutableBytes { h in
            fds.withUnsafeMutableBufferPointer { f in
                oto_recvmsg_fds(sock, h.baseAddress, 4, f.baseAddress, Int32(Msg.maxFDs), &nfds, &truncated)
            }
        }
        if n < 0 { throw .system(errno, "recvmsg") }
        let received = Array(fds[0..<Int(nfds)])
        if n == 0 { for f in received { close(f) }; throw .closed }
        guard n == 4 else {
            for f in received { close(f) }
            throw .malformed("short length prefix (\(n) bytes)")
        }
        return (header, received)
    }

    // MARK: - Server

    /// A service listening on `<runtime_dir>/<service>.sock`. Its listening `fd`
    /// is exposed so a run loop can watch it; the service needs no thread.
    public final class Server {
        public let fd: Int32
        public let path: String
        public let transport: Transport
        private var closed = false

        /// How long to wait for a request on an accepted connection. A client
        /// that connects and says nothing must not stall the service.
        public var requestTimeout: Double = 2.0

        /// Bind the service socket, replacing a stale one left by a crash.
        public convenience init(service: String, transport: Transport = .seqpacket,
                                backlog: Int32 = 16) throws(IPCError) {
            try self.init(path: IPC.socketPath(service), mode: 0o600, transport: transport, backlog: backlog)
        }

        /// Bind at an explicit path and mode. A service every user may reach is
        /// 0666 **and asks the kernel who called** (`UnixSocket.peerCredentials`).
        public init(path p: String, mode: mode_t, transport: Transport = .seqpacket,
                    backlog: Int32 = 16) throws(IPCError) {
            self.path = p
            self.transport = transport
            let s = socket(AF_UNIX, socketType(transport), 0)
            guard s >= 0 else { throw .system(errno, "socket") }
            unlink(p)      // a leftover socket file would make bind fail with EADDRINUSE
            var addr = sockaddr_un()
            addr.sun_family = sa_family_t(AF_UNIX)
            do throws(IPCError) {
                try setSunPath(&addr, p)
            } catch {
                close(s)
                throw error
            }
            let rc = withUnsafePointer(to: &addr) { ptr -> Int32 in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    bind(s, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
                }
            }
            guard rc == 0 else {
                let e = errno
                close(s)
                throw .system(e, "bind \(p)")
            }
            _ = chmod(p, mode)
            guard listen(s, backlog) == 0 else {
                let e = errno
                close(s)
                unlink(p)
                throw .system(e, "listen \(p)")
            }
            self.fd = s
        }

        /// Accept one client. The returned socket is the caller's to close.
        public func accept() throws(IPCError) -> Int32 {
            let c = Glibc.accept(fd, nil, nil)
            guard c >= 0 else { throw .system(errno, "accept") }
            _ = fcntl(c, F_SETFD, FD_CLOEXEC)
            try? UnixSocket.disableSIGPIPE(c)
            // A connection accepted from a non-blocking listener inherits
            // O_NONBLOCK on the BSDs, not on Linux (ADE HANDOFF §2.33).
            let flags = fcntl(c, F_GETFL, 0)
            if flags >= 0 { _ = fcntl(c, F_SETFL, flags & ~O_NONBLOCK) }
            if requestTimeout > 0 {
                var tv = timeval(tv_sec: Int(requestTimeout),
                                 tv_usec: Int((requestTimeout - Double(Int(requestTimeout))) * 1_000_000))
                _ = setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
            }
            return c
        }

        /// Non-blocking mode, so a run loop can poll `accept`.
        public func setNonBlocking(_ nb: Bool) throws(IPCError) {
            let flags = fcntl(fd, F_GETFL, 0)
            guard flags >= 0 else { throw .system(errno, "fcntl F_GETFL") }
            let want = nb ? (flags | O_NONBLOCK) : (flags & ~O_NONBLOCK)
            guard fcntl(fd, F_SETFL, want) >= 0 else { throw .system(errno, "fcntl F_SETFL") }
        }

        /// Accept one connection, read one request, reply with `handler`'s
        /// result. A malformed request costs that connection and nothing else.
        @discardableResult
        public func serveOne(_ handler: (Msg) -> Msg) throws(IPCError) -> Bool {
            let c = try accept()
            defer { close(c) }
            guard var request = try? IPC.receive(on: c, transport: transport) else { return false }
            let reply = handler(request)
            request.closeFDs()      // whatever the handler didn't take
            try? IPC.send(reply, on: c, transport: transport)
            return true
        }

        public func shutdownAndUnlink() {
            guard !closed else { return }
            closed = true
            close(fd)
            unlink(path)
        }

        deinit { shutdownAndUnlink() }
    }
}

// MARK: - Helpers

// SHUT_RDWR imports as an Int32 on Linux and as the enum `shutdown_how` on FreeBSD.
#if os(Linux)
private let shutRDWR = Int32(SHUT_RDWR)
#else
private let shutRDWR = Int32(SHUT_RDWR.rawValue)
#endif

func socketType(_ t: IPC.Transport) -> Int32 {
    #if os(Linux)
    let base = t == .seqpacket ? Int32(SOCK_SEQPACKET.rawValue) : Int32(SOCK_STREAM.rawValue)
    return base | Int32(SOCK_CLOEXEC.rawValue)
    #else
    let base = t == .seqpacket ? Int32(SOCK_SEQPACKET) : Int32(SOCK_STREAM)
    return base | Int32(SOCK_CLOEXEC)
    #endif
}

/// Copy `path` into a `sockaddr_un`, refusing one that won't fit (104 bytes on
/// BSD, 108 on Linux) rather than truncating to a different socket.
private func setSunPath(_ addr: inout sockaddr_un, _ path: String) throws(IPCError) {
    let bytes = Array(path.utf8)
    let capacity = MemoryLayout.size(ofValue: addr.sun_path)
    guard bytes.count < capacity else {
        throw .malformed("socket path too long (\(bytes.count) >= \(capacity)): \(path)")
    }
    withUnsafeMutableBytes(of: &addr.sun_path) { raw in
        raw.copyBytes(from: bytes)
        raw[bytes.count] = 0
    }
}

private func be32(_ v: UInt32) -> [UInt8] {
    [UInt8(truncatingIfNeeded: v >> 24), UInt8(truncatingIfNeeded: v >> 16),
     UInt8(truncatingIfNeeded: v >> 8), UInt8(truncatingIfNeeded: v)]
}

/// Read exactly `count` bytes. A zero read means the peer hung up mid-message.
private func readAll(_ fd: Int32, _ count: Int) throws(IPCError) -> [UInt8] {
    var buf = [UInt8](repeating: 0, count: count)
    var off = 0
    while off < count {
        let n = buf.withUnsafeMutableBufferPointer {
            read(fd, $0.baseAddress! + off, count - off)
        }
        if n < 0 {
            if errno == EINTR { continue }
            throw .system(errno, "read")
        }
        if n == 0 { throw .closed }
        off += n
    }
    return buf
}
