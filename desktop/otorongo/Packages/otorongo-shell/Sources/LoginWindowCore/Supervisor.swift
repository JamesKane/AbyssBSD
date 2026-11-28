// SPDX-License-Identifier: BSD-2-Clause
//
// loginwindow's session leader: start the WindowServer, then the shell
// processes, then the login items; keep the shell running; end the session
// in order (PHASE2 P2.14, WINDOWSERVER-AND-SHELL §7.4). From ADE's `anchor`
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
        init(_ spec: ComponentSpec) { self.spec = spec }
        var isUp: Bool { descriptor >= 0 }
    }

    /// Why a component could not be started.
    private enum StartFailure: Error {
        case windowServerGone
        case failed(String)
    }

    private let windowServerArgv: [String]
    private let windowServerEnvironment: [String: String]
    private let layout: SessionLayout
    private let components: [Running]
    private let loginItems: [String]
    private let policy: RestartPolicy
    private let readinessTimeout: Double
    private let controlPath: String?
    private let handleSignals: Bool
    private let echo: Bool
    /// Asked when someone requests a Force Quit (⌥⌘-Esc reaches loginwindow
    /// through the WindowServer from P2.8): the app's id; true if it was
    /// found. Until the Force Quit window exists, nil refuses every request.
    public var onForceQuit: ((String) -> Bool)?

    private var windowServer: Spawn.Child?
    private var windowServerFD: Int32 = -1
    private var control: IPC.Server?
    private var signalFD: Int32 = -1
    private var stopping = false
    private var exitCode: Int32 = 0

    /// Every decision, in order, so tests can assert on them.
    public private(set) var journal: [String] = []

    /// - Parameters:
    ///   - windowServer: its full command line (`SessionLayout.windowServerArguments`).
    ///   - windowServerEnvironment: over loginwindow's own. The WindowServer
    ///     keeps loginwindow's `WAYLAND_DISPLAY`, if any: that is how it runs
    ///     nested in a development session.
    ///   - components: shell processes, started in this order and stopped
    ///     in the reverse one.
    ///   - loginItems: executables started once, after the shell.
    ///   - controlPath: where to serve `status`, `logout` and `force-quit`,
    ///     or nil for none.
    ///   - handleSignals: SIGTERM, SIGINT and SIGHUP end the session. Off in
    ///     tests, since the signal pipe is the whole process's.
    public init(windowServer: [String], windowServerEnvironment: [String: String] = [:],
                layout: SessionLayout, components: [ComponentSpec], loginItems: [String] = [],
                policy: RestartPolicy = RestartPolicy(), readinessTimeout: Double = 10,
                controlPath: String? = nil, handleSignals: Bool = true, echo: Bool = true) {
        windowServerArgv = windowServer
        self.windowServerEnvironment = windowServerEnvironment
        self.layout = layout
        self.components = components.map(Running.init)
        self.loginItems = loginItems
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
        _ = b.withUnsafeBufferPointer { write(2, $0.baseAddress, $0.count) }
    }

    // MARK: - Running the session

    /// Bring the session up, supervise it, and end it. Returns the exit code.
    public func run() -> Int32 {
        if let why = bringUp() {
            log("could not start the session: \(why)")
            exitCode = 1
        } else {
            loop()
        }
        teardown()
        return exitCode
    }

    /// Nil, or why the session could not start.
    private func bringUp() -> String? {
        do {
            let ws = try Spawn.supervised(windowServerArgv, environment: windowServerEnvironment)
            windowServerFD = ws.descriptor
            windowServer = consume ws
        } catch {
            return "WindowServer: \(error)"
        }
        log("WindowServer started (\(windowServerArgv.first ?? "?"))")
        switch waitForWindowServer() {
        case .ready: log("WindowServer is accepting connections")
        case .gone: return "the WindowServer exited before it accepted a connection"
        case .timedOut: return "the WindowServer did not accept a connection within \(readinessTimeout) s"
        }
        for r in components {
            do throws(StartFailure) {
                try start(r)
            } catch {
                switch error {
                case .windowServerGone: return "the WindowServer exited while \(r.spec.name) was starting"
                case .failed(let why): return why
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
        log("session is up (\(components.count) shell process(es))")
        return nil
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
        let n = poll(&p, 1, ms)
        return n > 0
    }

    private func start(_ r: Running) throws(StartFailure) {
        var passed: OwnedFD?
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
                passed = try IPC.connect(path: layout.privilegedSocket, transport: .stream)
            } catch {
                if windowServerExited() { throw .windowServerGone }
                throw .failed("\(r.spec.name): no connection to the privileged socket: \(error)")
            }
        }
        do {
            let child = try Spawn.supervised(r.spec.argv, environment: layout.environment(for: r.spec),
                                             passing: passed?.raw)
            r.descriptor = child.descriptor
            r.child = consume child
        } catch {
            throw .failed("\(r.spec.name) could not start: \(error)")
        }
        // `passed` closes here: the child has its own copy.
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
            for (i, r) in components.enumerated() where r.isUp {
                fds.append(pollfd(fd: r.descriptor, events: exitEvents, revents: 0)); owners.append(i)
            }
            if let c = control { fds.append(pollfd(fd: c.fd, events: Int16(POLLIN), revents: 0)); owners.append(-2) }
            if signalFD >= 0 { fds.append(pollfd(fd: signalFD, events: Int16(POLLIN), revents: 0)); owners.append(-3) }

            let n = fds.withUnsafeMutableBufferPointer { poll($0.baseAddress, nfds_t($0.count), -1) }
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
        stopping = true
    }

    private func componentExited(_ r: Running) {
        let ran = monotonicSeconds() - r.startedAt
        if let c = r.child.take() { _ = try? c.reap() }
        r.descriptor = -1
        // A shell process whose WindowServer is leaving has not failed: the
        // WindowServer drops its clients before its own exit is visible.
        if windowServerExited() { windowServerEnded(); return }
        switch policy.decide(ranFor: ran, previousFailures: r.failures) {
        case .giveUp(let n):
            log("\(r.spec.name) failed \(n) times in a row; giving up and ending the session")
            exitCode = 1
            stopping = true
        case .restart(let n):
            r.failures = n
            log("\(r.spec.name) exited after \((ran * 10).rounded() / 10) s; restarting (\(n)/\(policy.maxConsecutiveFailures))")
            do throws(StartFailure) {
                try start(r)
            } catch {
                switch error {
                case .windowServerGone:
                    windowServerEnded()
                case .failed(let why):
                    log("\(why); ending the session")
                    exitCode = 1
                    stopping = true
                }
            }
        }
    }

    private func signalArrived() {
        var b: UInt8 = 0
        guard read(signalFD, &b, 1) == 1 else { return }
        log("signal \(b): logging out")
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
                    "\($0.spec.name)=\($0.isUp ? "up" : "down")(\(max(0, $0.starts - 1)))"
                }.joined(separator: ","))
            case "logout":
                reply.set("ok", true)
                log("log out requested")
                stopping = true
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
        repeat { n = poll(&p, 1, Self.graceMilliseconds) } while n < 0 && errno == EINTR
        if n == 0 { try? child.signal(SIGKILL) }
        _ = try? child.reap()
    }
}
