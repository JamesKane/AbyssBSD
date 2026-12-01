// SPDX-License-Identifier: BSD-2-Clause
//
// What `notifyd` decides (PHASE4 S4.3, D9): who hears of a notification, and
// whether its poster may post it yet. No sockets, and time is given.

@_spi(Otorongo) import OtoIPC

public typealias ClientID = Int

/// **Proposed.**
public struct NotifyLimits: Sendable {
    /// The most names one connection may watch.
    public var names = 1024
    /// Posts a second a connection may keep up, and at once.
    public var rate = 200.0
    public var burst = 400.0
    public init() {}
}

public struct NotifyCore {
    private struct Client {
        var names: Set<String> = []
        /// Watches of every name, counted as names are.
        var all = false
        var allowance: Double
        var since: ContinuousClock.Instant
    }

    private var clients: [ClientID: Client] = [:]
    private let limits: NotifyLimits
    /// Posts dropped for coming too fast.
    public private(set) var dropped = 0

    public init(limits: NotifyLimits = .init()) { self.limits = limits }

    public mutating func opened(_ id: ClientID, now: ContinuousClock.Instant = .now) {
        clients[id] = Client(allowance: limits.burst, since: now)
    }

    public mutating func closed(_ id: ClientID) { clients[id] = nil }

    /// Watch a name, or every name with nil. False when it has too many.
    public mutating func watch(_ id: ClientID, _ name: String?) -> Bool {
        guard clients[id] != nil else { return false }
        guard let name else {
            clients[id]!.all = true
            return true
        }
        if !clients[id]!.names.contains(name), clients[id]!.names.count >= limits.names { return false }
        clients[id]!.names.insert(name)
        return true
    }

    public mutating func unwatch(_ id: ClientID, _ name: String?) {
        if let name { clients[id]?.names.remove(name) } else { clients[id]?.all = false }
    }

    /// Who hears of `name`, posted by `id`: none when it posts too fast.
    public mutating func post(_ id: ClientID, name: String, now: ContinuousClock.Instant = .now) -> [ClientID] {
        guard var poster = clients[id] else { return [] }
        let passed = poster.since.duration(to: now).components
        let seconds = Double(passed.seconds) + Double(passed.attoseconds) / 1e18
        poster.allowance = min(limits.burst, poster.allowance + max(0, seconds) * limits.rate)
        poster.since = max(poster.since, now)
        let may = poster.allowance >= 1
        if may { poster.allowance -= 1 }
        clients[id] = poster
        guard may else {
            dropped += 1
            return []
        }
        return clients.filter { $0.value.all || $0.value.names.contains(name) }.keys.sorted()
    }
}
