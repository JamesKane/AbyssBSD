// SPDX-License-Identifier: BSD-2-Clause
//
// `settings-helper`'s decision (PHASE6 P6.0b): who may ask, and what is done.
// The helper runs as root, so it checks the caller on *every* request, from the
// identity the kernel reports for the connection (never from anything the
// caller sends), and applies only plans that decode as a closed `SettingsPlan`.
//
// **Being an administrator is not enough.** Everything an administrator runs
// has the same identity, so a change also needs a key, which the helper gives
// for an administrator's password (the padlock). The key is random, works only
// for the process that opened the lock, is forgotten when it shuts it, and is
// kept in memory alone: a restart of the helper shuts every lock. Root needs
// no key.
//
// Response (bytes): `status u8` then a message as in `SettingsPlan`'s strings.

import Foundation
import OtoIPC
import Synchronization

/// Applies plans to the system. The real one is in the `settings-helper` executable; tests use a recording one.
public protocol PlanExecutor: Sendable {
    func apply(_ plan: SettingsPlan) throws
}

/// Who may ask: root, or a member of `wheel` (the padlock's rule: PHASE6 §3 P6.0b).
public struct CallerPolicy: Sendable {
    /// Whether a user id belongs to `wheel`; asked afresh for every request.
    public var isWheelMember: @Sendable (UInt32) -> Bool
    public init(isWheelMember: @escaping @Sendable (UInt32) -> Bool) { self.isWheelMember = isWheelMember }
    public func permits(uid: UInt32) -> Bool { uid == 0 || isWheelMember(uid) }
}

/// What the system says of a name and password.
public enum PasswordAnswer: Sendable, Equatable {
    case accepted
    case refused
    case unavailable(String)
}

/// Whose password opens the padlock, and whether it is right.
public struct PasswordPolicy: Sendable {
    /// The user id of an account, nil if there is none.
    public var userID: @Sendable (String) -> UInt32?
    /// Blocks while the system decides; a refusal is meant to take a second.
    public var check: @Sendable (String, [UInt8]) -> PasswordAnswer
    public init(userID: @escaping @Sendable (String) -> UInt32?, check: @escaping @Sendable (String, [UInt8]) -> PasswordAnswer) {
        self.userID = userID
        self.check = check
    }
}

/// The locks that are open.
final class OpenLocks: Sendable {
    struct Entry: Sendable { var key: [UInt8], uid: UInt32, pid: Int32?, administrator: UInt32 }
    static let limit = 32
    private let entries = Mutex<[Entry]>([])

    func open(uid: UInt32, pid: Int32?, administrator: UInt32) -> [UInt8] {
        // The system's generator, which is fit for secrets.
        var g = SystemRandomNumberGenerator()
        let key = (0 ..< RequestWire.keyLength).map { _ in UInt8.random(in: .min ... .max, using: &g) }
        entries.withLock {
            if $0.count == Self.limit { $0.removeFirst() }
            $0.append(Entry(key: key, uid: uid, pid: pid, administrator: administrator))
        }
        return key
    }

    func find(_ key: [UInt8], uid: UInt32, pid: Int32?) -> Entry? {
        entries.withLock { $0.first { $0.uid == uid && $0.pid == pid && Self.same($0.key, key) } }
    }

    func shut(_ key: [UInt8], uid: UInt32, pid: Int32?) {
        entries.withLock { $0.removeAll { $0.uid == uid && $0.pid == pid && Self.same($0.key, key) } }
    }

    /// Takes as long wherever the first difference is.
    private static func same(_ a: [UInt8], _ b: [UInt8]) -> Bool {
        a.count == b.count && zip(a, b).reduce(0) { $0 | ($1.0 ^ $1.1) } == 0
    }
}

public struct SettingsHelper: Sendable {
    public var policy: CallerPolicy
    public var passwords: PasswordPolicy
    public var executor: any PlanExecutor
    let locks = OpenLocks()

    public init(policy: CallerPolicy, passwords: PasswordPolicy, executor: any PlanExecutor) {
        self.policy = policy
        self.passwords = passwords
        self.executor = executor
    }

    /// One request, from the connection's peer, to one response.
    public func handle(request: [UInt8], callerUID uid: UInt32, callerPID pid: Int32? = nil) -> [UInt8] {
        // The caller is checked before the request is even read.
        guard policy.permits(uid: uid) else { return HelperReply.encode(.notPermitted, "not permitted") }
        let decoded: HelperRequest
        do { decoded = try RequestWire.decode(request) } catch { return HelperReply.encode(.invalid, "\(error)") }
        switch decoded {
        case .unlock(let user, let password):
            // Who is in `wheel` is no secret, so another name is refused without asking for its password.
            guard let admin = passwords.userID(user), policy.permits(uid: admin) else {
                return HelperReply.encode(.denied, "not an administrator")
            }
            switch passwords.check(user, password) {
            case .accepted:
                return HelperReply.encode(.done, RequestWire.hex(locks.open(uid: uid, pid: pid, administrator: admin)))
            case .refused: return HelperReply.encode(.denied, "")
            case .unavailable(let why): return HelperReply.encode(.failed, why)
            }
        case .lock(let key):
            locks.shut(key, uid: uid, pid: pid)
            return HelperReply.encode(.done, "")
        case .apply(let key, let plan):
            if uid != 0 {
                // Whoever's password it was must still be an administrator.
                guard let lock = locks.find(key, uid: uid, pid: pid), policy.permits(uid: lock.administrator) else {
                    return HelperReply.encode(.locked, "locked")
                }
            }
            do { try executor.apply(plan) } catch { return HelperReply.encode(.failed, "\(error)") }
            return HelperReply.encode(.done, "")
        }
    }
}
