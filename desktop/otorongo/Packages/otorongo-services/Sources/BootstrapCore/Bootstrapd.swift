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
// holds which name, and the connections held for a service on its way; no
// message is ever relayed. It starts no process: loginwindow does.
//
// Requests:
//   check-in  {name}         on a connection the service keeps; the name is
//                            released when that connection closes
//   look-up   {name}         → {ok, connection: fd}; the service gets
//                            {method: connect, name, uid, gid, pid, connection: fd}
//   list      {prefix}       → {ok, names}, the names held now
// On a connection that holds a name already (see "Foreign menus" below):
//   check-in  {name}         → {method: claimed, name, ok[, error]}
//   release   {name}         a name so claimed is given up; not answered
// From loginwindow, on the control connection only:
//   grant     {name, connection: fd}
//                            that connection may claim exactly `name`, a
//                            system name; loginwindow hands the other end to
//                            the process it starts for it
//   declare   {name}         `name` is started when asked for
//   withdraw  {name}         it won't be started (again)
// To loginwindow, on the same connection:
//   start     {name}         a declared name was looked up and nobody holds
//                            it or is about to
//
// **A service on its way** (PHASE4 S4.4): a name is expected while a granted
// connection for it is open, or from our `start` until the grant that
// answers it. A look-up of an expected name is answered at once, like any
// other: the client gets its end, and we keep the service's, which goes to
// the service when it checks in. What the client sends meanwhile waits in
// the socket, as messages to a Mach service not yet running wait in its
// port. If the service isn't coming after all (the grant closes unused, the
// name is withdrawn, or the wait runs out) we close our end, and the client
// reads the end of the connection.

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

    /// How long a connection is held for a service, and how many at once.
    /// A service's check-in socket must take all of one name's together.
    public static let holdSeconds = 10.0
    public static let maxHeldPerName = 32
    public static let maxHeld = 128
    /// How many connections it keeps at once (clients, and the connections
    /// granted to services): past that, one is closed as it is accepted.
    public static let maxClientConnections = 256
    /// How long it stops taking connections when it has no room for one.
    static let pauseSeconds = 0.1

    /// What an error of `accept` means for the loop that takes connections.
    enum AcceptDecision: Equatable { case done, skip, pause }

    static func acceptDecision(errno code: Int32) -> AcceptDecision {
        switch code {
        // One that went away before it was taken: the next.
        case ECONNABORTED, EPROTO: .skip
        // No room for it. The listener stays readable, so polling it again
        // would spin: leave it a while.
        case EMFILE, ENFILE, ENOBUFS, ENOMEM: .pause
        // Nothing more to take (EAGAIN), or the listener is gone.
        default: .done
        }
    }

    /// The service's end of a connection made before it checked in, and who
    /// asked for it.
    private struct Held {
        let service: Int32
        let client: UnixSocket.PeerCredentials
        let deadline: Double
    }

    private enum Introduction { case sent, busy, gone }

    private let listener: IPC.Server
    private let holdFor: Double
    private let maxClients: Int
    /// Until when (monotonic seconds) it takes no connection, out of room.
    private var acceptPausedUntil = 0.0
    /// Names loginwindow starts when asked.
    private var declared: Set<String> = []
    /// Declared names we have asked for, until the grant comes.
    private var asked: Set<String> = []
    private var held: [String: [Held]] = [:]
    private var control: Int32
    private var roles: [Int32: Role] = [:]
    private var names: [String: Int32] = [:]
    /// The foreign menu names each connection holds besides its own.
    private var foreign: [Int32: Set<String>] = [:]
    private let echo: Bool

    /// What happened, in order, for the tests and the log.
    public private(set) var journal: [String] = []

    /// Listen at `socketPath`. `control` is loginwindow's end of a socket
    /// pair, or nil when nobody may grant system names; when it closes,
    /// loginwindow is gone and so is the session, and `run` returns.
    public init(socketPath: String, control: Int32?, holdFor: Double = Bootstrapd.holdSeconds,
                maxClients: Int = Bootstrapd.maxClientConnections, echo: Bool = false) throws(IPCError) {
        self.holdFor = holdFor
        self.maxClients = max(1, maxClients)
        listener = try IPC.Server(path: socketPath, mode: 0o600)
        try listener.setNonBlocking(true)
        self.control = control ?? -1
        self.echo = echo
        if self.control >= 0 { setNonBlocking(self.control) }
    }

    deinit {
        for fd in roles.keys { close(fd) }
        for list in held.values { for h in list { close(h.service) } }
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
            // Not listened to while it has no room: it would be readable at
            // once, again and again.
            let paused = monotonic() < acceptPausedUntil
            var fds = [pollfd(fd: listener.fd, events: paused ? 0 : Int16(POLLIN), revents: 0)]
            if control >= 0 { fds.append(pollfd(fd: control, events: Int16(POLLIN), revents: 0)) }
            if stop >= 0 { fds.append(pollfd(fd: stop, events: Int16(POLLIN), revents: 0)) }
            let fixed = fds.count
            for fd in roles.keys { fds.append(pollfd(fd: fd, events: Int16(POLLIN), revents: 0)) }
            var wait = millisecondsToDeadline()
            if paused {
                let resume = Int32(max(1, (acceptPausedUntil - monotonic()) * 1000 + 1))
                wait = wait < 0 ? resume : min(wait, resume)
            }
            let n = unsafe fds.withUnsafeMutableBufferPointer { unsafe poll($0.baseAddress, nfds_t($0.count), wait) }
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
            expire()
        }
    }

    // MARK: - Connections

    private func acceptClients() {
        while true {
            let c: OwnedFD
            do { c = try UnixSocket.accept(listener.fd) } catch {
                switch Self.acceptDecision(errno: error.errno) {
                case .done: return                       // EAGAIN: no more
                case .skip: continue
                case .pause:
                    log("out of descriptors; not taking connections for \(Self.pauseSeconds) s")
                    acceptPausedUntil = monotonic() + Self.pauseSeconds
                    return
                }
            }
            // Over the limit: closed, as it falls out of scope, not kept.
            guard roles.count < maxClients else {
                log("too many connections; closed one")
                continue
            }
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
        let method = m.string("method") ?? ""
        guard let name = m.string("name"), Bootstrap.isValid(name), Bootstrap.owningPid(name) == nil else {
            log("control: ignored a malformed request")
            return
        }
        switch method {
        case "grant":
            guard let fd = m.takeFD("connection") else {
                log("control: ignored a grant with no connection")
                return
            }
            try? UnixSocket.disableSIGPIPE(fd)
            setNonBlocking(fd)
            roles[fd] = .granted(name)
            asked.remove(name)
            log("granted \(name)")
        case "declare":
            declared.insert(name)
            log("\(name) starts on demand")
        case "withdraw":
            declared.remove(name)
            asked.remove(name)
            log("withdrew \(name)")
            if !hasGrant(name) { abandon(name) }
        default:
            log("control: ignored an unknown request")
        }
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
        case "release": release(fd, m.string("name") ?? "")
        default:
            reply(fd, error: "unknown method")
        }
    }

    private func drop(_ fd: Int32) {
        let role = roles.removeValue(forKey: fd)
        close(fd)
        for name in foreign.removeValue(forKey: fd) ?? [] where names[name] == fd {
            names[name] = nil
            log("released \(name)")
        }
        switch role {
        case .registered(let name)? where names[name] == fd:
            names[name] = nil
            log("released \(name)")
        case .granted(let name)?:
            // Closed unused: that service isn't coming, unless another is.
            if names[name] == nil && !hasGrant(name) && !asked.contains(name) { abandon(name) }
        default:
            break
        }
    }

    private func hasGrant(_ name: String) -> Bool {
        roles.values.contains {
            if case .granted(name) = $0 { true } else { false }
        }
    }

    // MARK: - Held connections

    /// Close what is held for `name`: its clients read the end.
    private func abandon(_ name: String) {
        guard let list = held.removeValue(forKey: name) else { return }
        for h in list { close(h.service) }
        log("gave up on \(list.count) held for \(name)")
    }

    private func millisecondsToDeadline() -> Int32 {
        // Each name's list is in the order held, so its first is its next.
        guard let next = held.values.compactMap({ $0.first?.deadline }).min() else { return -1 }
        return Int32(max(0, min((next - monotonic()) * 1000 + 1, 60_000)))
    }

    private func expire() {
        guard !held.isEmpty else { return }
        let now = monotonic()
        for (name, list) in held {
            let late = list.prefix { $0.deadline <= now }.count
            guard late > 0 else { continue }
            for h in list.prefix(late) { close(h.service) }
            log("\(name) kept \(late) waiting too long")
            if late == list.count {
                held[name] = nil
                // So that a later look-up asks again.
                asked.remove(name)
            } else {
                held[name] = Array(list.dropFirst(late))
            }
        }
    }

    /// Give `service`, which holds a name, its end of a connection to
    /// `client`. The caller still owns `end`.
    private func introduce(_ end: Int32, _ client: UnixSocket.PeerCredentials, to service: Int32,
                           as name: String) -> Introduction {
        var connect = Msg()
        connect.set("method", "connect")
        connect.set("name", name)
        connect.set("uid", UInt64(client.uid))
        connect.set("gid", UInt64(client.gid))
        if let pid = client.pid { connect.set("pid", UInt64(UInt32(bitPattern: pid))) }
        connect.set("connection", fd: end)
        do {
            try IPC.send(connect, on: service)
        } catch {
            if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK || e.errno == ENOBUFS {
                return .busy
            }
            return .gone
        }
        return .sent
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
            return claim(fd, name, holder: held)
        case nil:
            return
        }
        if names[name] != nil { return refuse(fd, "\(name) is taken") }
        names[name] = fd
        roles[fd] = .registered(name)
        log("checked in \(name)")
        // The answer first: it is what the service reads next.
        reply(fd, ok: Msg())
        guard names[name] == fd, let waiting = held.removeValue(forKey: name) else { return }
        var gone = false
        for h in waiting {
            if !gone {
                switch introduce(h.service, h.client, to: fd, as: name) {
                case .sent: log("introduced \(h.client.pid.map(String.init) ?? "?") to \(name)")
                case .busy: log("\(name) had no room for a held connection")
                case .gone: gone = true
                }
            }
            close(h.service)
        }
        if gone { drop(fd) }
    }

    // MARK: - Foreign menus (PHASE4 S6.2)
    //
    // `dbus-bridge` serves each GTK window's menus as a MenuWire service
    // under `ForeignMenuWire.address`, which ends in the GTK application's
    // pid, not the bridge's: the per-process rule would refuse it. So the
    // connection holding the system name `ForeignMenuWire.serviceName` may
    // claim names of that shape too (`ForeignMenuWire.isAddress`), and no
    // others. No pid is compared: the trust is in the channel. A system name
    // is held only through the connection loginwindow granted for it, the
    // end of a socket pair it handed privately to the process it started for
    // that name, so a request on it comes from that process. (The pid can't
    // be learnt anyway: a socket pair's peer credentials are its maker's,
    // loginwindow's.) Such a name is the bridge's like its own: refused if
    // someone holds it, released by `release` or when the connection closes.
    // No application's own MenuWire name has that shape, so the bridge can't
    // take one; and a client claiming one meets the per-process rule.

    /// The most names the bridge may hold besides its own.
    static let maxForeignNames = 256

    /// Every other check-in on a connection that holds `holder`: answered
    /// `claimed`, never closed, so a refusal costs the holder nothing.
    private func claim(_ fd: Int32, _ name: String, holder: String) {
        var m = Msg()
        m.set("method", "claimed")
        m.set("name", name)
        func refuse(_ why: String) {
            log("refused \(holder): \(why)")
            m.set("ok", false)
            m.set("error", why)
        }
        if holder != ForeignMenuWire.serviceName {
            refuse("this connection already holds \(holder)")
        } else if !ForeignMenuWire.isAddress(name) {
            refuse("\(name) is not a foreign menu name")
        } else if let owner = names[name], owner != fd {
            refuse("\(name) is taken")
        } else if foreign[fd, default: []].count >= Self.maxForeignNames, foreign[fd]?.contains(name) != true {
            refuse("\(holder) holds too many names")
        } else {
            names[name] = fd
            foreign[fd, default: []].insert(name)
            m.set("ok", true)
            log("\(holder) checked in \(name)")
        }
        if (try? IPC.send(m, on: fd)) == nil { drop(fd) }
    }

    private func release(_ fd: Int32, _ name: String) {
        guard foreign[fd]?.remove(name) != nil, names[name] == fd else { return }
        names[name] = nil
        log("released \(name)")
    }

    private func lookUp(_ fd: Int32, _ name: String) {
        let service = names[name]
        let coming = service == nil && hasGrant(name)
        guard service != nil || coming || declared.contains(name) else {
            return reply(fd, error: "no service called \(name)")
        }
        if service == nil {
            guard held[name]?.count ?? 0 < Self.maxHeldPerName,
                  held.values.reduce(0, { $0 + $1.count }) < Self.maxHeld else {
                return reply(fd, error: "\(name) is not taking connections")
            }
        }
        // The client's credentials, from its own connection.
        guard let creds = try? UnixSocket.peerCredentials(fd) else { return reply(fd, error: "no credentials") }
        if service == nil && !coming && !asked.contains(name) {
            var start = Msg()
            start.set("method", "start")
            start.set("name", name)
            guard control >= 0, (try? IPC.send(start, on: control)) != nil else {
                return reply(fd, error: "\(name) can't be started")
            }
            asked.insert(name)
            log("asked for \(name)")
        }
        let pair: (Int32, Int32)
        do { pair = try IPC.socketPair() } catch { return reply(fd, error: "\(error)") }
        defer { close(pair.1) }
        var ok = Msg()
        ok.set("connection", fd: pair.1)
        guard let service else {
            // Held before the reply, which may find the client gone.
            held[name, default: []].append(Held(service: pair.0, client: creds, deadline: monotonic() + holdFor))
            return reply(fd, ok: ok)
        }
        defer { close(pair.0) }
        switch introduce(pair.0, creds, to: service, as: name) {
        case .sent:
            reply(fd, ok: ok)
            log("introduced \(creds.pid.map(String.init) ?? "?") to \(name)")
        case .busy:
            reply(fd, error: "\(name) is not taking connections")
        case .gone:
            drop(service)
            // We hadn't heard. If another is coming, or can be asked for,
            // this look-up is for that one.
            if hasGrant(name) || declared.contains(name) { return lookUp(fd, name) }
            reply(fd, error: "no service called \(name)")
        }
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

private func monotonic() -> Double {
    var t = timespec()
    unsafe clock_gettime(CLOCK_MONOTONIC, &t)
    return Double(t.tv_sec) + Double(t.tv_nsec) / 1e9
}

private func setNonBlocking(_ fd: Int32) {
    let flags = fcntl(fd, F_GETFL, 0)
    if flags >= 0 { _ = fcntl(fd, F_SETFL, flags | O_NONBLOCK) }
}
