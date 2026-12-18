// SPDX-License-Identifier: BSD-2-Clause
//
// The screen lock's behaviour (PHASE6 S3). Someone types their password and
// presses Return; the answer comes back later (PAM refuses slowly on purpose).
// The model keeps what was typed as characters, shows only how many, and
// forgets it on a refusal and on an answer. It does not know how a password
// is checked.

import Foundation

public struct LockModel: Equatable, Sendable {
    public enum State: Equatable, Sendable {
        case waiting
        case checking
        /// The last attempt was refused (or the system could not check): the message says which.
        case refused(String)
        case unlocked
    }

    public private(set) var typed: [Character] = []
    public private(set) var state: State = .waiting
    /// Bumped for every refusal: the view shakes when it changes.
    public private(set) var refusals = 0
    public static let longest = 128

    public init() {}

    public var dots: Int { typed.count }

    public mutating func type(_ text: String) {
        guard state != .checking, state != .unlocked else { return }
        for ch in text where !ch.isNewline && ch != "\u{7f}" && ch != "\u{8}" && !ch.unicodeScalars.contains(where: { $0.value < 0x20 }) {
            if typed.count < Self.longest { typed.append(ch) }
        }
        if case .refused = state { state = .waiting }
    }

    public mutating func backspace() {
        guard state != .checking, state != .unlocked, !typed.isEmpty else { return }
        typed.removeLast()
        if case .refused = state { state = .waiting }
    }

    /// Escape clears the field.
    public mutating func clear() {
        guard state != .checking, state != .unlocked else { return }
        typed.removeAll()
        if case .refused = state { state = .waiting }
    }

    /// Return: the password to check, or nil when there is nothing to check (empty, or already checking).
    public mutating func submit() -> String? {
        guard state != .checking, state != .unlocked, !typed.isEmpty else { return nil }
        let password = String(typed)
        typed.removeAll()
        state = .checking
        return password
    }

    public enum Answer: Equatable, Sendable { case accepted, rejected, unavailable(String) }

    public mutating func answered(_ answer: Answer) {
        guard state == .checking else { return }
        switch answer {
        case .accepted: state = .unlocked
        case .rejected: refusals += 1; state = .refused("Incorrect password")
        case .unavailable(let why): state = .refused(why)
        }
    }
}
