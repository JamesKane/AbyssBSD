// SPDX-License-Identifier: BSD-2-Clause
//
// Running a step list, and `abyss-install --serve`'s decisions
// (docs/system/installer.md §4.6): who may ask, what each request does, one install
// at a time. The steps themselves are run by a `StepRunner` (processes and
// files in `abyss-install`, a recording one in tests), so everything here is
// tested without a disk.

import Synchronization

/// What running one step came to.
public enum StepOutcome: Sendable, Equatable {
    case ok
    /// It failed; what it printed (both streams), or why it could not run.
    case failed(String)
}

/// Runs one step. `abyss-install`'s runs processes and writes files.
public protocol StepRunner: Sendable {
    func run(_ step: Step) -> StepOutcome
}

/// How much of a failed step's output is reported: its end, where the error is.
public let failureOutputBytes = 4096

/// Runs `steps` in order, reporting each as it starts, and stops at the first
/// that fails, unless its failure is ignored (`Step.failureIgnored`). The final event is `done` or `failed`. A step's secret input
/// (the password hash, or the disk's passphrase) is taken out of anything it printed before that
/// is reported, with or without its line's end: it must never be shown (§4.5).
public func execute(_ steps: [Step], device: String, with runner: some StepRunner,
                    report: (Event) -> Void) -> Event {
    for (i, step) in steps.enumerated() {
        report(.step(index: i, count: steps.count, purpose: step.purpose))
        if case .failed(let output) = runner.run(step), !step.failureIgnored {
            var text = output
            if case .run(_, let input?) = step.action, let secret = String(validating: input.bytes, as: UTF8.self) {
                let line = secret.hasSuffix("\n") ? String(secret.dropLast()) : secret
                if !line.isEmpty { text = text.replacing(line, with: "<secret>") }
            }
            let end = String(decoding: Array(text.utf8).suffix(failureOutputBytes), as: UTF8.self)
            return .failed(index: i, purpose: step.purpose, output: end)
        }
    }
    return .done(device: device)
}

/// Who may ask: root, or the live session's user (`abyss_install_user`).
public struct CallerPolicy: Sendable, Equatable {
    public var permittedUID: UInt32?
    public init(permittedUID: UInt32?) { self.permittedUID = permittedUID }
    public func permits(uid: UInt32) -> Bool { uid == 0 || uid == permittedUID }
}

public final class InstallServer: Sendable {
    public let policy: CallerPolicy
    /// The machine as it is now, taken afresh for each request; a sentence when
    /// its facts cannot be read.
    let machine: @Sendable () -> Result<Machine, Refusal>
    let runner: any StepRunner
    /// Restarts the computer (`shutdown -r now`); tests record it.
    let restart: @Sendable () -> Void
    private let installing = Mutex(false)
    /// Whether an install has finished, which Restart waits for.
    private let installed = Mutex(false)

    public init(policy: CallerPolicy, machine: @escaping @Sendable () -> Result<Machine, Refusal>,
                runner: any StepRunner, restart: @escaping @Sendable () -> Void) {
        self.policy = policy; self.machine = machine; self.runner = runner; self.restart = restart
    }

    /// One request from the peer `callerUID` (as the kernel reports it), and its
    /// answers through `send`, the last of them final.
    public func serve(request: [UInt8], callerUID: UInt32, send: (Event) -> Void) {
        // The caller is checked before the request is even read.
        guard policy.permits(uid: callerUID) else { return send(.notPermitted) }
        let r: Request
        do { r = try Request(decoding: request) } catch { return send(.invalid(error.description)) }
        if r == .restart {
            guard installed.withLock({ $0 }) else { return send(.refused("Nothing has been installed yet.")) }
            send(.restarting)
            return restart()
        }
        let m: Machine
        switch machine() {
        case .failure(let why): return send(.refused(why.description))
        case .success(let now): m = now
        }
        switch r {
        case .machine:
            send(.machine(MachineFacts(m)))
        case .check(let plan):
            switch compile(plan, on: m) {
            case .failure(let why): send(.refused(why.description))
            case .success(let steps): send(.steps(steps.map(\.purpose)))
            }
        case .install(let plan):
            let started = installing.withLock { busy in
                if busy { return false }
                busy = true
                return true
            }
            guard started else { return send(.busy) }
            defer { installing.withLock { $0 = false } }
            switch compile(plan, on: m) {
            case .failure(let why): send(.refused(why.description))
            case .success(let steps):
                let end = execute(steps, device: plan.disk.device, with: runner, report: send)
                if case .done = end { installed.withLock { $0 = true } }
                send(end)
            }
        case .restart:
            break
        }
    }
}
