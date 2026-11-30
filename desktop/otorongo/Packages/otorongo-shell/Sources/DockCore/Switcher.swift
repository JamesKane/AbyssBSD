// SPDX-License-Identifier: BSD-2-Clause
//
// ⌘-Tab (PHASE4 S3.7, D4). Jaguar had no switcher of its own: ⌘-Tab moved a
// highlight along the Dock's running applications, and Panther brought the
// floating one. That, and that the first press takes the application used
// before and later ones go in the Dock's order, is from summaries of web
// pages that couldn't be read: refcheck/command-tab.md.

/// Which application a switching has chosen.
package struct Switcher: Equatable, Sendable {
    /// Applications by when they were last in front, the latest first.
    private var recent: [UInt32] = []
    /// The chosen one while switching.
    package private(set) var selection: UInt32?

    package init() {}

    package mutating func inFront(_ app: UInt32) {
        guard app != 0 else { return }
        recent.removeAll { $0 == app }
        recent.insert(app, at: 0)
    }

    /// ⌘-Tab (or with ⇧) over the running applications, in the Dock's order.
    package mutating func step(forward: Bool, running: [UInt32]) {
        guard !running.isEmpty else { selection = nil; return }
        recent.removeAll { !running.contains($0) }
        if selection == nil, forward {
            // The one used before the one in front.
            if let before = recent.dropFirst().first { selection = before; return }
        }
        let from = selection ?? recent.first ?? running[0]
        let i = running.firstIndex(of: from) ?? 0
        selection = running[(i + (forward ? 1 : running.count - 1)) % running.count]
    }

    /// The switching is over: what to activate, if anything.
    package mutating func end(cancelled: Bool) -> UInt32? {
        defer { selection = nil }
        return cancelled ? nil : selection
    }
}
