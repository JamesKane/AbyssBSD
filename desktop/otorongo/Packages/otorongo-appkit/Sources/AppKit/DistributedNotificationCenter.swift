// SPDX-License-Identifier: BSD-2-Clause
//
// Notifications between programs (PHASE4 S4.3), in the shape of Apple's
// `DistributedNotificationCenter` from its public documentation. Foundation
// here has none, so AppKit declares it: code that imports only Foundation
// doesn't see it.
//
// `notifyd` carries them (OtoIPC's `NotifyWire`), to every program that
// watches the name, the poster among them. Without it a program hears only its
// own. They arrive on the thread that runs main-actor code, at its next turn.
//
// **The inherited centre is the store.** Each observer is registered with
// `NotificationCenter` itself, for the name and any object, and what comes
// from `notifyd` is posted there; the object, a string, is compared here,
// because the inherited centre matches objects by identity. Its methods can't
// be overridden, so what bypasses this class stays within the program:
// `post(_:)` with a ready `Notification`, and any call made through a
// `NotificationCenter` reference.
//
// **Locking.** One lock for the registrations, the suspended queues and the
// connection, never held while an observer's code runs.

import Foundation
@_spi(Otorongo) internal import OtoIPC
@_spi(Otorongo) internal import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

#if OTO_OBJC
@objc(NSDistributedNotificationCenter) @objcMembers
#endif
open class DistributedNotificationCenter: NotificationCenter, @unchecked Sendable {
    public typealias SuspensionBehavior = NSNotificationSuspensionBehavior
    public typealias Options = NSDistributedNotificationOptions

    public struct CenterType: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(_ rawValue: String) { self.rawValue = rawValue }
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let localNotificationCenterType = CenterType("NSLocalNotificationCenterType")
    }

    private final class Registration: @unchecked Sendable {
        /// For an observer with a selector: it, not kept alive.
        weak var target: AnyObject?
        let observer: ObjectIdentifier?
        let selector: Selector?
        let block: (@Sendable (Notification) -> Void)?
        let name: Notification.Name?
        let object: String?
        let queue: OperationQueue?
        let behaviour: SuspensionBehavior
        /// The inherited centre's.
        var token: NSObjectProtocol?
        /// What waits while delivery is suspended.
        var held: [Notification] = []

        init(target: AnyObject?, selector: Selector?, block: (@Sendable (Notification) -> Void)?,
             name: Notification.Name?, object: String?, queue: OperationQueue?, behaviour: SuspensionBehavior) {
            self.target = target
            observer = target.map(ObjectIdentifier.init)
            self.selector = selector
            self.block = block
            self.name = name
            self.object = object
            self.queue = queue
            self.behaviour = behaviour
        }
    }

    /// The most notifications held for one observer.
    private static let mostHeld = 64
    /// Set on the delivering thread while a notification that is to come
    /// through a suspension is posted.
    private static let immediateKey = "org.otorongo.notification.immediately"

    private let lock = NSLock()
    private var registrations: [Registration] = []
    /// How many observers want each name (nil: all).
    private var wanted: [String?: Int] = [:]
    private var connection: Int32 = -1
    private var isSuspended = false
    /// Where `notifyd` is: a new connection, or nil.
    private let connector: @Sendable () -> Int32?
    private let retries: [Double]
    /// How many of them have been used since something last came: a
    /// `notifyd` that takes connections and drops them is asked ever less.
    private var retried = 0

    /// The thread that runs main-actor code, as the application last said:
    /// when it is made, and each time it turns its loop, since after
    /// `dispatchMain()` (an async main) the main actor needn't stay on one
    /// thread between its jobs.
    nonisolated(unsafe) private static var home: ServingThread?
    private static let homeLock = NSLock()

    @MainActor static func _deliverOnThisThread() {
        homeLock.lock()
        defer { homeLock.unlock() }
        if unsafe home?.isCurrent != true { unsafe home = ServingThread() }
    }

    private static var servingThread: ServingThread? {
        homeLock.lock()
        defer { homeLock.unlock() }
        return unsafe home
    }

    private static let shared = DistributedNotificationCenter()

    open class func `default`() -> DistributedNotificationCenter { shared }

    /// There is only the one kind: this session's.
    open class func forType(_ type: CenterType) -> DistributedNotificationCenter { shared }

    init(retries: [Double] = [0.2, 1, 5, 30], connector: @escaping @Sendable () -> Int32?) {
        self.retries = retries
        self.connector = connector
        super.init()
    }

    /// Looking up a name nobody has fails at once.
    public required convenience init() {
        self.init(connector: { try? Bootstrap.lookUp(NotifyWire.serviceName).release() })
    }

    deinit {
        if connection >= 0 { _ = shutdown(connection, Self.bothWays) }
    }

    private static var bothWays: Int32 {
        #if os(FreeBSD)
        Int32(SHUT_RDWR.rawValue)
        #else
        Int32(SHUT_RDWR)
        #endif
    }

    private func locked<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }

    // MARK: Observing

    @discardableResult
    open func addObserver(forName name: Notification.Name?, object: String?, queue: OperationQueue?,
                          using block: @escaping @Sendable (Notification) -> Void) -> NSObjectProtocol {
        add(Registration(target: nil, selector: nil, block: block, name: name, object: object, queue: queue,
                         behaviour: .coalesce))
    }

    /// `observer` isn't kept alive.
    open func addObserver(_ observer: Any, selector: Selector, name: Notification.Name?, object: String?) {
        addObserver(observer, selector: selector, name: name, object: object, suspensionBehavior: .coalesce)
    }

    open func addObserver(_ observer: Any, selector: Selector, name: Notification.Name?, object: String?,
                          suspensionBehavior: SuspensionBehavior) {
        _ = add(Registration(target: observer as AnyObject, selector: selector, block: nil, name: name,
                             object: object, queue: nil, behaviour: suspensionBehavior))
    }

    private func add(_ registration: Registration) -> NSObjectProtocol {
        captureHome()
        let token = super.addObserver(forName: registration.name, object: nil as Any?, queue: nil) {
            [weak self, weak registration] notification in
            guard let self, let registration else { return }
            self.offer(notification, to: registration)
        }
        registration.token = token
        locked {
            registrations.append(registration)
            want(registration.name?.rawValue)
        }
        return token
    }

    /// With no application to say, the thread an observer is added on, if it
    /// is the main one.
    private func captureHome() {
        guard Self.servingThread == nil, Thread.isMainThread else { return }
        MainActor.assumeIsolated { Self._deliverOnThisThread() }
    }

    /// Everything `observer` observes: an object added with selectors, or
    /// what `addObserver(forName:…)` returned.
    open func removeObserver(_ observer: AnyObject) {
        remove { $0.observer == ObjectIdentifier(observer) || $0.token === observer }
        super.removeObserver(observer as Any)
    }

    open func removeObserver(_ observer: Any, name: Notification.Name?, object: String?) {
        let observer = observer as AnyObject
        remove {
            ($0.observer == ObjectIdentifier(observer) || $0.token === observer)
                && (name == nil || $0.name == name) && (object == nil || $0.object == object)
        }
    }

    private func remove(where matches: (Registration) -> Bool) {
        let removed: [Registration] = locked {
            let removed = registrations.filter(matches)
            registrations.removeAll { r in removed.contains { $0 === r } }
            for r in removed { unwant(r.name?.rawValue) }
            return removed
        }
        // Outside the lock: a token's end may be anybody's.
        for r in removed {
            if let token = r.token { super.removeObserver(token as Any) }
        }
    }

    // MARK: Posting

    open func post(name: Notification.Name, object: String?) {
        postNotificationName(name, object: object, userInfo: nil, deliverImmediately: false)
    }

    open func post(name: Notification.Name, object: String?, userInfo: [AnyHashable: Any]?) {
        postNotificationName(name, object: object, userInfo: userInfo, deliverImmediately: false)
    }

    /// Every session's is this one's: `postToAllSessions` changes nothing.
    open func postNotificationName(_ name: Notification.Name, object: String?,
                                   userInfo: [AnyHashable: Any]? = nil, options: Options = []) {
        postNotificationName(name, object: object, userInfo: userInfo,
                             deliverImmediately: options.contains(.deliverImmediately))
    }

    /// `userInfo` goes as a property list, so its keys are strings and its
    /// values a property list's. One that isn't, or is too big, isn't posted.
    open func postNotificationName(_ name: Notification.Name, object: String?,
                                   userInfo: [AnyHashable: Any]? = nil, deliverImmediately: Bool) {
        var info: [UInt8]?
        if let userInfo {
            guard let data = Self.encode(userInfo) else {
                Self.complain("\(name.rawValue): userInfo is not a property list")
                return
            }
            info = Array(data)
        }
        let note = NotifyWire.Note(name: name.rawValue, object: object, info: info, immediately: deliverImmediately)
        guard let message = NotifyWire.message("post", note) else {
            Self.complain("\(name.rawValue): too long to post")
            return
        }
        let sent: Bool = locked {
            guard connectLocked() else { return false }
            if (try? IPC.send(message, on: connection)) != nil { return true }
            disconnectLocked()
            return false
        }
        // Nobody to carry it: this program still hears its own.
        if !sent { deliver(note) }
    }

    private static func encode(_ info: [AnyHashable: Any]) -> Data? {
        var keyed: [String: Any] = [:]
        for (key, value) in info {
            guard let key = key.base as? String else { return nil }
            keyed[key] = value
        }
        guard PropertyListSerialization.propertyList(keyed, isValidFor: .xml) else { return nil }
        return try? PropertyListSerialization.data(fromPropertyList: keyed, format: .xml, options: 0)
    }

    /// A property list as `encode` writes one, or nil. XML only: a binary
    /// one may name an object many times over, so that a hundred bytes take
    /// seconds and hundreds of megabytes to read.
    private static func decode(_ bytes: [UInt8]) -> [String: Any]? {
        guard PropertyList.isXML(bytes) else { return nil }
        let list = unsafe try? PropertyListSerialization.propertyList(from: Data(bytes), options: [], format: nil)
        return list as? [String: Any]
    }

    private static func complain(_ what: String) {
        FileHandle.standardError.write(Data("DistributedNotificationCenter: \(what)\n".utf8))
    }

    // MARK: Delivering

    /// Post it here, on the serving thread. It is read on this one first:
    /// what another program sent is not to be trusted, and may be slow.
    private func deliver(_ note: NotifyWire.Note) {
        var info: [AnyHashable: Any]?
        if let bytes = note.info, let keyed = Self.decode(bytes) {
            info = Dictionary(uniqueKeysWithValues: keyed.map { (AnyHashable($0.key), $0.value) })
        }
        nonisolated(unsafe) let notification = Notification(name: .init(note.name), object: note.object,
                                                            userInfo: info)
        let run: @Sendable () -> Void = { [weak self] in
            guard let self else { return }
            let before = Thread.current.threadDictionary[Self.immediateKey]
            Thread.current.threadDictionary[Self.immediateKey] = note.immediately
            unsafe self.post(notification)
            Thread.current.threadDictionary[Self.immediateKey] = before
        }
        if let home = Self.servingThread {
            home.later(run)
        } else {
            run()
        }
    }

    /// The inherited centre offers a registration a notification of its name.
    private func offer(_ notification: Notification, to registration: Registration) {
        if let wanted = registration.object, notification.object as? String != wanted { return }
        let immediate = Thread.current.threadDictionary[Self.immediateKey] as? Bool == true
        let held: Bool = locked {
            guard isSuspended, !immediate, registration.behaviour != .deliverImmediately else { return false }
            switch registration.behaviour {
            case .coalesce:
                // The last of each name and object.
                registration.held.removeAll {
                    $0.name == notification.name && $0.object as? String == notification.object as? String
                }
                registration.held.append(notification)
                if registration.held.count > Self.mostHeld { registration.held.removeFirst() }
            case .hold:
                registration.held.append(notification)
                if registration.held.count > Self.mostHeld { registration.held.removeFirst() }
            default: break
            }
            return true
        }
        if !held { run(registration, notification) }
    }

    private func run(_ registration: Registration, _ notification: Notification) {
        nonisolated(unsafe) let notification = notification
        if let queue = registration.queue {
            queue.addOperation { [weak self] in unsafe self?.call(registration, notification) }
        } else {
            unsafe call(registration, notification)
        }
    }

    private func call(_ registration: Registration, _ notification: Notification) {
        if let block = registration.block { return block(notification) }
        guard let selector = registration.selector else { return }
        nonisolated(unsafe) let sent = notification
        let perform: @MainActor @Sendable () -> Void = { [weak self] in
            guard let target = registration.target else {
                self?.remove { $0 === registration }
                return
            }
            // As Cocoa does, an observer without the method is a bug.
            unsafe Actions.send(selector, to: target, from: sent)
        }
        if let home = Self.servingThread {
            home.perform(perform)
        } else if Thread.isMainThread {
            MainActor.assumeIsolated(perform)
        }
    }

    // MARK: Suspension

    /// While true, notifications wait, or are dropped, as each observer's
    /// behaviour says. AppKit doesn't set it for an inactive application, as
    /// Apple's does (**Proposed**).
    open var suspended: Bool {
        get { locked { isSuspended } }
        set {
            let waiting: [(Registration, [Notification])] = locked {
                isSuspended = newValue
                guard !newValue else { return [] }
                return registrations.compactMap { r in
                    guard !r.held.isEmpty else { return nil }
                    defer { r.held = [] }
                    return (r, r.held)
                }
            }
            for (registration, notifications) in waiting {
                for notification in notifications { run(registration, notification) }
            }
        }
    }

    // MARK: `notifyd`

    /// Under the lock.
    private func want(_ name: String?) {
        wanted[name, default: 0] += 1
        // A new connection asks for all that is wanted.
        let had = connection >= 0
        guard connectLocked(), had, wanted[name] == 1, let message = NotifyWire.message("watch", name: name) else {
            return
        }
        if (try? IPC.send(message, on: connection)) == nil { disconnectLocked() }
    }

    /// Under the lock.
    private func unwant(_ name: String?) {
        guard let count = wanted[name] else { return }
        guard count == 1 else {
            wanted[name] = count - 1
            return
        }
        wanted[name] = nil
        guard connection >= 0, let message = NotifyWire.message("unwatch", name: name) else { return }
        if (try? IPC.send(message, on: connection)) == nil { disconnectLocked() }
    }

    /// Under the lock: be connected, if there is anybody to connect to. Tried
    /// at each use, so a `notifyd` that starts later, or again, is found.
    private func connectLocked() -> Bool {
        if connection >= 0 { return true }
        guard let fd = connector() else { return false }
        // A `notifyd` that stops reading holds a poster no longer than this.
        var limit = timeval(tv_sec: 1, tv_usec: 0)
        _ = unsafe setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &limit, socklen_t(MemoryLayout<timeval>.size))
        for name in wanted.keys {
            // One that can't be sent is one nobody can post.
            guard let message = NotifyWire.message("watch", name: name) else { continue }
            if (try? IPC.send(message, on: fd)) == nil {
                close(fd)
                return false
            }
        }
        connection = fd
        Thread.detachNewThread { [weak self] in
            while var message = try? IPC.receive(on: fd) {
                defer { message.closeFDs() }
                guard let self else { break }
                if message.string("op") == "note", let note = NotifyWire.note(message) {
                    self.locked { self.retried = 0 }
                    self.deliver(note)
                }
            }
            // This thread closes what it reads; others only shut it down.
            self?.locked { if self?.connection == fd { self?.connection = -1 } }
            close(fd)
            self?.lookAgain()
        }
        return true
    }

    /// The connection ended. One that only listens has no next use to find
    /// another at, so look a few times, further apart.
    private func lookAgain() {
        while true {
            let next: Double? = locked {
                guard retried < retries.count else { return nil }
                retried += 1
                return retries[retried - 1]
            }
            guard let wait = next else { return }
            Thread.sleep(forTimeInterval: wait)
            let done: Bool = locked { wanted.isEmpty || connectLocked() }
            if done { return }
        }
    }

    /// Under the lock.
    private func disconnectLocked() {
        guard connection >= 0 else { return }
        _ = shutdown(connection, Self.bothWays)
        connection = -1
    }
}
