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
    /// The program its process ran when it was identified, as the system
    /// names it: what a process must still be running to be signalled.
    var executablePath: String?
    var isAccessory = false

    var executableURL: URL? { executablePath.map { URL(fileURLWithPath: $0) } }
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
    var isListed = false
    /// `lsd` has said what it is, or that it doesn't know.
    var identified = false
    /// It is one whose launch is told, and so its end.
    var announced = false
    /// The one object handed out while it runs; let go when it ends.
    var object: NSRunningApplication?

    init(process: Int32, identity: _ApplicationIdentity, isCurrent: Bool = false) {
        self.process = process
        self.identity = identity
        self.isCurrent = isCurrent
    }
}

/// What came of handing files to a running application, once it has said.
enum _Delivery: Equatable, Sendable {
    /// It took them (its delegate, or what stands for one, didn't refuse).
    case taken
    /// It has no application service (yet): a port has none for ever, a
    /// bundle's comes up as it finishes launching. The one answer that is
    /// waited out or started again for.
    case noService
    /// It refused, or was asked and didn't answer, or couldn't be asked:
    /// nothing is asked of it again.
    case failed(String)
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
    var launch: @Sendable (LaunchWire.Target, [String]) throws -> [Int32]
    /// The application that opens the file at a path.
    var handler: @Sendable (String) -> LaunchWire.Application?
    /// Hand files to a running application and wait for its answer: on a
    /// thread that may wait.
    var deliver: @Sendable (Int32, [String]) -> _Delivery
    /// The process of the Finder, if one runs.
    var finderProcess: @Sendable () -> Int32?
    /// Have the Finder show these folders: false when none runs. Doesn't
    /// wait for the Finder, which may be the caller's own application.
    var showInFinder: @Sendable ([String]) -> Bool
    /// As `showInFinder`, for a thread that may wait, and says what the
    /// Finder answered.
    var showInFinderAndWait: @Sendable ([String]) -> _Delivery
    /// Wait a moment, on a thread that may.
    var pause: @Sendable (Double) -> Void
    var executable: @Sendable (Int32) -> String?
    var processExists: @Sendable (Int32) -> Bool
    /// Ask the process, running the program named, to quit.
    var quit: @Sendable (Int32, String) -> Bool
    var reopen: @Sendable (Int32) -> Void
    /// This application was opened again.
    var reopenOwn: @Sendable () -> Void
    /// This application's own account of itself, where it can be read at
    /// once.
    var ownState: @Sendable () -> (isActive: Bool, isHidden: Bool, hasLaunched: Bool)?
    /// Run on the application's thread on a later turn, even from there.
    var later: @Sendable (@escaping @MainActor @Sendable () -> Void) -> Void
    var kill: @Sendable (Int32) -> Bool

    /// The session's.
    static let session = _WorkspaceSystem(
        watch: { changed in NSApplication.shared._backend._watchApplications(changed) },
        isHome: { NSApplication._home?.isCurrent ?? Thread.isMainThread },
        onHome: { body in
            if let home = NSApplication._home { return home.perform(body) }
            if Thread.isMainThread { return MainActor.assumeIsolated(body) }
            // The application is made there first, so that its thread is
            // known: asking again from the block would otherwise find none
            // known, and post itself again for ever where the main queue
            // isn't served on the process's first thread.
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    _ = NSApplication.shared
                    body()
                }
            }
        },
        inBackground: { body in Thread.detachNewThread { body() } },
        identify: { pids, timeout in try? LaunchWire.identify(pids: pids, timeout: timeout) },
        find: { target in try? LaunchWire.find(target) },
        launch: { target, files in try LaunchWire.launch(target, files: files) },
        handler: { path in try? LaunchWire.handler(of: path) },
        deliver: { pid, files in
            guard let name = service(of: pid) else { return .noService }
            return ask(name, files)
        },
        finderProcess: { MenuClient.finderService().flatMap { Bootstrap.owningPid($0) } },
        showInFinder: { folders in
            guard let name = MenuClient.finderService() else { return false }
            return (try? MenuClient.beginOpen(name, files: folders)) != nil
        },
        showInFinderAndWait: { folders in
            guard let name = MenuClient.finderService() else { return .failed("no Finder runs to show a folder") }
            return ask(name, folders)
        },
        pause: { seconds in usleep(useconds_t(seconds * 1_000_000)) },
        executable: { pid in Platform.executable(of: pid) },
        processExists: { pid in Glibc.kill(pid, 0) == 0 || errno == EPERM },
        quit: { pid, program in
            if let name = service(of: pid) { return (try? MenuClient.beginQuit(name)) != nil }
            // Looked at again: listing the names may have taken a while.
            guard Platform.executable(of: pid) == program else { return false }
            return Glibc.kill(pid, SIGTERM) == 0
        },
        reopen: { pid in
            if let name = service(of: pid) { _ = try? MenuClient.beginReopen(name) }
        },
        reopenOwn: {
            NSApplication._home?.perform { NSApplication.shared._reopen() }
        },
        ownState: {
            guard NSApplication._home?.isCurrent == true else { return nil }
            return MainActor.assumeIsolated {
                let app = NSApplication.shared
                return (app.isActive, app.isHidden, app._hasLaunched)
            }
        },
        later: { body in
            if let home = NSApplication._home { return home.later { MainActor.assumeIsolated(body) } }
            DispatchQueue.main.async { MainActor.assumeIsolated(body) }
        },
        kill: { pid in Glibc.kill(pid, SIGKILL) == 0 })

    /// How long an application is given to say whether it opened what it was
    /// handed: opening may take a while, and a reply that is late is a
    /// failure that isn't one, so this is longer than any other wait.
    private static let openPatience = 30.0

    /// Ask the service at `name` to open `files`, and wait for what it says.
    /// For a thread that may wait.
    private static func ask(_ name: String, _ files: [String]) -> _Delivery {
        let pending: PendingReply<CommandResult>
        do { pending = try MenuClient.beginOpen(name, files: files, timeout: openPatience) } catch {
            return .failed("\(error)")
        }
        // The deadline answers if nothing else does.
        var waiting = pollfd(fd: pending.fd, events: Int16(POLLIN), revents: 0)
        while pending.result() == nil { _ = unsafe poll(&waiting, 1, 100) }
        switch pending.result() {
        case .success(.ok)?: return .taken
        case .success(.refused(let why))?: return .failed(why)
        case .failure(let error)?: return .failed("\(error)")
        case nil: return .failed("no answer")
        }
    }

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
    /// Openings under way, by bundle identifier, with who else waits for
    /// each.
    private var launching: [String: [(files: [String], done: Opening)]] = [:]
    private let ownIdentityGiven: _ApplicationIdentity?
    private lazy var own = _ApplicationRecord(process: ownProcess,
                                              identity: ownIdentityGiven ?? Self.ownIdentity(), isCurrent: true)

    init(system: _WorkspaceSystem, ownProcess: Int32 = getpid(), ownIdentity: _ApplicationIdentity? = nil) {
        self.system = system
        self.ownProcess = ownProcess
        ownIdentityGiven = ownIdentity
    }

    typealias Opening = @Sendable (Result<NSRunningApplication, _WorkspaceError>) -> Void

    /// The object for the application at `process`, made known as `said`
    /// (listed, or awaited as one started from here).
    func application(forProcess process: Int32, as said: LaunchWire.Application) -> NSRunningApplication {
        read { await_(process, said) }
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
        // This process is one application, whatever connections it has (a
        // library may open its own): they are folded into one, under a number
        // no application has.
        let mine = all.filter { $0.processID == ownProcess }
        var all = all.filter { $0.processID != ownProcess }
        if let first = mine.first {
            all.append(_ListedApplication(app: 0, processID: ownProcess, appID: first.appID,
                                          isHidden: mine.allSatisfy(\.isHidden),
                                          isActive: mine.contains(where: \.isActive)))
        }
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
            // What was started and has gone must not be taken for whatever
            // comes in its process's number.
            awaited.removeAll { record in
                guard !system.processExists(record.process) else { return false }
                record.isTerminated = true
                return true
            }
            let present = Set(latest.map(\.app))
            for app in order where !present.contains(app) {
                guard let record = records.removeValue(forKey: app) else { continue }
                let application = object(record)
                if record.isActive { deactivated.append(application) }
                record.isActive = false
                record.isListed = false
                // This application goes on, listed or not.
                guard !record.isCurrent else { continue }
                record.isTerminated = true
                record.object = nil
                if record.announced { ended.append(application) }
            }
            order.removeAll { !present.contains($0) }
            for e in latest {
                guard let answer = answers[e.app] else { continue }
                if let record = records[e.app] {
                    if !record.isCurrent {
                        if record.process != e.processID {
                            record.process = e.processID
                            record.identity.executablePath = executable(e.processID)
                        }
                        // What `lsd` couldn't say before.
                        if !record.identified, !unanswered.contains(e.app) {
                            if let answer { record.identity = identity(e, answer) }
                            record.identified = true
                        }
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
                    } else if let i = awaited.firstIndex(where: { isWhatWasStarted($0, e, answer) }) {
                        record = awaited.remove(at: i)
                        if let answer {
                            record.identity = identity(e, answer)
                        } else {
                            record.identity.executablePath = executable(e.processID)
                        }
                    } else {
                        record = _ApplicationRecord(process: e.processID, identity: identity(e, answer))
                    }
                    record.identified = !unanswered.contains(e.app)
                    record.announced = !record.isCurrent && !record.identity.isAccessory
                    record.isListed = true
                    record.isHidden = e.isHidden
                    record.isActive = e.isActive
                    record.isTerminated = false
                    record.wasListed = true
                    records[e.app] = record
                    order.append(e.app)
                    if record.announced { came.append(object(record)) }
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
            unsafe notifications.post(name: name, object: NSWorkspace.shared,
                               userInfo: [NSWorkspace.applicationUserInfoKey: application])
        }
    }

    // Under `lock`. Whether `listed` is the application awaited: its
    // process, and what `lsd` says of that when it says anything. `lsd` knows
    // what it started, so knowing nothing of it means this is another.
    private func isWhatWasStarted(_ record: _ApplicationRecord, _ listed: _ListedApplication,
                                  _ answer: LaunchWire.Application?) -> Bool {
        guard record.process == listed.processID else { return false }
        if unanswered.contains(listed.app) { return true }
        return answer?.identifier == record.identity.bundleIdentifier
    }

    /// The process to signal for `record`: one still running what was
    /// identified. A process can end while its application stays listed (its
    /// child holding the connection), and its number be somebody else's. Never
    /// 0, 1 or a group.
    func signalTarget(_ record: _ApplicationRecord) -> (process: Int32, program: String)? {
        let (process, expected) = read { (record.process, record.identity.executablePath) }
        guard process > 1, let expected, system.executable(process) == expected else { return nil }
        return (process, expected)
    }

    /// This application's state where the listing doesn't have it (not yet,
    /// or no system lists any).
    func unlistedOwnState(_ record: _ApplicationRecord)
        -> (isActive: Bool, isHidden: Bool, hasLaunched: Bool)? {
        guard record.isCurrent, !read({ record.isListed }) else { return nil }
        return system.ownState()
    }

    // MARK: - Identity

    private func identity(_ listed: _ListedApplication, _ said: LaunchWire.Application?) -> _ApplicationIdentity {
        var identity = said.map(Self.identity) ?? _ApplicationIdentity()
        identity.executablePath = executable(listed.processID)
        if identity.name == nil {
            identity.name = identity.executableURL?.lastPathComponent
                ?? (listed.appID.isEmpty ? nil : listed.appID)
        }
        return identity
    }

    private func executable(_ process: Int32) -> String? {
        process > 0 ? system.executable(process) : nil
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
            executablePath: bundle.executableURL?.path)
    }

    // MARK: - Opening

    /// `NSWorkspace.openApplication`: one running is reopened, else one is
    /// started. `done` is called on a thread of its own.
    /// `files` are for it to open.
    func open(path: String, files: [String] = [], another: Bool, unlaunchable: _WorkspaceError? = nil,
              done: @escaping Opening) {
        start()
        // After the listing has started, which is on the application's thread.
        system.onHome { [self] in
            system.inBackground { [self] in
                guard !path.isEmpty, let wanted = system.find(.path(path)) else {
                    return done(.failure(_WorkspaceError("there is no application there")))
                }
                if another {
                    if let why = unlaunchable { return done(.failure(why)) }
                    return done(launch(path, wanted, files))
                }
                switch alreadyOpen(wanted, files, done) {
                case .own(let application):
                    if files.isEmpty {
                        system.reopenOwn()
                        done(.success(application))
                    } else {
                        switch system.deliver(ownProcess, files) {
                        case .taken: done(.success(application))
                        case .noService: done(.failure(_WorkspaceError("this application takes no files")))
                        case .failed(let why): done(.failure(_WorkspaceError(why)))
                        }
                    }
                case .listed(let application, let process):
                    if files.isEmpty { system.reopen(process) }
                    done(handOver(files, to: application, wanted, path))
                case .starting(let application):
                    done(handOver(files, to: application, wanted, path))
                case .underWay: break      // answered after the first
                case .no:
                    // Not running: it would be started, which the
                    // configuration can't be carried out for.
                    if let why = unlaunchable {
                        let waiting = read { launching.removeValue(forKey: wanted.identifier) ?? [] }
                        for other in waiting { other.done(.failure(why)) }
                        return done(.failure(why))
                    }
                    let result = launch(path, wanted, files)
                    let waiting = read { launching.removeValue(forKey: wanted.identifier) ?? [] }
                    done(result)
                    // What was asked for meanwhile: its files too.
                    for other in waiting {
                        switch result {
                        case .success(let application):
                            other.done(handOver(other.files, to: application, wanted, path))
                        case .failure:
                            other.done(result)
                        }
                    }
                }
            }
        }
    }

    /// How often, and how many times, an application still starting is tried
    /// for its service: five seconds in all.
    private static let handOverPause = 0.05
    private static let handOverTries = 100

    /// Give `files` to the running `application`. One with no application
    /// service is a port, and is started again with them, which it hands to
    /// the one running if it keeps to one. A bundle's service comes up as it
    /// finishes launching, so it is waited for: starting it again would make
    /// a second of it.
    private func handOver(_ files: [String], to application: NSRunningApplication,
                          _ wanted: LaunchWire.Application, _ path: String)
        -> Result<NSRunningApplication, _WorkspaceError> {
        guard !files.isEmpty else { return .success(application) }
        for _ in 0..<Self.handOverTries {
            let process = read { application.record.process }
            switch system.deliver(process, files) {
            case .taken: return .success(application)
            // Said no: asking again would only ask again. But one that has
            // gone since (it just quit, and its service with it) said
            // nothing: it is started again, as one with no service is.
            case .failed(let why) where system.processExists(process):
                return .failure(_WorkspaceError("\(wanted.name) didn\u{2019}t take the file: \(why)"))
            case .failed, .noService: break
            }
            guard wanted.path.hasSuffix(".app"), system.processExists(process) else {
                return launch(path, wanted, files).map { _ in application }
            }
            system.pause(Self.handOverPause)
        }
        return .failure(_WorkspaceError("\(wanted.name) didn\u{2019}t take the file"))
    }

    private enum AlreadyOpen {
        case own(NSRunningApplication)
        case listed(NSRunningApplication, process: Int32)
        /// Started from here and not listed yet.
        case starting(NSRunningApplication)
        /// Being started now.
        case underWay
        /// Not open: the caller starts it.
        case no
    }

    private func alreadyOpen(_ wanted: LaunchWire.Application, _ files: [String], _ done: @escaping Opening)
        -> AlreadyOpen {
        read {
            let identifier = wanted.identifier
            if own.identity.bundleIdentifier == identifier { return .own(object(own)) }
            if let record = order.compactMap({ records[$0] })
                .first(where: { $0.identity.bundleIdentifier == identifier }) {
                return .listed(object(record), process: record.process)
            }
            if let record = awaited.first(where: {
                $0.identity.bundleIdentifier == identifier && system.processExists($0.process)
            }) {
                return .starting(NSRunningApplication(record: record, center: self))
            }
            if launching[identifier] != nil {
                launching[identifier]?.append((files, done))
                return .underWay
            }
            launching[identifier] = []
            return .no
        }
    }

    private func launch(_ path: String, _ wanted: LaunchWire.Application, _ files: [String])
        -> Result<NSRunningApplication, _WorkspaceError> {
        let processes: [Int32]
        do { processes = try system.launch(.path(path), files) } catch {
            return .failure(_WorkspaceError("\(error)"))
        }
        guard let process = processes.first else { return .failure(_WorkspaceError("nothing was started")) }
        return .success(read { await_(process, wanted) })
    }

    // Under `lock`. The object for a process just started: the listed one,
    // if the listing got there first.
    private func await_(_ process: Int32, _ said: LaunchWire.Application) -> NSRunningApplication {
        if let record = order.compactMap({ records[$0] }).first(where: { $0.process == process }) {
            return object(record)
        }
        var identity = Self.identity(said)
        identity.executablePath = executable(process)
        let record = _ApplicationRecord(process: process, identity: identity)
        record.identified = true
        awaited.append(record)
        if awaited.count > Self.maxAwaited { awaited.removeFirst() }
        return NSRunningApplication(record: record, center: self)
    }
}
