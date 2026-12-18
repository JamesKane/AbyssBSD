// SPDX-License-Identifier: BSD-2-Clause
//
// The login window's behaviour (PHASE6 S3), from the references `login-1` to
// `login-3`: a list of people to choose from (or one, shown alone), then that
// person's name and a password field, then "Logging In...". A wrong password
// shakes the panel and clears the field; the Restart and Shut Down buttons
// are on the first screen only.
//
// Nothing here knows how a password is checked: that is an `Authenticator`
// (PAM in the real login window), asked once for each attempt and never told
// anything the person has not typed.

import Foundation

public struct GreeterUser: Equatable, Sendable {
    public var name: String            // the account's short name
    public var fullName: String        // what the window shows
    public var uid: UInt32
    public init(name: String, fullName: String, uid: UInt32) { self.name = name; self.fullName = fullName; self.uid = uid }
}

public enum AuthResult: Equatable, Sendable {
    case accepted
    case rejected
    /// The system could not say (PAM is missing, say): not the person's fault, and not a reason to count a failure.
    case unavailable(String)
}

public protocol Authenticator: Sendable {
    func authenticate(user: String, password: String) -> AuthResult
}

public enum GreeterAction: Equatable, Sendable {
    case none
    /// Start this person's session.
    case startSession(GreeterUser)
    case restart
    case shutDown
}

public struct GreeterModel {
    public enum Screen: Equatable, Sendable {
        /// The people to choose from (one or more); `selected` is the one the keyboard is on.
        case users(selected: Int)
        case password(GreeterUser)
        case loggingIn(GreeterUser)
    }

    public private(set) var users: [GreeterUser]
    public private(set) var screen: Screen
    /// How many times in a row a password has been refused for the person on screen.
    public private(set) var failures = 0
    /// Bumped for each refusal: the view shakes the panel when it changes.
    public private(set) var shakes = 0
    public private(set) var message: String?
    public var computerName: String

    /// After this many refusals in a row the person is sent back to the list.
    public static let mostFailures = 3

    public init(users: [GreeterUser], computerName: String) {
        self.users = users
        self.computerName = computerName
        // Even one person is shown on the list first (`login-1`), with Restart and Shut Down beside it.
        screen = .users(selected: 0)
    }

    public mutating func moveSelection(by d: Int) {
        guard case .users(let i) = screen, !users.isEmpty else { return }
        screen = .users(selected: min(max(i + d, 0), users.count - 1))
    }

    public mutating func choose(_ index: Int) {
        guard case .users = screen, users.indices.contains(index) else { return }
        screen = .password(users[index])
        failures = 0
        message = nil
    }

    /// The Return key, or a click on the person's name, on the list.
    public mutating func chooseSelected() {
        if case .users(let i) = screen { choose(i) }
    }

    /// "Go Back": to the list, if there is a list.
    public mutating func goBack() {
        guard case .password = screen else { return }
        screen = .users(selected: 0)
        failures = 0
        message = nil
    }

    /// "Log In" with what was typed, checked at once. Checks the password and says what to do next.
    public mutating func logIn(password: String, using authenticator: any Authenticator) -> GreeterAction {
        guard case .password(let user) = screen, !password.isEmpty else { return .none }
        beginLogin()
        return finishLogin(authenticator.authenticate(user: user.name, password: password), user: user)
    }

    /// The password is on its way to be checked: "Logging In...".
    public mutating func beginLogin() {
        if case .password(let user) = screen { screen = .loggingIn(user) }
    }

    /// What the check said.
    public mutating func finishLogin(_ result: AuthResult, user: GreeterUser) -> GreeterAction {
        guard case .loggingIn = screen else { return .none }
        switch result {
        case .accepted:
            return .startSession(user)
        case .rejected:
            failures += 1
            shakes += 1
            message = "Login incorrect"
            screen = failures >= Self.mostFailures ? .users(selected: 0) : .password(user)
            if case .users = screen { failures = 0 }
            return .none
        case .unavailable(let why):
            message = why
            screen = .password(user)
            return .none
        }
    }

    /// Whether the buttons of the first screen are shown.
    public var showsPowerButtons: Bool {
        if case .users = screen { return true }
        return false
    }

    public func power(_ a: GreeterAction) -> GreeterAction { showsPowerButtons ? a : .none }
}

/// The people the login window lists, read from the account database's text (bytes, never String-parsed per field
/// beyond the name): a line is `name:x:uid:gid:gecos:home:shell`. Accounts below `firstUID`, and those whose shell
/// refuses logins, are system accounts and left out.
public enum UserList {
    public static let firstUID: UInt32 = 1000

    public static func parse(passwd: [UInt8]) -> [GreeterUser] {
        var out: [GreeterUser] = []
        for line in passwd.split(separator: UInt8(ascii: "\n"), omittingEmptySubsequences: true) {
            if line.first == UInt8(ascii: "#") { continue }
            let f = line.split(separator: UInt8(ascii: ":"), maxSplits: 6, omittingEmptySubsequences: false)
            guard f.count >= 7, let uid = UInt32(String(decoding: f[2], as: UTF8.self)), uid >= firstUID, uid < 60000 else { continue }
            let shell = String(decoding: f[6], as: UTF8.self)
            if shell.hasSuffix("/nologin") || shell.hasSuffix("/false") || shell.isEmpty { continue }
            let name = String(decoding: f[0], as: UTF8.self)
            guard !name.isEmpty else { continue }
            // The GECOS field's first comma-separated part is the full name.
            let gecos = f[4].split(separator: UInt8(ascii: ","), maxSplits: 1, omittingEmptySubsequences: false).first.map { String(decoding: $0, as: UTF8.self) } ?? ""
            out.append(GreeterUser(name: name, fullName: gecos.isEmpty ? name : gecos, uid: uid))
        }
        return out
    }
}
