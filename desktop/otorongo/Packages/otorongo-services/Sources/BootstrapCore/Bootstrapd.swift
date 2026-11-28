// SPDX-License-Identifier: BSD-2-Clause
//
// bootstrapd: the session's name service (PHASE3 P3.7, SERVICES-IPC-BUNDLES
// §2). New for Otorongo. The client side, and the protocol's description,
// are OtoIPC's Bootstrap.swift.
//
// One poll(2) loop over: the listening socket (mode 0600, in the runtime
// directory), the control connection from `loginwindow`, and every
// connection. Every connection is non-blocking, so no client, granted
// service or registered service can stall the loop. The only state is who
// holds which name; no message is ever relayed.
//
// Requests:
//   check-in  {name}         on a connection the service keeps; the name is
//                            released when that connection closes
//   look-up   {name}         → {ok, connection: fd}; the service gets
//                            {method: connect, uid, gid, pid, connection: fd}
//   list      {prefix}       → {ok, names}
// From loginwindow, on the control connection only:
//   grant     {name, connection: fd}
//                            that connection may claim exactly `name`, a
//                            system name; loginwindow hands the other end to
//                            the process it starts for it

@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public final class Bootstrapd {
    private enum Role {
        /// Connected to the public socket: may look up, list, and claim a
        /// per-process name for its own pid.
        case client(UnixSocket.PeerCredentials)
        /// Handed over by loginwindow: may claim exactly this system name.
        case granted(String)
        /// Holds this name.
        case registered(String)
    }

    private let listener: IPC.Server
    private var control: Int32
    private var roles: [Int32: Role] = [:]
    private var names: [String: Int32] = [:]
    private let echo: Bool

    /// What happened, in order, for the tests and the log.
    public private(set) var journal: [String] = []

    /// Listen at `socketPath`. `control` is loginwindow's end of a socket
    /// pair, or nil when nobody may grant system names; when it closes,
    /// loginwindow is gone and so is the session, and `run` returns.
    public init(socketPath: String, control: Int32?, echo: Bool = false) throws(IPCError) {
        listener = try IPC.Server(path: socketPath, mode: 0o600)
        try listener.setNonBlocking(true)
        self.control = control ?? -1
        self.echo = echo
        if self.control >= 0 { setNonBlocking(self.control) }
    }

    deinit {
        for fd in roles.keys { close(fd) }
        if control >= 0 { close(control) }
        listener.shutdownAndUnlink()
    }

    /// The names held now.
    public var registeredNames: [String] { names.keys.sorted() }

    /// Serve until `stop` is readable (a signal pipe), or loginwindow's
    /// control connection closes.
    public func run(stop: Int32 = -1) {
        var hadControl = control >= 0
        while true {
            if hadControl && control < 0 { log("loginwindow has gone; exiting"); return }
            hadControl = control >= 0
            var fds = [pollfd(fd: listener.fd, events: Int16(POLLIN), revents: 0)]
            if control >= 0 { fds.append(pollfd(fd: control, events: Int16(POLLIN), revents: 0)) }
            if stop >= 0 { fds.append(pollfd(fd: stop, events: Int16(POLLIN), revents: 0)) }
            let fixed = fds.count
            for fd in roles.keys { fds.append(pollfd(fd: fd, events: Int16(POLLIN), revents: 0)) }
            let n = unsafe fds.withUnsafeMutableBufferPointer { unsafe poll($0.baseAddress, nfds_t($0.count), -1) }
            if n < 0 {
                if errno == EINTR { continue }
                log("poll: \(SystemError.text(errno))")
                return
            }
            for (i, p) in fds.enumerated() where p.revents != 0 {
                if i == 0 { acceptClients(); continue }
                if p.fd == stop { log("stopping"); return }
                if p.fd == control && i < fixed { serveControl(); continue }
                if roles[p.fd] != nil { serve(p.fd) }
            }
        }
    }

    // MARK: - Connections

    private func acceptClients() {
        while true {
            let c: OwnedFD
            do { c = try UnixSocket.accept(listener.fd) } catch { return }   // EAGAIN: no more
            guard let creds = try? UnixSocket.peerCredentials(c.raw) else { continue }
            try? UnixSocket.disableSIGPIPE(c.raw)
            let fd = c.release()
            setNonBlocking(fd)
            roles[fd] = .client(creds)
        }
    }

    private func serveControl() {
        var m: Msg
        do { m = try IPC.receive(on: control) } catch {
            if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return }
            close(control)
            control = -1
            return
        }
        defer { m.closeFDs() }
        guard m.string("method") == "grant", let name = m.string("name"), Bootstrap.isValid(name),
              Bootstrap.owningPid(name) == nil, let fd = m.takeFD("connection") else {
            log("control: ignored a malformed grant")
            return
        }
        try? UnixSocket.disableSIGPIPE(fd)
        setNonBlocking(fd)
        roles[fd] = .granted(name)
        log("granted \(name)")
    }

    private func serve(_ fd: Int32) {
        var m: Msg
        do { m = try IPC.receive(on: fd) } catch {
            if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return }
            drop(fd)
            return
        }
        m.closeFDs()   // no request carries a descriptor to bootstrapd
        switch m.string("method") ?? "" {
        case "check-in": checkIn(fd, m.string("name") ?? "")
        case "look-up": lookUp(fd, m.string("name") ?? "")
        case "list": list(fd, prefix: m.string("prefix") ?? "")
        default:
            reply(fd, error: "unknown method")
        }
    }

    private func drop(_ fd: Int32) {
        if case .registered(let name)? = roles[fd], names[name] == fd {
            names[name] = nil
            log("released \(name)")
        }
        roles[fd] = nil
        close(fd)
    }

    // MARK: - Requests

    private func checkIn(_ fd: Int32, _ name: String) {
        guard Bootstrap.isValid(name) else { return refuse(fd, "not a service name: \(name)") }
        switch roles[fd] {
        case .client(let creds)?:
            guard let owner = Bootstrap.owningPid(name) else {
                return refuse(fd, "\(name) is a system name: only a process loginwindow started for it may claim it")
            }
            guard let pid = creds.pid, pid == owner, creds.uid == geteuid() else {
                return refuse(fd, "\(name) belongs to process \(owner)")
            }
        case .granted(let granted)?:
            guard name == granted else { return refuse(fd, "this connection was granted \(granted), not \(name)") }
        case .registered(let held)?:
            return reply(fd, error: "this connection already holds \(held)")
        case nil:
            return
        }
        if names[name] != nil { return refuse(fd, "\(name) is taken") }
        names[name] = fd
        roles[fd] = .registered(name)
        log("checked in \(name)")
        reply(fd, ok: Msg())
    }

    private func lookUp(_ fd: Int32, _ name: String) {
        guard let service = names[name] else { return reply(fd, error: "no service called \(name)") }
        // The client's credentials, from its own connection.
        guard let creds = try? UnixSocket.peerCredentials(fd) else { return reply(fd, error: "no credentials") }
        let pair: (Int32, Int32)
        do { pair = try IPC.socketPair() } catch { return reply(fd, error: "\(error)") }
        defer { close(pair.0); close(pair.1) }
        var connect = Msg()
        connect.set("method", "connect")
        connect.set("uid", UInt64(creds.uid))
        connect.set("gid", UInt64(creds.gid))
        if let pid = creds.pid { connect.set("pid", UInt64(UInt32(bitPattern: pid))) }
        connect.set("connection", fd: pair.0)
        do {
            try IPC.send(connect, on: service)
        } catch {
            if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK || e.errno == ENOBUFS {
                return reply(fd, error: "\(name) is not taking connections")
            }
            drop(service)
            return reply(fd, error: "no service called \(name)")
        }
        var ok = Msg()
        ok.set("connection", fd: pair.1)
        reply(fd, ok: ok)
        log("introduced \(creds.pid.map(String.init) ?? "?") to \(name)")
    }

    private func list(_ fd: Int32, prefix: String) {
        let pre = Array(prefix.utf8)
        let found = names.keys.filter { Array($0.utf8).starts(with: pre) }.sorted()
        var m = Msg()
        guard let packed = try? Bootstrap.packNames(found) else { return reply(fd, error: "too many names") }
        m.set("names", bytes: packed)
        reply(fd, ok: m)
    }

    // MARK: - Replies

    private func reply(_ fd: Int32, ok body: Msg) {
        var m = body
        m.set("ok", true)
        if (try? IPC.send(m, on: fd)) == nil { drop(fd) }
    }

    private func reply(_ fd: Int32, error why: String) {
        var m = Msg()
        m.set("ok", false)
        m.set("error", why)
        if (try? IPC.send(m, on: fd)) == nil { drop(fd) }
    }

    /// A refused claim: say why, then close, so a refused connection can't
    /// try name after name.
    private func refuse(_ fd: Int32, _ why: String) {
        log("refused: \(why)")
        reply(fd, error: why)
        if roles[fd] != nil { drop(fd) }
    }

    private func log(_ s: String) {
        journal.append(s)
        guard echo else { return }
        let b = Array("bootstrapd: \(s)\n".utf8)
        _ = unsafe b.withUnsafeBufferPointer { unsafe write(2, $0.baseAddress, $0.count) }
    }
}

private func setNonBlocking(_ fd: Int32) {
    let flags = fcntl(fd, F_GETFL, 0)
    if flags >= 0 { _ = fcntl(fd, F_SETFL, flags | O_NONBLOCK) }
}
