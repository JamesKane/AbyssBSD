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
// close-on-exec from birth; a live service's socket is never taken over.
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
//    sendmsg carrying the descriptors, so the receiver's recvmsg of the length
//    is the one that collects them, then the body follows with plain writes.
//
// Every system call goes through OtoPlatform; this module never sees C.

@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum IPC {
    public enum Transport: Sendable {
        case seqpacket, stream
    }

    /// The largest record the .seqpacket framing sends or accepts.
    public static let maxRecord = 64 * 1024

    /// Where service sockets live, without touching the file system:
    /// `$OTO_RUNTIME_DIR`, else `$XDG_RUNTIME_DIR/otorongo`, else
    /// `/var/run/user/<uid>/otorongo`.
    public static func runtimeDirPath() -> String {
        if let d = unsafe getenv("OTO_RUNTIME_DIR"), unsafe d.pointee != 0 { return unsafe String(cString: d) }
        if let x = unsafe getenv("XDG_RUNTIME_DIR"), unsafe x.pointee != 0 { return unsafe String(cString: x) + "/otorongo" }
        return "/var/run/user/\(geteuid())/otorongo"
    }

    /// The runtime directory, made if missing and checked: a directory, ours,
    /// and mode 0700. For services; a client only needs `runtimeDirPath()`.
    /// Its parent must exist (it is not made: `/var/run/user/<uid>` belongs to
    /// the session, not to us).
    public static func runtimeDir() throws(IPCError) -> String {
        let dir = runtimeDirPath()
        if unsafe mkdir(dir, 0o700) != 0 && errno != EEXIST {
            throw .system(.last("mkdir \(dir)"))
        }
        // lstat, not stat: a symlink planted at the path is refused, not followed.
        var st = stat()
        guard unsafe lstat(dir, &st) == 0 else { throw .system(.last("lstat \(dir)")) }
        guard st.st_mode & S_IFMT == S_IFDIR else { throw .system(SystemError("runtime dir \(dir)", errno: ENOTDIR)) }
        guard st.st_uid == geteuid() else { throw .system(SystemError("runtime dir \(dir) is not ours", errno: EPERM)) }
        if st.st_mode & 0o777 != 0o700, unsafe chmod(dir, 0o700) != 0 {
            throw .system(.last("chmod 0700 \(dir)"))
        }
        return dir
    }

    /// The socket path for a named service.
    public static func socketPath(_ service: String) -> String {
        runtimeDirPath() + "/" + service + ".sock"
    }

    // MARK: - Client

    /// Connect to a service.
    public static func connect(_ service: String, transport: Transport = .seqpacket) throws(IPCError) -> OwnedFD {
        try connect(path: socketPath(service), transport: transport)
    }

    /// Connect to a socket at an explicit path.
    public static func connect(path: String, transport: Transport = .seqpacket) throws(IPCError) -> OwnedFD {
        let sock = OwnedFD(socket(AF_UNIX, socketType(transport), 0))
        guard sock.raw >= 0 else { throw .system(.last("socket")) }
        let rc = unsafe try withSocketAddress(path) { addr, len in unsafe Glibc.connect(sock.raw, addr, len) }
        guard rc == 0 else { throw .system(.last("connect \(path)")) }
        try? UnixSocket.disableSIGPIPE(sock.raw)
        return sock
    }

    /// One request, one reply: connect, send, read the reply, close.
    public static func call(_ service: String, _ request: Msg, transport: Transport = .seqpacket) throws(IPCError) -> Msg {
        let sock = try connect(service, transport: transport)
        try send(request, on: sock.raw, transport: transport)
        return try receive(on: sock.raw, transport: transport)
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
            do { sent = try UnixSocket.send(sock, body, descriptors: fds, endOfRecord: true) }
            catch { throw IPCError(error) }
            guard sent == body.count else { throw .malformed("short record: \(sent) of \(body.count)") }
        case .stream:
            guard body.count + 4 <= Msg.maxFrame else { throw .tooLarge(body.count) }
            var header: [UInt8] = []
            BigEndian.append(UInt32(body.count), to: &header)
            let sent: Int
            do { sent = try UnixSocket.send(sock, header, descriptors: fds) }
            catch { throw IPCError(error) }
            do {
                // A short send of the length: the rest goes as plain bytes.
                if sent < 4 { try UnixSocket.sendAll(sock, Array(header[sent...])) }
                try UnixSocket.sendAll(sock, body)
            } catch {
                throw IPCError(error)
            }
        }
    }

    /// Receive one message. Descriptors that arrive are owned by the returned
    /// message (see `Msg.takeFD`). With .seqpacket, a record larger than
    /// `capacity` (at most `maxRecord`) is a protocol error and the socket is
    /// shut down (the caller still closes it). On either transport, more
    /// descriptors than a message may carry is a protocol error too.
    public static func receive(on sock: Int32, transport: Transport = .seqpacket,
                               capacity: Int = IPC.maxRecord) throws(IPCError) -> Msg {
        switch transport {
        case .seqpacket:
            guard capacity > 0, capacity <= maxRecord else { throw .tooLarge(capacity) }
            let got: UnixSocket.Received
            do { got = try UnixSocket.receive(sock, capacity: capacity, maxDescriptors: Msg.maxFDs) }
            catch { throw IPCError(error) }
            if got.peerClosed { throw .closed }
            if got.truncated {
                closeAll(got.descriptors)
                // The rest of an oversized record may arrive as the next one
                // (FreeBSD). Make the connection unusable rather than misread it.
                _ = shutdown(sock, shutRDWR)
                throw .tooLarge(got.bytes.count)
            }
            return try Msg.unpack(got.bytes, fds: got.descriptors)
        case .stream:
            // The length, and the descriptors that rode with it. Not one byte
            // more: on a stream that byte would be the body's.
            let got: UnixSocket.Received
            do {
                got = try UnixSocket.receive(sock, capacity: 4, maxDescriptors: Msg.maxFDs, detectOversize: false)
            } catch {
                throw IPCError(error)
            }
            if got.peerClosed { throw .closed }
            let fds = got.descriptors
            if got.truncated {
                closeAll(fds)
                throw .malformed("more descriptors than a message may carry")
            }
            let body: [UInt8]
            do throws(IPCError) {
                var header = got.bytes
                if header.isEmpty { throw .closed }
                if header.count < 4 {
                    // A short read of the length: resume it.
                    do { header += try UnixSocket.readExactly(sock, 4 - header.count) }
                    catch { throw IPCError(error) }
                }
                let length = Int(BigEndian.u32(header, at: 0))
                guard length + 4 <= Msg.maxFrame else { throw .tooLarge(length) }
                do { body = try UnixSocket.readExactly(sock, length) }
                catch { throw IPCError(error) }
            } catch {
                closeAll(fds)
                throw error
            }
            return try Msg.unpack(body, fds: fds)     // owns fds from here
        }
    }

    // MARK: - Server

    /// A service listening on `<runtime_dir>/<service>.sock`. Its listening `fd`
    /// is exposed so a run loop can watch it; the service needs no thread.
    public final class Server {
        public let fd: Int32
        public let path: String
        public let transport: Transport
        private var closed = false
        /// The socket file this server made, so it never removes another's.
        private let boundFile: (dev: UInt64, ino: UInt64)

        /// How long to wait on an accepted connection, for its request and
        /// for room to send the reply. A client that connects and says
        /// nothing, or never reads, must not stall the service.
        public var requestTimeout: Double = 2.0

        /// Bind the service socket, replacing a stale one left by a crash.
        public convenience init(service: String, transport: Transport = .seqpacket,
                                backlog: Int32 = 16) throws(IPCError) {
            let dir = try IPC.runtimeDir()
            try self.init(path: dir + "/" + service + ".sock", mode: 0o600, transport: transport, backlog: backlog)
        }

        /// Bind at an explicit path and mode. A service every user may reach is
        /// 0666 **and asks the kernel who called** (`UnixSocket.peerCredentials`).
        ///
        /// A socket file already at `path` is replaced only when nobody is
        /// listening on it (a crash left it behind). A live service there is
        /// `EADDRINUSE`: a second instance must not take over the first's
        /// clients.
        public init(path p: String, mode: mode_t, transport: Transport = .seqpacket,
                    backlog: Int32 = 16) throws(IPCError) {
            self.path = p
            self.transport = transport
            try IPC.removeStaleSocket(p, transport: transport)
            let s = OwnedFD(socket(AF_UNIX, socketType(transport), 0))
            guard s.raw >= 0 else { throw .system(.last("socket")) }
            let rc = unsafe try withSocketAddress(p) { addr, len in unsafe bind(s.raw, addr, len) }
            guard rc == 0 else { throw .system(.last("bind \(p)")) }
            var st = stat()
            guard unsafe chmod(p, mode) == 0, unsafe stat(p, &st) == 0 else {
                let e = SystemError.last("chmod \(p)")
                unsafe unlink(p)
                throw .system(e)
            }
            guard listen(s.raw, backlog) == 0 else {
                let e = SystemError.last("listen \(p)")
                unsafe unlink(p)
                throw .system(e)
            }
            self.boundFile = (UInt64(st.st_dev), UInt64(st.st_ino))
            self.fd = s.release()
        }

        /// Accept one client.
        public func accept() throws(IPCError) -> OwnedFD {
            let c: OwnedFD
            do { c = try UnixSocket.accept(fd) } catch { throw .system(error) }
            try? UnixSocket.disableSIGPIPE(c.raw)
            // A connection accepted from a non-blocking listener inherits
            // O_NONBLOCK on the BSDs, not on Linux (ADE HANDOFF §2.33).
            let flags = fcntl(c.raw, F_GETFL, 0)
            if flags >= 0 { _ = fcntl(c.raw, F_SETFL, flags & ~O_NONBLOCK) }
            if requestTimeout > 0 {
                var tv = timeval(tv_sec: Int(requestTimeout),
                                 tv_usec: Int((requestTimeout - Double(Int(requestTimeout))) * 1_000_000))
                let len = socklen_t(MemoryLayout<timeval>.size)
                _ = unsafe setsockopt(c.raw, SOL_SOCKET, SO_RCVTIMEO, &tv, len)
                _ = unsafe setsockopt(c.raw, SOL_SOCKET, SO_SNDTIMEO, &tv, len)
            }
            return c
        }

        /// Non-blocking mode, so a run loop can poll `accept`.
        public func setNonBlocking(_ nb: Bool) throws(IPCError) {
            let flags = fcntl(fd, F_GETFL, 0)
            guard flags >= 0 else { throw .system(.last("fcntl F_GETFL")) }
            let want = nb ? (flags | O_NONBLOCK) : (flags & ~O_NONBLOCK)
            guard fcntl(fd, F_SETFL, want) >= 0 else { throw .system(.last("fcntl F_SETFL")) }
        }

        /// Accept one connection, read one request, reply with `handler`'s
        /// result. A malformed request costs that connection and nothing else.
        ///
        /// The handler gets the request `inout`: a descriptor it keeps, it
        /// takes with `takeFD`, and every descriptor still attached when it
        /// returns is closed.
        @discardableResult
        public func serveOne(_ handler: (inout Msg) -> Msg) throws(IPCError) -> Bool {
            let c = try accept()
            guard var request = try? IPC.receive(on: c.raw, transport: transport) else { return false }
            let reply = handler(&request)
            request.closeFDs()
            try? IPC.send(reply, on: c.raw, transport: transport)
            return true
        }

        /// Close the listener and remove the socket file, if it is still the
        /// one this server made.
        public func shutdownAndUnlink() {
            guard !closed else { return }
            closed = true
            close(fd)
            var st = stat()
            if unsafe lstat(path, &st) == 0, UInt64(st.st_dev) == boundFile.dev, UInt64(st.st_ino) == boundFile.ino {
                unsafe unlink(path)
            }
        }

        deinit { shutdownAndUnlink() }
    }

    /// Remove a socket file at `path` that nobody is listening on. Nothing
    /// there is fine; a live listener is `EADDRINUSE`. The probe is a
    /// connect: a live service sees one connection that closes without a
    /// request, which `serveOne` drops like any other.
    static func removeStaleSocket(_ path: String, transport: Transport) throws(IPCError) {
        let probe = OwnedFD(socket(AF_UNIX, socketType(transport), 0))
        guard probe.raw >= 0 else { throw .system(.last("socket")) }
        let rc = unsafe try withSocketAddress(path) { addr, len in unsafe Glibc.connect(probe.raw, addr, len) }
        if rc == 0 { throw .system(SystemError("bind \(path): a service is listening", errno: EADDRINUSE)) }
        switch errno {
        case ENOENT:
            return
        case ECONNREFUSED, ENOTSOCK:
            // Left by a crash (or not a socket at all): ours to replace.
            unsafe unlink(path)
        default:
            // EPROTOTYPE (a live socket of the other type), EACCES, ...
            throw .system(.last("bind \(path)"))
        }
    }
}

// MARK: - Helpers

func closeAll(_ fds: [Int32]) { for f in fds where f >= 0 { close(f) } }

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

/// Call `body` with `path` as a `sockaddr_un`, refusing a path that won't fit
/// (104 bytes on BSD, 108 on Linux) rather than truncating it to a different
/// socket.
private func withSocketAddress<R>(_ path: String,
                                  _ body: (UnsafePointer<sockaddr>, socklen_t) -> R) throws(IPCError) -> R {
    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(path.utf8)
    let capacity = MemoryLayout.size(ofValue: addr.sun_path)
    guard bytes.count < capacity else {
        throw .malformed("socket path too long (\(bytes.count) >= \(capacity)): \(path)")
    }
    unsafe withUnsafeMutableBytes(of: &addr.sun_path) { raw in
        unsafe raw.copyBytes(from: bytes)
        unsafe raw[bytes.count] = 0
    }
    return unsafe withUnsafePointer(to: &addr) { p in
        unsafe p.withMemoryRebound(to: sockaddr.self, capacity: 1) { unsafe body($0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
    }
}
