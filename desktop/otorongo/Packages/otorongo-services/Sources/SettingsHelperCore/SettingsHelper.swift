// SPDX-License-Identifier: BSD-2-Clause
//
// `settings-helper`'s decision (PHASE6 P6.0b): who may ask, and what is done.
// The helper runs as root, so it checks the caller on *every* request, from the
// identity the kernel reports for the connection (never from anything the
// caller sends), and applies only plans that decode as a closed `SettingsPlan`.
//
// Response (bytes): `status u8` then a message as in `SettingsPlan`'s strings.

import Foundation
import OtoIPC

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

public struct SettingsHelper: Sendable {
    public var policy: CallerPolicy
    public var executor: any PlanExecutor

    public init(policy: CallerPolicy, executor: any PlanExecutor) {
        self.policy = policy
        self.executor = executor
    }

    /// One request, from the connection's peer `callerUID`, to one response.
    public func handle(request: [UInt8], callerUID: UInt32) -> [UInt8] {
        // The caller is checked before the request is even read.
        guard policy.permits(uid: callerUID) else { return HelperReply.encode(.notPermitted, "not permitted") }
        let plan: SettingsPlan
        do { plan = try PlanWire.decode(request) } catch { return HelperReply.encode(.invalid, "\(error)") }
        do { try executor.apply(plan) } catch { return HelperReply.encode(.failed, "\(error)") }
        return HelperReply.encode(.done, "")
    }
}
