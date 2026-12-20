// SPDX-License-Identifier: BSD-2-Clause
//
// `auth-helper`'s decision (docs/AUTH-HELPER.md): one request record in, one reply record out, and what to log. The
// root daemon runs this in a child process per connection; here it is only bytes, a checker and a user directory, so
// that tests need no PAM, no root and no accounts.
//
// Rules, in the order they are applied: the request must decode inside its limits; the PAM service must be exactly
// `otorongo`; the user name must be plausible and exist (a name that does not is *denied*, like a wrong password, after
// the same delay, so the answer does not say which names are accounts); then PAM decides (authentication and account).
// A refusal waits `failureDelay` before the reply. The password is wiped when the request is done, and never reaches a
// reply, a log line or an error.

@_spi(Otorongo) import OtoPlatform

/// Whether a user's account exists.
public protocol UserDirectory: Sendable {
    func exists(_ name: String) -> Bool
}

/// The PAM conversation: what the root process asks of the system.
@_spi(Otorongo) public protocol PasswordChecker: Sendable {
    func check(service: String, user: String, password: String) -> PAM.Result
}

/// What happened, for the log. Never carries a password.
public enum AuthOutcome: Equatable, Sendable {
    case accepted(user: String)
    case denied(user: String, why: String)
    case refused(why: String)
}

@_spi(Otorongo) public struct AuthHelper: Sendable {
    public var checker: any PasswordChecker
    public var users: any UserDirectory
    /// Called before every refusal is answered.
    public var failureDelay: @Sendable () -> Void

    public init(checker: any PasswordChecker, users: any UserDirectory, failureDelay: @escaping @Sendable () -> Void) {
        self.checker = checker; self.users = users; self.failureDelay = failureDelay
    }

    public func handle(record: [UInt8]) -> (reply: [UInt8], outcome: AuthOutcome) {
        var request: AuthWire.Request
        do { request = try AuthWire.decode(record) } catch {
            return (AuthWire.encodeReply(.error, "malformed request"), .refused(why: "malformed request"))
        }
        defer { request.wipe() }
        guard request.service == Array(AuthWire.service.utf8) else {
            return (AuthWire.encodeReply(.error, "service not allowed"), .refused(why: "service not allowed"))
        }
        guard AuthWire.isPlausibleUserName(request.user) else {
            failureDelay()
            return (AuthWire.encodeReply(.denied), .denied(user: "?", why: "not a user name"))
        }
        let name = String(decoding: request.user, as: UTF8.self)
        guard users.exists(name) else {
            failureDelay()
            return (AuthWire.encodeReply(.denied), .denied(user: name, why: "no such user"))
        }
        // PAM wants a C string: this copy is the one `Result` never sees, and it ends with this scope.
        var password = request.password
        defer { AuthWire.wipe(&password) }
        let result = checker.check(service: AuthWire.service, user: name, password: String(decoding: password, as: UTF8.self))
        switch result {
        case .accepted:
            return (AuthWire.encodeReply(.accepted), .accepted(user: name))
        case .rejected:
            failureDelay()
            return (AuthWire.encodeReply(.denied), .denied(user: name, why: "refused by PAM"))
        case .unavailable:
            // PAM's own text says nothing the person needs; the log has the fact.
            return (AuthWire.encodeReply(.error, "authentication is unavailable"), .refused(why: "PAM unavailable"))
        }
    }
}
