// SPDX-License-Identifier: BSD-2-Clause
//
// What the portals do to the desktop (PHASE4 S7): open a link or a document
// in the application that opens it, show folders and items in the Finder.
// `PortalBackend` is the seam; `LaunchServicesBackend` is the real one, which
// asks `lsd` (and the running Finder) without ever waiting for either.
//
// Nothing here blocks the bridge. Each step is one request on a socket in
// non-blocking mode, whose reply the bridge's loop collects when the socket
// is readable (`watched`, `ready`), and which `expire` ends at its deadline.
// A step that has no answer in `deadline` seconds fails; a connection that
// ends takes its steps with it (`cancel`). The one thing done in line is
// looking a service up at `bootstrapd`, which answers at once, from the same
// machine, and is bounded by `Bootstrap.requestTimeout` if it does not.

import DBusWire
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

/// A way to do what a portal was asked. Every `done` is called at most
/// once, with whether it worked and (when not) why, from the bridge's own
/// loop or at once; never after `cancel(owner:)` for its owner.
@_spi(Otorongo)
public protocol PortalBackend: AnyObject {
    /// Open a link (`http`, `https`, `mailto`) in what opens its scheme.
    func openLink(_ uri: String, scheme: String, owner: ConnectionID, done: @escaping (Bool, String) -> Void)
    /// Open the plain file at `path` in what opens its type.
    func openDocument(_ path: String, owner: ConnectionID, done: @escaping (Bool, String) -> Void)
    /// Show these folders (and files, in their folders) in the Finder.
    func reveal(_ paths: [String], owner: ConnectionID, done: @escaping (Bool, String) -> Void)
    /// `owner` has gone: forget what it was waiting for.
    func cancel(owner: ConnectionID)
}

@_spi(Otorongo)
public final class LaunchServicesBackend: PortalBackend {
    /// How long one step waits for an answer.
    public static let stepTimeout = 3.0
    /// Steps under way at once, whoever asked.
    public static let maxJobs = 16
    static let finderIdentifier = "com.otorongo.finder"

    /// What reaches the rest of the system; a test supplies its own.
    public struct Hooks {
        /// A connected descriptor for `lsd`, which the backend owns.
        public var connectToLsd: () throws -> Int32 = {
            try Bootstrap.lookUp(LaunchWire.serviceName).release()
        }
        /// The running Finder's menu service, if there is one.
        public var finderService: () -> String? = { MenuClient.finderService() }
        public var beginFinderOpen: (String, [String]) throws -> PendingReply<CommandResult> = { service, files in
            try MenuClient.beginOpen(service, files: files, timeout: LaunchServicesBackend.stepTimeout)
        }
        public init() {}
    }

    private enum Waiting {
        case lsd(fd: Int32, then: (Msg?, String) -> Void)
        case finder(PendingReply<CommandResult>, then: (Bool, String) -> Void)
    }

    private final class Job {
        let id: UInt64
        let owner: ConnectionID
        var waiting: Waiting?
        var deadline = 0.0
        var done: ((Bool, String) -> Void)?
        init(id: UInt64, owner: ConnectionID) { self.id = id; self.owner = owner }
        var isWaiting: Bool { waiting != nil }

        func drop() {
            if case .lsd(let fd, _)? = waiting { close(fd) }
            waiting = nil
        }
    }

    public var hooks: Hooks
    public var now: () -> Double = monotonicSeconds
    private var jobs: [UInt64: Job] = [:]
    private var lastJob: UInt64 = 0

    public init(hooks: Hooks = Hooks()) { self.hooks = hooks }

    deinit { for job in jobs.values { job.drop() } }

    public var jobCount: Int { jobs.count }

    // MARK: - What is asked

    public func openLink(_ uri: String, scheme: String, owner: ConnectionID, done: @escaping (Bool, String) -> Void) {
        guard let job = begin(owner, done) else { return }
        ask(.scheme(scheme), job) { [self] reply, why in
            guard let reply, let id = reply.string("identifier") else { return finish(job, false, why) }
            launch(id, files: [uri], job)
        }
    }

    public func openDocument(_ path: String, owner: ConnectionID, done: @escaping (Bool, String) -> Void) {
        guard let job = begin(owner, done) else { return }
        ask(.handler(path), job) { [self] reply, why in
            guard let reply, let id = reply.string("identifier") else { return finish(job, false, why) }
            launch(id, files: [path], job)
        }
    }

    public func reveal(_ paths: [String], owner: ConnectionID, done: @escaping (Bool, String) -> Void) {
        guard let job = begin(owner, done) else { return }
        // A Finder that runs is asked as `open` asks it, over its menu
        // service: starting a second one with the files would not reach the
        // first. With none running, `lsd` starts it with the files.
        guard let service = hooks.finderService() else {
            return launch(Self.finderIdentifier, files: paths, job)
        }
        do {
            let pending = try hooks.beginFinderOpen(service, paths)
            job.waiting = .finder(pending, then: { [self] ok, why in finish(job, ok, why) })
            job.deadline = now() + Self.stepTimeout + 1
            poll(job)
        } catch {
            finish(job, false, "the Finder: \(error)")
        }
    }

    public func cancel(owner: ConnectionID) {
        for (id, job) in jobs where job.owner == owner {
            job.drop()
            job.done = nil
            jobs[id] = nil
        }
    }

    // MARK: - Steps

    private func begin(_ owner: ConnectionID, _ done: @escaping (Bool, String) -> Void) -> Job? {
        guard jobs.count < Self.maxJobs else {
            done(false, "too many requests under way")
            return nil
        }
        lastJob += 1
        let job = Job(id: lastJob, owner: owner)
        job.done = done
        jobs[job.id] = job
        return job
    }

    private func finish(_ job: Job, _ ok: Bool, _ why: String) {
        guard jobs.removeValue(forKey: job.id) != nil else { return }
        job.drop()
        let done = job.done
        job.done = nil
        done?(ok, why)
    }

    private func launch(_ identifier: String, files: [String], _ job: Job) {
        ask(.launch(.identifier(identifier), files: files), job) { [self] reply, why in
            finish(job, reply != nil, why)
        }
    }

    /// One request to `lsd`; `then` gets its reply when it is `ok`, else nil
    /// and why.
    private func ask(_ request: LaunchWire.Request, _ job: Job, then: @escaping (Msg?, String) -> Void) {
        do {
            let message = try LaunchWire.encode(request)
            let fd = try hooks.connectToLsd()
            let flags = fcntl(fd, F_GETFL, 0)
            guard flags >= 0, fcntl(fd, F_SETFL, flags | O_NONBLOCK) >= 0 else {
                close(fd)
                return finish(job, false, "can't use the connection to lsd")
            }
            do {
                try IPC.send(message, on: fd)
            } catch {
                close(fd)
                return finish(job, false, "lsd can't be reached: \(error)")
            }
            job.waiting = .lsd(fd: fd, then: then)
            job.deadline = now() + Self.stepTimeout
        } catch {
            finish(job, false, "lsd can't be reached: \(error)")
        }
    }

    /// The socket is readable (or the step may have ended): go on.
    private func poll(_ job: Job) {
        switch job.waiting {
        case .lsd(let fd, let then)?:
            var reply: Msg
            do { reply = try IPC.receive(on: fd) } catch {
                if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return }
                job.drop()
                return then(nil, "lsd: \(error)")
            }
            reply.closeFDs()
            job.drop()
            if reply.bool("ok") == true { then(reply, "") } else { then(nil, "lsd: \(reply.string("error") ?? "refused")") }
        case .finder(let pending, let then)?:
            guard let result = pending.result() else { return }
            job.waiting = nil
            switch result {
            case .success(.ok): then(true, "")
            case .success(.refused(let why)): then(false, "the Finder refused: \(why)")
            case .failure(let error): then(false, "the Finder: \(error)")
            }
        case nil:
            return
        }
    }

    // MARK: - The loop

    public var watched: [pollfd] {
        jobs.keys.sorted().compactMap { id -> pollfd? in
            switch jobs[id]?.waiting {
            case .lsd(let fd, _)?: return pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            case .finder(let pending, _)?: return pollfd(fd: pending.fd, events: Int16(POLLIN), revents: 0)
            case nil: return nil
            }
        }
    }

    public var nextDeadline: Double? { jobs.values.compactMap { $0.isWaiting ? $0.deadline : nil }.min() }

    /// Whether `fd` is one of ours (and serve it).
    @discardableResult
    public func ready(_ fd: Int32) -> Bool {
        for id in jobs.keys.sorted() {
            guard let job = jobs[id] else { continue }
            switch job.waiting {
            case .lsd(let mine, _)? where mine == fd: poll(job); return true
            case .finder(let pending, _)? where pending.fd == fd: poll(job); return true
            default: continue
            }
        }
        return false
    }

    /// Steps that have waited too long end.
    public func expire() {
        let t = now()
        for id in jobs.keys.sorted() {
            guard let job = jobs[id], job.isWaiting, job.deadline <= t else { continue }
            finish(job, false, "no answer in time")
        }
    }
}

