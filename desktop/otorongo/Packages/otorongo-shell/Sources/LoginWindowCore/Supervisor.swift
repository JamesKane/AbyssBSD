// SPDX-License-Identifier: BSD-2-Clause
//
// loginwindow's session leader: start bootstrapd, then the WindowServer,
// then the shell processes and services, then the login items; keep the shell
// running; start the services that wait to be looked up when bootstrapd asks
// (PHASE4 S4.4); end the session in order (PHASE2 P2.14,
// WINDOWSERVER-AND-SHELL §7.4). From ADE's `anchor`
// (e329b0c2^, Supervisor.swift), relicensed BSD-2-Clause by the owner, and
// rebuilt on OtoPlatform and OtoIPC. Dropped from ADE: the bus, the portal,
// jails, the lock screen and the Setup Assistant.
//
// Every child is a descriptor that becomes readable when it exits (pdfork on
// FreeBSD, a pidfd on Linux), so supervision is one poll(2) loop that also
// holds the signal pipe and the control socket. Nothing polls pids or sleeps.

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC

@_spi(Otorongo)
public final class Supervisor {
    /// A component and its live state.
    private final class Running {
        let spec: ComponentSpec
        var child: Spawn.Child?
        var descriptor: Int32 = -1
        var startedAt = 0.0
        var failures = 0
        var starts = 0
        /// Given up on: not running, and not started again this session.
        var isDisabled = false
        /// On demand, and asked for while the last one was still going.
        var isWanted = false
        init(_ spec: ComponentSpec) { self.spec = spec }
        var isUp: Bool { descriptor >= 0 }
    }

    /// Why a component could not be started.
    private enum StartFailure: Error {
        case windowServerGone
        case failed(String)
    }

    private let bootstrapdArgv: [String]?
    private let windowServerArgv: [String]
    private let windowServerEnvironment: [String: String]
    private var layout: SessionLayout
    private let components: [Running]
    private let loginItems: [String]
    private let greeter: [String]?
    private let policy: RestartPolicy
    private let readinessTimeout: Double
    private let controlPath: String?
    private let handleSignals: Bool
    private let echo: Bool
    /// Asked when someone requests a Force Quit (⌥⌘-Esc reaches loginwindow
    /// through the WindowServer from P2.8): the app's id; true if it was
    /// found. Until the Force Quit window exists, nil refuses every request.
    public var onForceQuit: ((String) -> Bool)?

    private var bootstrapd: Spawn.Child?
    private var bootstrapdFD: Int32 = -1
    /// Our end of bootstrapd's control connection: where grants go.
    private var bootstrapControl: Int32 = -1
    private var windowServer: Spawn.Child?
    private var windowServerFD: Int32 = -1
    private var control: IPC.Server?
    private var signalFD: Int32 = -1
    private var stopping = false
    private var exitCode: Int32 = 0
    /// How it ended, once `run` has returned, and how long the session was up.
    public private(set) var ending = SessionEnding.failed
    public private(set) var upFor = 0.0

    /// Every decision, in order, so tests can assert on them.
    public private(set) var journal: [String] = []

    /// - Parameters:
    ///   - bootstrapd: its full command line (`SessionLayout.bootstrapdArguments`),
    ///     or nil to run without a name service (services then fall back to
    ///     sockets in the runtime directory). Started first; stopped last.
    ///   - windowServer: its full command line (`SessionLayout.windowServerArguments`).
    ///   - windowServerEnvironment: over loginwindow's own. The WindowServer
    ///     keeps loginwindow's `WAYLAND_DISPLAY`, if any: that is how it runs
    ///     nested in a development session.
    ///   - components: shell processes and services, started in this order
    ///     and stopped in the reverse one.
    ///   - loginItems: executables started once, after the shell.
    ///   - controlPath: where to serve `status`, `logout`, `restart`, `shutdown` and `force-quit`,
    ///     or nil for none.
    ///   - handleSignals: SIGTERM, SIGINT and SIGHUP end the session. Off in
    ///     tests, since the signal pipe is the whole process's.
    public init(bootstrapd: [String]? = nil, windowServer: [String], windowServerEnvironment: [String: String] = [:],
                layout: SessionLayout, components: [ComponentSpec], loginItems: [String] = [], greeter: [String]? = nil,
                policy: RestartPolicy = RestartPolicy(), readinessTimeout: Double = 10,
                controlPath: String? = nil, handleSignals: Bool = true, echo: Bool = true) {
        bootstrapdArgv = bootstrapd
        windowServerArgv = windowServer
        self.windowServerEnvironment = windowServerEnvironment
        self.layout = layout
        self.components = components.map(Running.init)
        self.loginItems = loginItems
        self.greeter = greeter
        self.policy = policy
        self.readinessTimeout = readinessTimeout
        self.controlPath = controlPath
        self.handleSignals = handleSignals
        self.echo = echo
    }

    // MARK: - Journal

    private func log(_ msg: String) {
        journal.append(msg)
        guard echo else { return }
        let b = Array("loginwindow: \(msg)\n".utf8)
        _ = unsafe b.withUnsafeBufferPointer { unsafe write(2, $0.baseAddress, $0.count) }
    }

    // MARK: - Running the session

    /// Bring the session up, supervise it, and end it. Returns the exit code.
    public func run() -> Int32 {
        if let why = bringUp() {
            log("could not start the session: \(why)")
            exitCode = 1
        } else {
            let since = monotonicSeconds()
            loop()
            upFor = monotonicSeconds() - since
        }
        teardown()
        // One that came while the session was being ended is not lost.
        if signalFD >= 0 {
            var p = pollfd(fd: signalFD, events: Int16(POLLIN), revents: 0)
            if unsafe poll(&p, 1, 0) > 0 { ending = .stopped }
        }
        return exitCode
    }

    /// Nil, or why the session could not start.
    private func bringUp() -> String? {
        if let argv = bootstrapdArgv, let why = startBootstrapd(argv) { return why }
        // Before anything runs that could look one up.
        for r in components where r.spec.onDemand { declare(r) }
        do {
            let ws = try Spawn.supervised(windowServerArgv, environment: windowServerEnvironment)
            windowServerFD = ws.descriptor
            windowServer = consume ws
        } catch {
            return "WindowServer: \(error)"
        }
        log("WindowServer started (\(windowServerArgv.first ?? "?"))")
        switch waitForWindowServer() {
        case .ready:
            log("WindowServer is accepting connections")
            // Published only when it was asked to run XWayland; from here on every
            // process the session starts is told where X is.
            if let d = SessionLayout.readDisplay(atPath: layout.xDisplayFile) {
                layout.display = d
                log("XWayland is on: DISPLAY=\(d)")
            }
        case .gone: return "the WindowServer exited before it accepted a connection"
        case .timedOut: return "the WindowServer did not accept a connection within \(readinessTimeout) s"
        }
        if let argv = greeter, let why = runGreeter(argv) { return why }
        for r in components where !r.spec.onDemand && !r.spec.onRequest {
            do throws(StartFailure) {
                try start(r)
            } catch {
                switch error {
                case .windowServerGone: return "the WindowServer exited while \(r.spec.name) was starting"
                case .failed(let why): disable(r, why)
                }
            }
        }
        for path in loginItems {
            do {
                try Spawn.detached([path], environment: layout.sessionEnvironment)
                log("login item \(path) opened")
            } catch {
                log("login item \(path) could not open: \(error)")
            }
        }
        if let p = controlPath {
            do {
                let server = try IPC.Server(path: p, mode: 0o600)
                try server.setNonBlocking(true)
                control = server
            } catch {
                log("no control service at \(p) (\(error)); the session runs without it")
            }
        }
        if handleSignals {
            signalFD = (try? Platform.signalPipe([SIGTERM, SIGINT, SIGHUP])) ?? -1
        }
        let eager = components.filter { !$0.spec.onDemand && !$0.spec.onRequest }
        log("session is up (\(eager.filter(\.isUp).count) of \(eager.count) component(s) running)")
        return nil
    }

    /// The login window (PHASE6 S3): run to its answer before any shell component starts. Nil to go on with the
    /// session; otherwise why not. This loginwindow runs as the person whose session it is, so the greeter
    /// is a lock on the front door and cannot become someone else: that takes a root loginwindow that sets
    /// the user and group IDs before it starts the session (recorded in PHASE6 §10).
    private func runGreeter(_ argv: [String]) -> String? {
        log("greeter started (\(argv.first ?? "?"))")
        let r = Spawn.run(argv, stderr: .inherit, environment: layout.sessionEnvironment)
        guard let answer = GreeterAnswer.parse(r.stdout) else { return "the greeter gave no answer (exit \(r.code))" }
        switch answer {
        case .session(let name):
            let mine = Platform.userName(UInt32(getuid()))
            guard name == mine else { return "\(name) logged in, but this loginwindow can only start \(mine)'s session" }
            log("\(name) logged in")
            return nil
        case .restart:
            ending = .restart
            return "restart requested"
        case .shutDown:
            ending = .shutDown
            return "shut down requested"
        }
    }

    /// bootstrapd first, with its end of a control connection as descriptor
    /// 3; ready when its socket accepts a connection.
    private func startBootstrapd(_ argv: [String]) -> String? {
        let pair: (Int32, Int32)
        do { pair = try IPC.socketPair() } catch { return "bootstrapd: \(error)" }
        defer { close(pair.1) }
        do {
            let b = try Spawn.supervised(argv, environment: layout.sessionEnvironment, passing: [pair.1])
            bootstrapdFD = b.descriptor
            bootstrapd = consume b
        } catch {
            close(pair.0)
            return "bootstrapd: \(error)"
        }
        bootstrapControl = pair.0
        log("bootstrapd started (\(argv.first ?? "?"))")
        let deadline = monotonicSeconds() + readinessTimeout
        while !socketAccepts(layout.bootstrapSocket, transport: .seqpacket) {
            var p = pollfd(fd: bootstrapdFD, events: Spawn.Child.exitEvents, revents: 0)
            if unsafe poll(&p, 1, 5) > 0 { return "bootstrapd exited before it accepted a connection" }
            if monotonicSeconds() >= deadline { return "bootstrapd did not accept a connection within \(readinessTimeout) s" }
        }
        log("bootstrapd is accepting connections")
        return nil
    }

    /// A connection bootstrapd will let claim `name`: one end goes to
    /// bootstrapd with the grant, the other is returned for the service.
    private func grant(_ name: String) throws(StartFailure) -> OwnedFD {
        guard bootstrapControl >= 0 else { throw .failed("\(name): there is no bootstrapd to grant it") }
        let pair: (Int32, Int32)
        do { pair = try IPC.socketPair() } catch { throw .failed("\(name): \(error)") }
        defer { close(pair.0) }
        var m = Msg()
        m.set("method", "grant")
        m.set("name", name)
        m.set("connection", fd: pair.0)
        do { try IPC.send(m, on: bootstrapControl) } catch {
            close(pair.1)
            throw .failed("\(name): bootstrapd took no grant: \(error)")
        }
        return OwnedFD(pair.1)
    }

    // MARK: On demand

    /// Tell bootstrapd something about `name`. Nil when it took it.
    private func tellBootstrapd(_ method: String, _ name: String) -> String? {
        guard bootstrapControl >= 0 else { return "there is no bootstrapd" }
        var m = Msg()
        m.set("method", method)
        m.set("name", name)
        do { try IPC.send(m, on: bootstrapControl) } catch { return "bootstrapd took no \(method): \(error)" }
        return nil
    }

    private func declare(_ r: Running) {
        guard let name = r.spec.serviceName else { return }
        if let why = tellBootstrapd("declare", name) {
            disable(r, "\(name): \(why)")
        } else {
            log("\(r.spec.name) starts when \(name) is looked up")
        }
    }

    /// bootstrapd asks for a service, or has closed its end.
    private func serveBootstrapd() {
        var m: Msg
        do { m = try IPC.receive(on: bootstrapControl) } catch {
            // Its exit ends the session; until then don't spin on this.
            close(bootstrapControl)
            bootstrapControl = -1
            return
        }
        defer { m.closeFDs() }
        // Only what the session was told to start this way.
        guard m.string("method") == "start", let name = m.string("name"),
              let r = components.first(where: { $0.spec.onDemand && $0.spec.serviceName == name }) else {
            log("bootstrapd asked for something it may not")
            return
        }
        if r.isDisabled {
            _ = tellBootstrapd("withdraw", name)
        } else if r.isUp {
            // The last one has given its name up and hasn't gone yet.
            r.isWanted = true
        } else {
            startOnDemand(r)
        }
    }

    private func startOnDemand(_ r: Running) {
        r.isWanted = false
        do throws(StartFailure) {
            try start(r)
        } catch {
            switch error {
            case .windowServerGone: windowServerEnded()
            case .failed(let why): disable(r, why)
            }
        }
    }

    private enum Readiness { case ready, gone, timedOut }

    /// Wait until both of the WindowServer's sockets accept a connection.
    /// Between tries it waits on the WindowServer's own exit descriptor, so
    /// a WindowServer that dies is noticed at once rather than at the
    /// deadline.
    private func waitForWindowServer() -> Readiness {
        let deadline = monotonicSeconds() + readinessTimeout
        while true {
            if socketAccepts(layout.waylandSocket) && socketAccepts(layout.privilegedSocket) { return .ready }
            if windowServerExited(waitingMilliseconds: 5) { return .gone }
            if monotonicSeconds() >= deadline { return .timedOut }
        }
    }

    /// Whether the WindowServer has exited, waiting up to `ms` for it.
    private func windowServerExited(waitingMilliseconds ms: Int32 = 0) -> Bool {
        guard windowServerFD >= 0 else { return true }
        var p = pollfd(fd: windowServerFD, events: Spawn.Child.exitEvents, revents: 0)
        let n = unsafe poll(&p, 1, ms)
        return n > 0
    }

    private func start(_ r: Running) throws(StartFailure) {
        // The privileged connection is 3 and a grant follows it
        // (ComponentSpec.grantDescriptor). Both close here when this returns:
        // the child has its own copies.
        var display: OwnedFD?
        var granted: OwnedFD?
        if r.spec.privileged {
            // Its own connection to the privileged socket, as descriptor 3.
            // The listener is gone or full only when the WindowServer is on
            // its way out; wait for that rather than fail on a race.
            switch waitForWindowServer() {
            case .ready: break
            case .gone: throw .windowServerGone
            case .timedOut: throw .failed("\(r.spec.name): the privileged socket stopped accepting connections")
            }
            do {
                display = try IPC.connect(path: layout.privilegedSocket, transport: .stream)
            } catch {
                if windowServerExited() { throw .windowServerGone }
                throw .failed("\(r.spec.name): no connection to the privileged socket: \(error)")
            }
        }
        // The grant is made last, so a failure above leaves none behind.
        if let name = r.spec.serviceName { granted = try grant(name) }
        var passing: [Int32] = []
        if let fd = display?.raw { passing.append(fd) }
        if let fd = granted?.raw { passing.append(fd) }
        do {
            let child = try Spawn.supervised(r.spec.argv, environment: layout.environment(for: r.spec),
                                             passing: passing)
            r.descriptor = child.descriptor
            r.child = consume child
        } catch {
            throw .failed("\(r.spec.name) could not start: \(error)")
        }
        r.startedAt = monotonicSeconds()
        r.starts += 1
        log("\(r.spec.name) started")
    }

    /// The loop: the WindowServer, the shell, signals and the control socket
    /// all arrive as readable descriptors.
    private func loop() {
        let exitEvents = Spawn.Child.exitEvents
        while !stopping {
            var fds: [pollfd] = []
            var owners: [Int] = []          // an index into `components`, or a negative role
            if windowServerFD >= 0 { fds.append(pollfd(fd: windowServerFD, events: exitEvents, revents: 0)); owners.append(-1) }
            if bootstrapdFD >= 0 { fds.append(pollfd(fd: bootstrapdFD, events: exitEvents, revents: 0)); owners.append(-4) }
            if bootstrapControl >= 0 { fds.append(pollfd(fd: bootstrapControl, events: Int16(POLLIN), revents: 0)); owners.append(-5) }
            for (i, r) in components.enumerated() where r.isUp {
                fds.append(pollfd(fd: r.descriptor, events: exitEvents, revents: 0)); owners.append(i)
            }
            if let c = control { fds.append(pollfd(fd: c.fd, events: Int16(POLLIN), revents: 0)); owners.append(-2) }
            if signalFD >= 0 { fds.append(pollfd(fd: signalFD, events: Int16(POLLIN), revents: 0)); owners.append(-3) }

            let n = unsafe fds.withUnsafeMutableBufferPointer { unsafe poll($0.baseAddress, nfds_t($0.count), -1) }
            if n < 0 {
                if errno == EINTR { continue }
                log("poll failed: \(SystemError.text(errno))")
                exitCode = 1
                return
            }
            for (i, p) in fds.enumerated() where p.revents != 0 && !stopping {
                switch owners[i] {
                case -1: windowServerEnded()
                case -2: serveControl()
                case -3: signalArrived()
                case -4: bootstrapdEnded()
                case -5: if bootstrapControl >= 0 { serveBootstrapd() }
                default: componentExited(components[owners[i]])
                }
            }
        }
    }

    private func windowServerEnded() {
        if let ws = windowServer.take() { _ = try? ws.reap() }
        windowServerFD = -1
        // The WindowServer is the session: when it goes, everything goes,
        // and nothing is restarted (ADE HANDOFF §2.97).
        log("the WindowServer exited; ending the session")
        ending = .died
        stopping = true
    }

    private func bootstrapdEnded() {
        if let b = bootstrapd.take() { _ = try? b.reap() }
        bootstrapdFD = -1
        // Every name went with it; the services can't be found again.
        log("bootstrapd exited; ending the session")
        ending = .died
        exitCode = 1
        stopping = true
    }

    private func componentExited(_ r: Running) {
        let ran = monotonicSeconds() - r.startedAt
        if let c = r.child.take() { _ = try? c.reap() }
        r.descriptor = -1
        // A shell process whose WindowServer is leaving has not failed: the
        // WindowServer drops its clients before its own exit is visible.
        if windowServerExited() { windowServerEnded(); return }
        if r.spec.onRequest {
            // The screen lock leaves when the person has unlocked; a crash leaves the session locked, as
            // the protocol means it, and the next request tries again.
            log("\(r.spec.name) exited after \((ran * 10).rounded() / 10) s")
            return
        }
        switch policy.decide(ranFor: ran, previousFailures: r.failures) {
        case .giveUp(let n):
            disable(r, "\(r.spec.name) failed \(n) times in a row")
        case .restart(let n):
            r.failures = n
            if r.spec.onDemand {
                // It starts again when asked for, which may have happened
                // already.
                log("\(r.spec.name) exited after \((ran * 10).rounded() / 10) s (\(n)/\(policy.maxConsecutiveFailures))")
                if r.isWanted { startOnDemand(r) }
                return
            }
            log("\(r.spec.name) exited after \((ran * 10).rounded() / 10) s; restarting (\(n)/\(policy.maxConsecutiveFailures))")
            do throws(StartFailure) {
                try start(r)
            } catch {
                switch error {
                case .windowServerGone:
                    windowServerEnded()
                case .failed(let why):
                    disable(r, why)
                }
            }
        }
    }

    /// Only bootstrapd and the WindowServer are the session; any other
    /// component that gives up or can't start is left off, with the reason
    /// in the journal (PHASE4 D1).
    private func disable(_ r: Running, _ why: String) {
        r.isDisabled = true
        log("\(why); \(r.spec.name) is disabled")
        // Look-ups of it fail from now on, and those waiting end.
        if let name = r.spec.serviceName { _ = tellBootstrapd("withdraw", name) }
    }

    private func signalArrived() {
        var b: UInt8 = 0
        guard unsafe read(signalFD, &b, 1) == 1 else { return }
        log("signal \(b): logging out")
        ending = .stopped
        stopping = true
    }

    /// One request on the control socket. It is non-blocking and poll said
    /// it was readable, so `accept` returns at once.
    private func serveControl() {
        guard let server = control else { return }
        _ = try? server.serveOne { request in
            var reply = Msg()
            switch request.string("method") ?? "" {
            case "status":
                reply.set("ok", true)
                reply.set("components", components.map {
                    "\($0.spec.name)=\($0.isUp ? "up" : $0.isDisabled ? "disabled" : $0.spec.onDemand || $0.spec.onRequest ? "idle" : "down")(\(max(0, $0.starts - 1)))"
                }.joined(separator: ","))
            case "logout":
                reply.set("ok", true)
                log("log out requested")
                ending = .loggedOut
                stopping = true
            case "restart", "shutdown":
                // The session ends as at a log out; loginwindow then runs shutdown(8).
                let restart = request.string("method") == "restart"
                reply.set("ok", true)
                log(restart ? "restart requested" : "shut down requested")
                ending = restart ? .restart : .shutDown
                stopping = true
            case "lock":
                lockRequested(into: &reply)
            case "force-quit":
                let app = request.string("app") ?? ""
                let done = !app.isEmpty && (onForceQuit?(app) ?? false)
                reply.set("ok", done)
                if !done { reply.set("error", app.isEmpty ? "no app named" : "nothing to force quit") }
                log("force quit \(app): \(done ? "done" : "refused")")
            default:
                reply.set("ok", false)
                reply.set("error", "unknown method")
            }
            return reply
        }
    }

    /// `lock`: start the component that takes the screen, unless it is up (a trigger such as the idle time
    /// may ask again while the screen is locked).
    private func lockRequested(into reply: inout Msg) {
        guard let r = components.first(where: { $0.spec.onRequest }) else {
            reply.set("ok", false)
            reply.set("error", "this session has no screen lock")
            return
        }
        if r.isUp {
            reply.set("ok", true)
            return
        }
        log("lock requested")
        do throws(StartFailure) {
            try start(r)
            reply.set("ok", true)
        } catch {
            switch error {
            case .windowServerGone:
                reply.set("ok", false)
                reply.set("error", "the WindowServer is gone")
                windowServerEnded()
            case .failed(let why):
                reply.set("ok", false)
                reply.set("error", why)
            }
        }
    }

    // MARK: - Ending the session

    /// How long the shell gets to exit after SIGTERM before SIGKILL.
    private static let graceMilliseconds: Int32 = 2000

    /// Log Out: the shell in the reverse of its starting order, then the
    /// WindowServer, so shell processes aren't killed by their display
    /// vanishing and counted as crashes.
    private func teardown() {
        stopping = true
        for r in components.reversed() where r.isUp {
            log("stopping \(r.spec.name)")
            stop(&r.child)
            r.descriptor = -1
        }
        if windowServerFD >= 0 {
            log("stopping the WindowServer")
            stop(&windowServer)
            windowServerFD = -1
        }
        if bootstrapdFD >= 0 {
            log("stopping bootstrapd")
            stop(&bootstrapd)
            bootstrapdFD = -1
        }
        if bootstrapControl >= 0 { close(bootstrapControl); bootstrapControl = -1 }
        control?.shutdownAndUnlink()
        control = nil
        log("session ended")
    }

    /// SIGTERM, wait up to the grace period on the exit descriptor, then
    /// SIGKILL; reap.
    private func stop(_ slot: inout Spawn.Child?) {
        guard let child = slot.take() else { return }
        try? child.signal(SIGTERM)
        var p = pollfd(fd: child.descriptor, events: Spawn.Child.exitEvents, revents: 0)
        var n: Int32
        repeat { n = unsafe poll(&p, 1, Self.graceMilliseconds) } while n < 0 && errno == EINTR
        if n == 0 { try? child.signal(SIGKILL) }
        _ = try? child.reap()
    }
}
