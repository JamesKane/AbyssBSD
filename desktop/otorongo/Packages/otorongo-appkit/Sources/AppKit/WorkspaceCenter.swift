// SPDX-License-Identifier: BSD-2-Clause
//
// What is behind NSWorkspace and NSRunningApplication (PHASE4 S5.5): the
// records of what runs, kept from the WindowServer's listing.
//
// - **When it changes.** Only when a listing is applied, on the
//   application's own run loop: Apple's rule that these values change only
//   as the main run loop turns. All of a listing is applied under one lock,
//   so another thread reads whole values.
// - **Identity first.** An application is listed once `lsd` has said what it
//   is, or has failed to, so that its bundle identifier is right the first
//   time it is read. The first listing is waited for (briefly: `lsd` is
//   local, and answers one client at a time); later ones are asked about off
//   the thread.
// - **Applications are numbers.** A record follows the WindowServer's
//   number, never a process, whose number is used again.

import Foundation
@_spi(Otorongo) internal import OtoIPC
@_spi(Otorongo) internal import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

/// One application as the system lists it.
@_spi(Otorongo)
public struct _ListedApplication: Equatable, Sendable {
    public var app: UInt32
    public var processID: Int32
    public var appID: String
    public var isHidden: Bool
    public var isActive: Bool

    public init(app: UInt32, processID: Int32, appID: String, isHidden: Bool, isActive: Bool) {
        self.app = app; self.processID = processID; self.appID = appID
        self.isHidden = isHidden; self.isActive = isActive
    }
}

/// What doesn't change about a running application.
struct _ApplicationIdentity: Equatable, Sendable {
    var bundleIdentifier: String?
    var name: String?
    var bundleURL: URL?
    var executableURL: URL?
    var isAccessory = false
}

/// One application. Everything but `isCurrent` is under the center's lock.
final class _ApplicationRecord: @unchecked Sendable {
    let isCurrent: Bool
    var process: Int32
    var identity: _ApplicationIdentity
    var isHidden = false
    var isActive = false
    var isTerminated = false
    var wasListed = false
    /// The one object handed out while it runs; let go when it ends.
    var object: NSRunningApplication?

    init(process: Int32, identity: _ApplicationIdentity, isCurrent: Bool = false) {
        self.process = process
        self.identity = identity
        self.isCurrent = isCurrent
    }
}

/// What the center asks of the system; tests give their own.
struct _WorkspaceSystem: Sendable {
    /// Start the listing, on the application's thread: `_watchApplications`.
    var watch: @MainActor @Sendable (@escaping @MainActor ([_ListedApplication]) -> Void) -> Bool
    /// Whether this is the application's thread.
    var isHome: @Sendable () -> Bool
    /// Run on that thread: at once there, else on its run loop's next turn.
    var onHome: @Sendable (@escaping @MainActor @Sendable () -> Void) -> Void
    var inBackground: @Sendable (@escaping @Sendable () -> Void) -> Void
    /// What each process is: nil when `lsd` couldn't be asked in `timeout`.
    var identify: @Sendable ([Int32], Double) -> [Int32: LaunchWire.Application]?
    var find: @Sendable (LaunchWire.Target) -> LaunchWire.Application?
    var launch: @Sendable (LaunchWire.Target) throws -> [Int32]
    var executable: @Sendable (Int32) -> String?
    var processExists: @Sendable (Int32) -> Bool
    var quit: @Sendable (Int32) -> Bool
    var reopen: @Sendable (Int32) -> Void
    var kill: @Sendable (Int32) -> Bool

    /// The session's.
    static let session = _WorkspaceSystem(
        watch: { changed in NSApplication.shared._backend._watchApplications(changed) },
        isHome: { NSApplication._home?.isCurrent ?? Thread.isMainThread },
        onHome: { body in
            if let home = NSApplication._home { return home.perform(body) }
            if Thread.isMainThread { return MainActor.assumeIsolated(body) }
            DispatchQueue.main.async { MainActor.assumeIsolated(body) }
        },
        inBackground: { body in Thread.detachNewThread { body() } },
        identify: { pids, timeout in try? LaunchWire.identify(pids: pids, timeout: timeout) },
        find: { target in try? LaunchWire.find(target) },
        launch: { target in try LaunchWire.launch(target) },
        executable: { pid in Platform.executable(of: pid) },
        processExists: { pid in Glibc.kill(pid, 0) == 0 || errno == EPERM },
        quit: { pid in
            if let name = service(of: pid) { return (try? MenuClient.beginQuit(name)) != nil }
            return Glibc.kill(pid, SIGTERM) == 0
        },
        reopen: { pid in
            if let name = service(of: pid) { _ = try? MenuClient.beginReopen(name) }
        },
        kill: { pid in Glibc.kill(pid, SIGKILL) == 0 })

    /// An application's service: its name ends in its process, which only
    /// that process may claim.
    private static func service(of process: Int32) -> String? {
        Bootstrap.list(prefix: "menus.").first { Bootstrap.owningPid($0) == process }
    }
}

final class _WorkspaceCenter: @unchecked Sendable {
    static let shared = _WorkspaceCenter(system: .session)

    /// How long the first listing waits to learn what is running.
    static let firstPatience = 1.0

    let system: _WorkspaceSystem
    let notifications = NotificationCenter()
    private let ownProcess: Int32
    private let lock = NSRecursiveLock()

    // Under `lock`.
    private var started = false
    /// The listed applications' records, in the order they were listed.
    private var order: [UInt32] = []
    private var records: [UInt32: _ApplicationRecord] = [:]
    /// The latest listing, which may hold applications not yet identified.
    private var latest: [_ListedApplication] = []
    /// What `lsd` said of each: an application it knows none for has a nil
    /// answer.
    private var answers: [UInt32: LaunchWire.Application?] = [:]
    /// Those `lsd` couldn't be asked about, to ask again.
    private var unanswered: Set<UInt32> = []
    private var asking: Set<UInt32> = []
    /// Applications started from here that the system hasn't listed yet.
    private var awaited: [_ApplicationRecord] = []
    private static let maxAwaited = 64
    private lazy var own = _ApplicationRecord(process: ownProcess, identity: Self.ownIdentity(), isCurrent: true)

    init(system: _WorkspaceSystem, ownProcess: Int32 = getpid()) {
        self.system = system
        self.ownProcess = ownProcess
    }

    func read<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    private func object(_ record: _ApplicationRecord) -> NSRunningApplication {
        if let object = record.object { return object }
        let object = NSRunningApplication(record: record, center: self)
        if !record.isTerminated { record.object = object }
        return object
    }

    var current: NSRunningApplication {
        start()
        return read { object(own) }
    }

    /// The running applications. With no system that lists them, this one.
    var running: [NSRunningApplication] {
        start()
        return read {
            if order.isEmpty, !listing { return [object(own)] }
            return order.compactMap { records[$0].map(object) }
        }
    }

    // Under `lock`.
    private var listing = false

    /// The running application whose process is `pid`; this one is, listed
    /// or not.
    func application(process pid: Int32) -> NSRunningApplication? {
        if pid == ownProcess { return current }
        return running.first { $0.processIdentifier == pid }
    }

    /// Start the listing, once, from the application's thread; elsewhere,
    /// have it started there.
    func start() {
        if read({ started }) { return }
        guard system.isHome() else {
            return system.onHome { [self] in start() }
        }
        let first: Bool = read {
            defer { started = true }
            return !started
        }
        guard first else { return }
        system.onHome { [self] in
            var initial = true
            let watching = system.watch { [self] all in
                apply(all, initial: initial)
            }
            initial = false
            read { listing = watching }
        }
    }

    // MARK: - Applying a listing

    /// A listing has come. Called on the application's thread.
    @MainActor private func apply(_ all: [_ListedApplication], initial: Bool) {
        let ask: [_ListedApplication] = read {
            listing = true
            latest = all
            let present = Set(all.map(\.app))
            answers = answers.filter { present.contains($0.key) }
            unanswered.formIntersection(present)
            let ask = all.filter {
                $0.processID > 0 && $0.processID != ownProcess && !asking.contains($0.app)
                    && (answers.index(forKey: $0.app) == nil || unanswered.contains($0.app))
            }
            // Nothing to ask about: known to be nobody's.
            for e in all where e.processID <= 0 || e.processID == ownProcess {
                answers.updateValue(nil, forKey: e.app)
            }
            asking.formUnion(ask.map(\.app))
            return ask
        }
        if initial {
            if !ask.isEmpty {
                answered(ask, system.identify(ask.map(\.processID), Self.firstPatience))
            }
            publish(telling: false)
            return
        }
        publish(telling: true)
        guard !ask.isEmpty else { return }
        system.inBackground { [self] in
            let said = system.identify(ask.map(\.processID), LaunchWire.timeout)
            system.onHome { [self] in
                answered(ask, said)
                publish(telling: true)
            }
        }
    }

    private func answered(_ asked: [_ListedApplication], _ said: [Int32: LaunchWire.Application]?) {
        read {
            for e in asked {
                asking.remove(e.app)
                guard latest.contains(where: { $0.app == e.app }) else { continue }
                if let said {
                    unanswered.remove(e.app)
                    answers.updateValue(said[e.processID], forKey: e.app)
                } else {
                    // Listed with what can be told without `lsd`, and asked
                    // about again with the next listing.
                    unanswered.insert(e.app)
                    if answers.index(forKey: e.app) == nil { answers.updateValue(nil, forKey: e.app) }
                }
            }
        }
    }

    /// Bring the records into line with the latest listing, as far as it is
    /// identified, and tell what changed.
    @MainActor private func publish(telling: Bool) {
        var told: [(Notification.Name, NSRunningApplication)] = []
        var deactivated: [NSRunningApplication] = [], ended: [NSRunningApplication] = []
        var came: [NSRunningApplication] = [], hid: [(Notification.Name, NSRunningApplication)] = []
        var activated: [NSRunningApplication] = []
        read {
            let present = Set(latest.map(\.app))
            for app in order where !present.contains(app) {
                guard let record = records.removeValue(forKey: app) else { continue }
                let application = object(record)
                if record.isActive { deactivated.append(application) }
                record.isActive = false
                record.isTerminated = true
                record.object = nil
                if !record.identity.isAccessory { ended.append(application) }
            }
            order.removeAll { !present.contains($0) }
            for e in latest {
                guard let answer = answers[e.app] else { continue }
                if let record = records[e.app] {
                    // What `lsd` couldn't say before.
                    if !record.isCurrent, let answer {
                        record.identity = identity(e, answer)
                    }
                    if record.isActive != e.isActive {
                        record.isActive = e.isActive
                        if e.isActive { activated.append(object(record)) } else { deactivated.append(object(record)) }
                    }
                    if record.isHidden != e.isHidden {
                        record.isHidden = e.isHidden
                        hid.append((e.isHidden ? NSWorkspace.didHideApplicationNotification
                                               : NSWorkspace.didUnhideApplicationNotification, object(record)))
                    }
                } else {
                    let record: _ApplicationRecord
                    if e.processID == ownProcess {
                        record = own
                    } else if let i = awaited.firstIndex(where: { $0.process == e.processID }) {
                        record = awaited.remove(at: i)
                        if let answer { record.identity = identity(e, answer) }
                    } else {
                        record = _ApplicationRecord(process: e.processID, identity: identity(e, answer))
                    }
                    record.isHidden = e.isHidden
                    record.isActive = e.isActive
                    record.isTerminated = false
                    record.wasListed = true
                    records[e.app] = record
                    order.append(e.app)
                    if !record.identity.isAccessory { came.append(object(record)) }
                    if e.isActive { activated.append(object(record)) }
                }
            }
        }
        guard telling else { return }
        told += deactivated.map { (NSWorkspace.didDeactivateApplicationNotification, $0) }
        told += ended.map { (NSWorkspace.didTerminateApplicationNotification, $0) }
        told += came.map { (NSWorkspace.didLaunchApplicationNotification, $0) }
        told += hid
        told += activated.map { (NSWorkspace.didActivateApplicationNotification, $0) }
        for (name, application) in told {
            notifications.post(name: name, object: NSWorkspace.shared,
                               userInfo: [NSWorkspace.applicationUserInfoKey: application])
        }
    }

    // MARK: - Identity

    private func identity(_ listed: _ListedApplication, _ said: LaunchWire.Application?) -> _ApplicationIdentity {
        var identity = said.map(Self.identity) ?? _ApplicationIdentity()
        identity.executableURL = system.executable(listed.processID).map { URL(fileURLWithPath: $0) }
        if identity.name == nil {
            identity.name = identity.executableURL?.lastPathComponent
                ?? (listed.appID.isEmpty ? nil : listed.appID)
        }
        return identity
    }

    private static func identity(_ said: LaunchWire.Application) -> _ApplicationIdentity {
        _ApplicationIdentity(bundleIdentifier: said.identifier, name: said.name,
                             bundleURL: said.path.hasSuffix(".app") ? URL(fileURLWithPath: said.path) : nil,
                             isAccessory: said.isAccessory)
    }

    private static func ownIdentity() -> _ApplicationIdentity {
        let bundle = Bundle.main
        let named = bundle.object(forInfoDictionaryKey: "CFBundleName") as? String
        return _ApplicationIdentity(
            bundleIdentifier: bundle.bundleIdentifier,
            name: named ?? ProcessInfo.processInfo.processName,
            bundleURL: bundle.bundlePath.hasSuffix(".app") ? bundle.bundleURL : nil,
            executableURL: bundle.executableURL)
    }

    // MARK: - Opening

    /// `NSWorkspace.openApplication`: one running is reopened, else one is
    /// started. `done` is called on a thread of its own.
    func open(path: String, another: Bool,
              done: @escaping @Sendable (Result<NSRunningApplication, _WorkspaceError>) -> Void) {
        start()
        // After the listing has started, which is on the application's thread.
        system.onHome { [self] in
            system.inBackground { [self] in
                guard !path.isEmpty, let wanted = system.find(.path(path)) else {
                    return done(.failure(_WorkspaceError("there is no application there")))
                }
                if !another, let running = read({ () -> NSRunningApplication? in
                    order.compactMap { records[$0] }
                        .first { $0.identity.bundleIdentifier == wanted.identifier && !$0.isCurrent }
                        .map(object)
                }) {
                    system.reopen(read { running.record.process })
                    return done(.success(running))
                }
                let processes: [Int32]
                do { processes = try system.launch(.path(path)) } catch {
                    return done(.failure(_WorkspaceError("\(error)")))
                }
                guard let process = processes.first else {
                    return done(.failure(_WorkspaceError("nothing was started")))
                }
                done(.success(read { await_(process, wanted) }))
            }
        }
    }

    // Under `lock`. The object for a process just started: the listed one,
    // if the listing got there first.
    private func await_(_ process: Int32, _ said: LaunchWire.Application) -> NSRunningApplication {
        if let record = order.compactMap({ records[$0] }).first(where: { $0.process == process }) {
            return object(record)
        }
        var identity = Self.identity(said)
        identity.executableURL = system.executable(process).map { URL(fileURLWithPath: $0) }
        let record = _ApplicationRecord(process: process, identity: identity)
        awaited.append(record)
        if awaited.count > Self.maxAwaited { awaited.removeFirst() }
        return NSRunningApplication(record: record, center: self)
    }
}
