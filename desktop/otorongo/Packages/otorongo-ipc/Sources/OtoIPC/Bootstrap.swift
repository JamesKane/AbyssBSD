// SPDX-License-Identifier: BSD-2-Clause
//
// The client side of `bootstrapd`, the session's name service (PHASE3 P3.7,
// SERVICES-IPC-BUNDLES §2). New for Otorongo: ADE had no broker on purpose,
// and `bootstrapd` keeps that spirit. It only introduces: it never relays a
// message, and it keeps no state but the table of names.
//
// - **Check-in**: a service registers a name over a connection it keeps.
//   Requests reach it down that connection as `connect` messages, each
//   carrying a fresh connection to one client and the client's credentials.
// - **Look-up**: a client names a service and gets a connected descriptor.
//   `bootstrapd` made the pair, handed one end to the service with the
//   credentials it read from the client's *own* connection (the only place
//   they are true: a descriptor passed on carries its maker's credentials),
//   and handed the other end back.
// - **On demand** (PHASE4 S4.4): a service `loginwindow` has started but
//   that hasn't checked in, or one it starts when first asked for, can be
//   looked up already. The client has its end at once; what it sends waits
//   there. If the service never comes, the connection ends.
// - **Two name spaces.** A name whose last dot-separated part is a decimal
//   number (`menus.com.example.converter.4242`) is **per-process**: only the
//   process with that pid may claim it. Every other name is a **system
//   name**: only a process `loginwindow` started under that name may claim
//   it, through the connection `loginwindow` granted it (descriptor
//   `$OTO_BOOTSTRAP_FD`).
// - **Without `bootstrapd`** (nested runs, tests, another compositor): a
//   service listens on `<runtime dir>/<name>.sock` and clients connect there;
//   credentials come from the socket itself. Which path is taken is decided
//   by whether `bootstrapd` answers a connection (ADE HANDOFF §2.42).
//
// Names are bytes from [A-Za-z0-9._-], at most `maxNameLength`, checked as
// bytes (CLAUDE.md), so a name is also a safe file name for the fallback.

@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum Bootstrap {
    /// Where `bootstrapd` listens.
    public static var socketPath: String { IPC.runtimeDirPath() + "/bootstrap.sock" }

    /// The variable naming the descriptor `loginwindow` granted a service for
    /// its system name.
    public static let grantVariable = "OTO_BOOTSTRAP_FD"

    /// Long enough for `menus.<bundle id>.<pid>`, short enough that the
    /// fallback's `<runtime dir>/<name>.sock` stays inside `sun_path`.
    public static let maxNameLength = 64

    /// How long a service waits for a client's request on a connection it
    /// was handed, and for room to send its reply (as `IPC.Server` does).
    public static let requestTimeout = 2.0

    // MARK: - Names

    /// Whether `name` is a name at all: 1…`maxNameLength` bytes of
    /// [A-Za-z0-9._-], not starting or ending with a dot, no empty part.
    public static func isValid(_ name: String) -> Bool {
        let b = Array(name.utf8)
        guard !b.isEmpty, b.count <= maxNameLength, b.first != 0x2E, b.last != 0x2E else { return false }
        var previousDot = false
        for c in b {
            switch c {
            case 0x30...0x39, 0x41...0x5A, 0x61...0x7A, 0x2D, 0x5F: previousDot = false
            case 0x2E:
                if previousDot { return false }
                previousDot = true
            default: return false
            }
        }
        return true
    }

    /// The pid a per-process name belongs to, or nil for a system name.
    public static func owningPid(_ name: String) -> Int32? {
        let b = Array(name.utf8)
        guard let dot = b.lastIndex(of: 0x2E), dot > 0 else { return nil }
        let digits = b[(dot + 1)...]
        guard !digits.isEmpty, digits.count <= 9, digits.first != 0x30,
              digits.allSatisfy({ (0x30...0x39).contains($0) }) else { return nil }
        var n: Int32 = 0
        for d in digits { n = n * 10 + Int32(d - 0x30) }
        return n
    }

    // MARK: - Clients

    /// Whether `bootstrapd` is answering. Connecting is the test.
    public static func isRunning() -> Bool {
        (try? IPC.connect(path: socketPath)) != nil
    }

    /// A connection to the service called `name`. Through `bootstrapd` when
    /// it runs; otherwise straight to `<runtime dir>/<name>.sock`. It never
    /// waits for the service: a name nobody holds or is about to fails at
    /// once, and one on its way is answered at once, the connection ending
    /// if the service doesn't come. So bound the reply you wait for.
    public static func lookUp(_ name: String) throws(IPCError) -> OwnedFD {
        guard isValid(name) else { throw .malformed("not a service name: \(name)") }
        guard let b = try? IPC.connect(path: socketPath) else {
            return try IPC.connect(name)
        }
        applyTimeouts(b.raw, seconds: requestTimeout)   // never for ever
        var request = Msg()
        request.set("method", "look-up")
        request.set("name", name)
        try IPC.send(request, on: b.raw)
        var reply = try IPC.receive(on: b.raw)
        guard reply.bool("ok") == true, let fd = reply.takeFD("connection") else {
            reply.closeFDs()
            throw .system(SystemError("look up \(name): \(reply.string("error") ?? "refused")", errno: ENOENT))
        }
        reply.closeFDs()
        return OwnedFD(fd)
    }

    /// The names that start with `prefix` and answer: from `bootstrapd`, or,
    /// without it, the live sockets in the runtime directory (a socket a
    /// crash left behind is not a service).
    public static func list(prefix: String) -> [String] {
        if let b = try? IPC.connect(path: socketPath) {
            applyTimeouts(b.raw, seconds: requestTimeout)
            var request = Msg()
            request.set("method", "list")
            request.set("prefix", prefix)
            guard (try? IPC.send(request, on: b.raw)) != nil,
                  var reply = try? IPC.receive(on: b.raw) else { return [] }
            reply.closeFDs()
            return (try? unpackNames(reply.bytes("names"))) ?? []
        }
        let dir = IPC.runtimeDirPath()
        guard let d = unsafe opendir(dir) else { return [] }
        defer { unsafe closedir(d) }
        var names: [String] = []
        let pre = Array(prefix.utf8), suffix = Array(".sock".utf8)
        while let e = unsafe readdir(d) {
            let file: [UInt8] = unsafe withUnsafeBytes(of: e.pointee.d_name) { raw in
                let bytes = unsafe raw.bindMemory(to: UInt8.self)
                return unsafe Array(bytes.prefix(while: { $0 != 0 }))
            }
            guard file.count > suffix.count, file.starts(with: pre), file.suffix(suffix.count).elementsEqual(suffix)
            else { continue }
            let name = String(decoding: file.dropLast(suffix.count), as: UTF8.self)
            if isValid(name), (try? IPC.connect(name)) != nil { names.append(name) }
        }
        return names.sorted()
    }

    // MARK: - Services

    /// Register `name`. Through `bootstrapd` when it runs (with the granted
    /// connection for a system name, if `loginwindow` granted one);
    /// otherwise listen on `<runtime dir>/<name>.sock`.
    public static func checkIn(_ name: String) throws(IPCError) -> Registration {
        guard isValid(name) else { throw .malformed("not a service name: \(name)") }
        if let granted = takeGrant() {
            return try Registration(name: name, bootstrap: granted)
        }
        if let b = try? IPC.connect(path: socketPath) {
            return try Registration(name: name, bootstrap: b)
        }
        return try Registration(name: name, fallback: IPC.Server(service: name))
    }

    /// The granted connection, taken once: the variable is removed and the
    /// descriptor made close-on-exec, so nothing this process starts
    /// inherits the grant.
    static func takeGrant() -> OwnedFD? {
        guard let v = unsafe getenv(grantVariable) else { return nil }
        let digits = Array(unsafe String(cString: v).utf8)
        unsafe unsetenv(grantVariable)
        guard !digits.isEmpty, digits.count <= 9, digits.allSatisfy({ (0x30...0x39).contains($0) }) else { return nil }
        var fd: Int32 = 0
        for d in digits { fd = fd * 10 + Int32(d - 0x30) }
        guard fcntl(fd, F_GETFD) >= 0 else { return nil }
        _ = fcntl(fd, F_SETFD, FD_CLOEXEC)
        return OwnedFD(fd)
    }

    /// A connection a service was handed, and who is at the other end. The
    /// service owns `fd`.
    public struct Accepted: Sendable {
        public let fd: Int32
        public let credentials: UnixSocket.PeerCredentials
        /// The name the client looked up: the registration's own, or one it
        /// `claim`ed besides.
        public let name: String
    }

    /// A checked-in name. Watch `fd` in the run loop; when it is readable,
    /// `accept()` returns the next client, or nil when there was none after
    /// all.
    public final class Registration {
        public let name: String
        /// True when the name is held by `bootstrapd`, false for the
        /// fallback socket.
        public let viaBootstrap: Bool
        private var connection: Int32 = -1
        private var server: IPC.Server?

        /// The descriptor to watch.
        public var fd: Int32 { server?.fd ?? connection }

        /// Told how each `claim` went: the name, and why it was refused, or
        /// nil when it was granted. Called from `accept`.
        public var claimAnswered: ((String, String?) -> Void)?

        init(name: String, bootstrap c: consuming OwnedFD, timeout: Double = Bootstrap.requestTimeout) throws(IPCError) {
            self.name = name
            viaBootstrap = true
            let raw = c.release()
            connection = raw
            var request = Msg()
            request.set("method", "check-in")
            request.set("name", name)
            // Never for ever: a `bootstrapd` that has stopped answering costs
            // a service its start, not its life (as `lookUp` does it).
            Bootstrap.applyTimeouts(raw, seconds: timeout)
            do throws(IPCError) {
                try IPC.send(request, on: raw)
                var reply = try IPC.receive(on: raw)
                reply.closeFDs()
                guard reply.bool("ok") == true else {
                    throw IPCError.system(SystemError("check in \(name): \(reply.string("error") ?? "refused")",
                                                      errno: EPERM))
                }
            } catch {
                close(raw)
                connection = -1
                throw error
            }
            let flags = fcntl(raw, F_GETFL, 0)
            if flags >= 0 { _ = fcntl(raw, F_SETFL, flags | O_NONBLOCK) }
        }

        init(name: String, fallback: IPC.Server) throws(IPCError) {
            self.name = name
            viaBootstrap = false
            try fallback.setNonBlocking(true)
            server = fallback
        }

        deinit { invalidate() }

        /// Give the name up.
        public func invalidate() {
            if connection >= 0 { close(connection); connection = -1 }
            server?.shutdownAndUnlink()
            server = nil
        }

        /// Ask to hold `name` too, on this connection. Only `bootstrapd`'s
        /// foreign-menu rule allows it (Bootstrapd.swift). The answer comes
        /// to `claimAnswered`, from `accept`; clients of the name arrive
        /// through `accept` with it as their `name`. It is held until
        /// `release`, or until this registration ends.
        public func claim(_ name: String) throws(IPCError) {
            try request("check-in", name)
        }

        /// Give up a name `claim` got. Nothing is answered.
        public func release(_ name: String) throws(IPCError) {
            try request("release", name)
        }

        private func request(_ method: String, _ name: String) throws(IPCError) {
            guard connection >= 0, server == nil else {
                throw .malformed("only a name held through bootstrapd can hold others")
            }
            guard Bootstrap.isValid(name) else { throw .malformed("not a service name: \(name)") }
            var m = Msg()
            m.set("method", method)
            m.set("name", name)
            try IPC.send(m, on: connection)
        }

        /// The next client, or nil if there is none waiting. Throws `.closed`
        /// when `bootstrapd` has gone, which takes the name with it.
        public func accept() throws(IPCError) -> Accepted? {
            if let server {
                let c: OwnedFD
                do { c = try server.accept() } catch {
                    if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return nil }
                    throw error
                }
                let creds: UnixSocket.PeerCredentials
                do { creds = try UnixSocket.peerCredentials(c.raw) } catch { throw .system(error) }
                return Accepted(fd: c.release(), credentials: creds, name: name)
            }
            guard connection >= 0 else { throw .closed }
            var m: Msg
            while true {
                do { m = try IPC.receive(on: connection) } catch {
                    if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return nil }
                    throw error
                }
                guard m.string("method") == "claimed" else { break }
                m.closeFDs()
                guard let claimed = m.string("name") else { throw .malformed("a claim answered with no name") }
                claimAnswered?(claimed, m.bool("ok") == true ? nil : (m.string("error") ?? "refused"))
            }
            guard m.string("method") == "connect", let fd = m.takeFD("connection"),
                  let uid = m.uint64("uid"), let gid = m.uint64("gid") else {
                m.closeFDs()
                throw .malformed("bootstrapd sent something other than a connection")
            }
            m.closeFDs()
            let pid = m.uint64("pid").map { Int32(truncatingIfNeeded: $0) }
            Bootstrap.applyTimeouts(fd, seconds: Bootstrap.requestTimeout)
            return Accepted(fd: fd, credentials: UnixSocket.PeerCredentials(uid: UInt32(truncatingIfNeeded: uid),
                                                                           gid: UInt32(truncatingIfNeeded: gid),
                                                                           pid: pid),
                            name: m.string("name") ?? name)
        }
    }

    // MARK: - Shared with bootstrapd

    /// A list of names as a `Msg` whose fields are "0", "1", … (MenuWire's
    /// list idiom), packed.
    public static func packNames(_ names: [String]) throws(IPCError) -> [UInt8] {
        var m = Msg()
        for (i, n) in names.enumerated() { m.set(String(i), n) }
        return try m.pack()
    }

    public static func unpackNames(_ bytes: [UInt8]?) throws(IPCError) -> [String] {
        guard let bytes else { return [] }
        let m = try Msg.unpack(bytes)
        var out: [String] = []
        var i = 0
        while let s = m.string(String(i)) { out.append(s); i += 1 }
        return out
    }

    /// Bound reads and writes on `fd`, so a silent or stuck peer costs a
    /// service at most `seconds`.
    public static func applyTimeouts(_ fd: Int32, seconds: Double) {
        var tv = timeval(tv_sec: Int(seconds), tv_usec: Int((seconds - Double(Int(seconds))) * 1_000_000))
        let len = socklen_t(MemoryLayout<timeval>.size)
        _ = unsafe setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, len)
        _ = unsafe setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, len)
    }
}

extension IPC {
    /// A connected pair of sockets, both close-on-exec; the caller owns both.
    public static func socketPair(transport: Transport = .seqpacket) throws(IPCError) -> (Int32, Int32) {
        var fds: [Int32] = [-1, -1]
        let rc = unsafe fds.withUnsafeMutableBufferPointer { unsafe socketpair(AF_UNIX, socketType(transport), 0, $0.baseAddress!) }
        guard rc == 0 else { throw .system(.last("socketpair")) }
        try? UnixSocket.disableSIGPIPE(fds[0])
        try? UnixSocket.disableSIGPIPE(fds[1])
        return (fds[0], fds[1])
    }
}
