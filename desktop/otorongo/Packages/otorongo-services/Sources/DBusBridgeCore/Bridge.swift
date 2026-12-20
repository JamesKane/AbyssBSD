// SPDX-License-Identifier: BSD-2-Clause
//
// `dbus-bridge`'s menus (PHASE4 S6.2): the WindowServer says, over
// ForeignMenuWire, which D-Bus connection a GTK window's menus are on and at
// which paths; the bridge reads them (WindowMenus) and publishes them as a
// MenuWire service under the window's address, where the menu bar finds
// them like any application's.
//
// The WindowServer may speak before the application's connection has said
// Hello: the window then waits, a few seconds at most, for that name. A
// window is served only from the connection of the process the WindowServer
// names: one application can't have the bridge read another's menus. Its
// services go when the WindowServer clears the window or the connection
// ends.

import DBusWire
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

/// Where the bridge's menus are published: `MenuServiceHost` for real, a
/// recorder in the tests.
@_spi(Otorongo)
public protocol MenuPublisher: AnyObject {
    /// Serve `provider` under `name`, holding it strongly is the caller's
    /// affair. False when it can't be.
    func publish(_ name: String, _ provider: MenuProvider) -> Bool
    func changed(_ name: String)
    func withdraw(_ name: String)
}

@_spi(Otorongo)
public final class DBusBridge {
    public let server: DBusServer
    private let publisher: MenuPublisher
    private var windows: [UInt64: ForeignWindowMenus] = [:]
    private var waiting: [UInt64: (properties: ForeignMenuWire.Properties, deadline: Double)] = [:]
    private var controls: [Int32] = []
    /// X11 windows the WindowServer named (XWayland, P6.0d), by its number for them.
    private var x11Windows: [UInt64: ForeignMenuWire.X11Window] = [:]
    /// The registrar Qt's `RegisterWindow` calls reach: the other half of an X11 pairing.
    public weak var registrar: AppMenuRegistrar? {
        didSet { registrar?.onChange = { [weak self] in self?.pairX11Windows() } }
    }

    /// How long a window waits for its application's connection.
    static let waitForConnection = 5.0
    static let maxWaiting = 64
    static let maxWindows = 512
    static let maxWindowsPerConnection = 64
    static let maxControls = 8
    /// The most messages read from one WindowServer connection in a turn.
    static let maxMessagesPerTurn = 64

    public var say: (String) -> Void = { _ in }
    /// The notification service and the banner's connection (S7.N), if served.
    public var notifications: NotificationHub?

    public init(server: DBusServer, publisher: MenuPublisher) {
        self.server = server
        self.publisher = publisher
        server.onGreeted = { [weak self] id in self?.greeted(id) }
        server.onClosed = { [weak self] id in self?.closed(id) }
        server.onSignal = { [weak self] id, m in self?.signal(id, m) }
        server.onLateReply = { [weak self] id in self?.heard(id) }
    }

    deinit {
        for fd in controls { close(fd) }
    }

    /// The windows served now.
    public var windowCount: Int { windows.count }

    // MARK: - The WindowServer

    /// A connection from the WindowServer, which the bridge now owns.
    public func adoptControl(_ fd: Int32) {
        let flags = fcntl(fd, F_GETFL, 0)
        guard controls.count < Self.maxControls, flags >= 0, fcntl(fd, F_SETFL, flags | O_NONBLOCK) >= 0 else {
            close(fd)
            return
        }
        controls.append(fd)
    }

    /// One ForeignMenuWire message.
    public func handle(_ m: Msg) {
        if let p = ForeignMenuWire.properties(m) {
            set(p)
        } else if let x = ForeignMenuWire.x11Window(m) {
            guard x11Windows[x.window] != nil || x11Windows.count < Self.maxWindows else {
                return say("too many X11 windows; window \(x.window)'s menus are not looked for")
            }
            x11Windows[x.window] = x
            say("x11: window \(x.window) is X window \(x.x11) of pid \(x.pid)")
            pairX11Windows()
        } else if let window = ForeignMenuWire.cleared(m) {
            x11Windows[window] = nil
            remove(window, end: true)
            waiting[window] = nil
        } else {
            say("a message from the WindowServer that makes no sense")
        }
    }

    private func readControl(_ fd: Int32) {
        for _ in 0..<Self.maxMessagesPerTurn {
            var m: Msg
            do { m = try IPC.receive(on: fd) } catch {
                if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return }
                controls.removeAll { $0 == fd }
                close(fd)
                return
            }
            m.closeFDs()
            // The banner says hello on the same service the WindowServer's
            // connections arrive at; its connection is the hub's from then on.
            if NotificationWire.isHello(m) {
                controls.removeAll { $0 == fd }
                notifications?.adopt(fd) ?? { close(fd) }()
                return
            }
            handle(m)
        }
    }

    private func set(_ p: ForeignMenuWire.Properties) {
        if let have = windows[p.window] {
            if have.properties == p { return }
            remove(p.window, end: true)
        }
        waiting[p.window] = nil
        guard let id = server.connection(named: Array(p.uniqueName.utf8)) else {
            guard waiting.count < Self.maxWaiting else { return say("too many windows waiting for their connections") }
            waiting[p.window] = (p, server.now() + Self.waitForConnection)
            return
        }
        // The window must be the connection's own process's.
        if let pid = server.credentials(of: id)?.pid, pid != p.pid {
            return say("window \(p.window) of process \(p.pid) named the connection of process \(pid); refused")
        }
        guard windows.count < Self.maxWindows,
              windows.values.filter({ $0.connection == id }).count < Self.maxWindowsPerConnection else {
            return say("too many windows; window \(p.window)'s menus are not served")
        }
        let w: ForeignWindowMenus
        switch p.kind {
        case .gtk: w = WindowMenus(properties: p, connection: id, server: server)
        case .dbusmenu: w = DbusMenuWindow(properties: p, connection: id, server: server)
        }
        guard publisher.publish(p.address, w) else { return say("can't serve \(p.address)") }
        windows[p.window] = w
        let name = p.address
        w.onChange = { [weak self] in self?.publisher.changed(name) }
        w.start()
    }

    // MARK: - Qt on X11

    /// Pair X11 windows with Qt's registrations (`com.canonical.AppMenu.Registrar`,
    /// which names a window by its X11 id and says nothing of any surface).
    /// The pairing is made only when the connection that registered is the
    /// process the window claims to be: an X window id is known to every
    /// X client, so a registration is never believed by its id alone, and the
    /// window's pid is the client's own claim, so it is never believed
    /// alone either. Run again whenever either half changes; a window whose
    /// partner has gone loses the menus it was given.
    func pairX11Windows() {
        for (window, x) in x11Windows.sorted(by: { $0.key < $1.key }) {
            var wanted: ForeignMenuWire.Properties?
            for r in registrar?.registrations ?? [] where r.windowID == x.x11 {
                guard server.credentials(of: r.connection)?.pid == x.pid,
                      let name = server.uniqueName(of: r.connection) else {
                    say("x11: window \(window): the registration of X window \(r.windowID) is by pid \(server.credentials(of: r.connection)?.pid ?? -1), the window's is \(x.pid)")
                    continue
                }
                let p = ForeignMenuWire.Properties(window: window, pid: x.pid, appID: x.appID,
                                                   uniqueName: String(decoding: name, as: UTF8.self),
                                                   menuBarPath: String(decoding: r.path, as: UTF8.self), kind: .dbusmenu)
                if ForeignMenuWire.message(set: p) != nil { wanted = p; break }
            }
            if let wanted {
                if windows[window]?.properties != wanted { set(wanted) }
            } else if windows[window]?.properties.kind == .dbusmenu {
                remove(window, end: true)
            }
        }
    }

    private func remove(_ window: UInt64, end: Bool) {
        guard let w = windows.removeValue(forKey: window) else { return }
        if end { w.end() }
        publisher.withdraw(w.properties.address)
    }

    // MARK: - The applications

    private func greeted(_ id: ConnectionID) {
        guard let name = server.uniqueName(of: id) else { return }
        for (window, entry) in waiting.sorted(by: { $0.key < $1.key }) where Array(entry.properties.uniqueName.utf8) == name {
            waiting[window] = nil
            set(entry.properties)
        }
    }

    private func closed(_ id: ConnectionID) {
        for (window, w) in windows where w.connection == id { remove(window, end: false) }
        // The registrar forgets the connection's windows by its own `closed`.
    }

    private func heard(_ id: ConnectionID) {
        for window in windows.keys.sorted() {
            guard let w = windows[window], w.connection == id else { continue }
            w.heard()
        }
    }

    private func signal(_ id: ConnectionID, _ m: Message) {
        for window in windows.keys.sorted() {
            guard let w = windows[window], w.connection == id else { continue }
            w.signal(m)
        }
    }

    // MARK: - The loop

    public var watched: [pollfd] {
        server.watched + controls.map { pollfd(fd: $0, events: Int16(POLLIN), revents: 0) } + (notifications?.watched ?? [])
    }

    public var nextDeadline: Double? {
        ([server.nextDeadline, notifications?.nextDeadline].compactMap { $0 } + waiting.values.map(\.deadline)).min()
    }

    public func ready(_ fd: Int32, _ revents: Int16) {
        if controls.contains(fd) {
            readControl(fd)
        } else if notifications?.owns(fd) == true {
            notifications?.ready(fd)
        } else {
            server.ready(fd, revents)
        }
    }

    /// Time has passed: calls and waits that are over are ended.
    public func expire() {
        server.expire()
        notifications?.expire()
        let t = server.now()
        for (window, entry) in waiting where entry.deadline <= t {
            waiting[window] = nil
            say("window \(window)'s connection \(entry.properties.uniqueName) never came")
        }
    }

    /// One pass of a loop that has only the bridge to watch, besides
    /// `extra`: wait at most `waitingAtMost` milliseconds (-1: until there
    /// is something to do) and serve what there is. Returns the `extra`
    /// descriptors that are ready, for the caller to serve.
    @discardableResult
    public func turn(extra: [pollfd] = [], waitingAtMost ms: Int32 = -1, wakeAt: Double? = nil) -> [pollfd] {
        var fds = extra + watched
        var wait = ms
        if let deadline = [nextDeadline, wakeAt].compactMap({ $0 }).min() {
            let until = Int32(max(0, min((deadline - server.now()) * 1000 + 1, 60_000)))
            wait = wait < 0 ? until : min(wait, until)
        }
        let n = unsafe poll(&fds, nfds_t(fds.count), wait)
        var ready: [pollfd] = []
        if n > 0 {
            for (i, p) in fds.enumerated() where p.revents != 0 {
                if i < extra.count { ready.append(p) } else { self.ready(p.fd, p.revents) }
            }
        }
        expire()
        return ready
    }

    /// The bridge is stopping: let every application go.
    public func shutdown() {
        for window in windows.keys.sorted() { remove(window, end: true) }
        notifications?.shutdown()
        server.shutdown()
    }
}

/// The real publisher: MenuServices whose names are held through
/// `bootstrapd` on the bridge's own registration (Bootstrapd.swift, "Foreign
/// menus"), or, with no `bootstrapd`, each on its own socket in the runtime
/// directory. The registration's own name, `ForeignMenuWire.serviceName`,
/// is where the WindowServer's connections arrive.
@_spi(Otorongo)
public final class MenuServiceHost: MenuPublisher {
    private let registration: Bootstrap.Registration
    private var services: [String: MenuService] = [:]
    private var fallbacks: [String: Bootstrap.Registration] = [:]
    /// A connection to `ForeignMenuWire.serviceName`, from someone of ours.
    public var onControl: (Int32) -> Void = { close($0) }
    public var say: (String) -> Void = { _ in }
    /// `bootstrapd` has gone, and the names with it.
    public private(set) var gone = false

    public init(registration: Bootstrap.Registration) {
        self.registration = registration
        registration.claimAnswered = { [weak self] name, why in
            if let why { self?.say("can't hold \(name): \(why)") }
        }
    }

    public func publish(_ name: String, _ provider: MenuProvider) -> Bool {
        guard services[name] == nil else { return false }
        do throws(IPCError) {
            if registration.viaBootstrap {
                try registration.claim(name)
            } else {
                fallbacks[name] = try Bootstrap.checkIn(name)
            }
        } catch {
            say("can't serve \(name): \(error)")
            return false
        }
        services[name] = MenuService(hosting: name, provider: provider)
        return true
    }

    public func changed(_ name: String) { services[name]?.changed() }

    /// Give every name up, the bridge's own too.
    public func shutdown() {
        for name in services.keys.sorted() { withdraw(name) }
        registration.invalidate()
    }

    public func withdraw(_ name: String) {
        guard services.removeValue(forKey: name) != nil else { return }
        if registration.viaBootstrap {
            try? registration.release(name)
        } else {
            fallbacks.removeValue(forKey: name)?.invalidate()
        }
    }

    public var watched: [pollfd] {
        var fds = [registration.fd] + fallbacks.keys.sorted().compactMap { fallbacks[$0]?.fd }
        for name in services.keys.sorted() { fds += services[name]!.waitingConnections.map(\.fd) }
        return fds.filter { $0 >= 0 }.map { pollfd(fd: $0, events: Int16(POLLIN), revents: 0) }
    }

    public func ready(_ fd: Int32) {
        if fd == registration.fd {
            accept(registration)
        } else if let name = fallbacks.first(where: { $0.value.fd == fd })?.key, let r = fallbacks[name] {
            accept(r)
        } else if let s = services.values.first(where: { $0.waitingConnections.contains { $0.fd == fd } }) {
            s.serviceReadable()
        }
    }

    private func accept(_ r: Bootstrap.Registration) {
        while true {
            let a: Bootstrap.Accepted
            do throws(IPCError) {
                guard let next = try r.accept() else { return }
                a = next
            } catch {
                if r === registration {
                    say("bootstrapd has gone: \(error)")
                    gone = true
                }
                return
            }
            guard a.credentials.uid == geteuid() else { close(a.fd); continue }
            if a.name == ForeignMenuWire.serviceName {
                onControl(a.fd)
            } else if let s = services[a.name] {
                s.serve(connection: a.fd)
            } else {
                close(a.fd)
            }
        }
    }
}
