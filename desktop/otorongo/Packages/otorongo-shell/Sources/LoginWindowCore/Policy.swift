// SPDX-License-Identifier: BSD-2-Clause
//
// The parts of session supervision that are decisions rather than system
// calls, kept pure so they are tested without spawning anything. From ADE's
// `anchor` (e329b0c2^, Policy.swift), relicensed BSD-2-Clause by the owner.

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

/// What to do when a supervised child exits.
///
/// A child that dies comes back, which is what a supervisor is for; one that
/// dies again and again straight away is broken, and respawning it forever
/// only fills the log. A run that lasted a while clears the streak, so a
/// child that worked for an hour and then crashed gets the full budget again.
@_spi(Otorongo)
public struct RestartPolicy: Equatable, Sendable {
    /// Give up after this many failures in a row.
    public let maxConsecutiveFailures: Int
    /// A run at least this long counts as healthy and resets the streak.
    public let healthyRunSeconds: Double

    public init(maxConsecutiveFailures: Int = 5, healthyRunSeconds: Double = 5) {
        self.maxConsecutiveFailures = maxConsecutiveFailures
        self.healthyRunSeconds = healthyRunSeconds
    }

    public enum Decision: Equatable, Sendable {
        /// Start it again; the streak including this exit.
        case restart(consecutiveFailures: Int)
        /// Stop trying: the component is disabled, and the session goes on.
        case giveUp(consecutiveFailures: Int)
    }

    /// Decide from how long this run lasted and the failures before it.
    public func decide(ranFor: Double, previousFailures: Int) -> Decision {
        let failures = ranFor >= healthyRunSeconds ? 1 : previousFailures + 1
        return failures > maxConsecutiveFailures
            ? .giveUp(consecutiveFailures: failures)
            : .restart(consecutiveFailures: failures)
    }
}

/// One process the session starts and keeps running.
@_spi(Otorongo)
public struct ComponentSpec: Equatable, Sendable {
    /// A short name, for the journal and the control service's status.
    public let name: String
    /// The command; `argv[0]` is resolved through `$PATH` before the fork.
    public let argv: [String]
    /// Environment entries over the session's.
    public let environment: [String: String]
    /// A shell process: it gets its own connection to the WindowServer's
    /// privileged socket as descriptor 3, named by `WAYLAND_SOCKET`.
    public let privileged: Bool
    /// A service: the system name `bootstrapd` lets it claim, through the
    /// connection loginwindow grants it, named by `OTO_BOOTSTRAP_FD`. A
    /// component may be a shell process, a service or both.
    public let serviceName: String?

    /// A service started when it is first looked up, and again when looked
    /// up after it exits (PHASE4 S4.4). It has a `serviceName`, and isn't a
    /// shell process.
    public let onDemand: Bool

    /// A shell process started only when the control socket asks for it (`lock`, PHASE6 S3), and not started
    /// again when it exits, whatever its status: the screen lock exits 0 once the right password is typed.
    /// It is privileged and names no service.
    public let onRequest: Bool

    /// Where a service's grant arrives: 3, or 4 for a shell process too,
    /// whose privileged connection is 3.
    public var grantDescriptor: Int? { serviceName == nil ? nil : (privileged ? 4 : 3) }

    public init(name: String, argv: [String], environment: [String: String] = [:], privileged: Bool = false,
                serviceName: String? = nil, onDemand: Bool = false, onRequest: Bool = false) {
        precondition(!onDemand || (serviceName != nil && !privileged), "only an ordinary service starts on demand")
        precondition(!onRequest || (privileged && serviceName == nil && !onDemand), "only a plain shell process starts on request")
        self.name = name; self.argv = argv; self.environment = environment; self.privileged = privileged
        self.serviceName = serviceName
        self.onDemand = onDemand
        self.onRequest = onRequest
    }
}

/// A monotonic clock, so a wall-clock change can't make a run look negative.
@_spi(Otorongo)
public func monotonicSeconds() -> Double {
    var ts = timespec()
    unsafe clock_gettime(CLOCK_MONOTONIC, &ts)
    return Double(ts.tv_sec) + Double(ts.tv_nsec) / 1_000_000_000
}

/// What the greeter said, read from the bytes it printed (PHASE6 S3): one line, `session NAME`, `restart` or
/// `shutdown`. Anything else, and an empty output (the greeter crashed), is not an answer.
@_spi(Otorongo)
public enum GreeterAnswer: Equatable, Sendable {
    case session(String)
    case restart
    case shutDown

    public static func parse(_ bytes: [UInt8]) -> GreeterAnswer? {
        guard let line = bytes.split(separator: UInt8(ascii: "\n")).first else { return nil }
        if Array(line) == Array("restart".utf8) { return .restart }
        if Array(line) == Array("shutdown".utf8) { return .shutDown }
        let prefix = Array("session ".utf8)
        guard line.count > prefix.count, Array(line.prefix(prefix.count)) == prefix else { return nil }
        let name = Array(line.dropFirst(prefix.count))
        // A login name is printable ASCII without spaces or slashes.
        guard name.count <= 64, name.allSatisfy({ $0 > 0x20 && $0 < 0x7f && $0 != UInt8(ascii: "/") }) else { return nil }
        return .session(String(decoding: name, as: UTF8.self))
    }
}

/// How a loginwindow's run ended, which says what comes next (`--relogin`).
@_spi(Otorongo)
public enum SessionEnding: Sendable, Equatable {
    /// The person logged out.
    case loggedOut
    /// A session that was up went by itself: its WindowServer or bootstrapd exited.
    case died
    /// A signal: whoever runs loginwindow wants it gone.
    case stopped
    /// The session never came up.
    case failed
    /// The login window's buttons, and the system menu's items.
    case restart, shutDown

    /// Whether the login window comes back. A session that logs itself in and dies young would do so for ever.
    public func startsOver(upFor seconds: Double, autologin: Bool) -> Bool {
        switch self {
        case .loggedOut: return true
        case .died: return !autologin || seconds >= 10
        case .stopped, .failed, .restart, .shutDown: return false
        }
    }
}
