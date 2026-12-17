// SPDX-License-Identifier: BSD-2-Clause
//
// What the Dock shows (PHASE4 S3.6): the applications kept in it, then those
// that run and aren't, a separator, and the Trash. Which application a
// running one is comes from `lsd`, by its process: never by its app id,
// which any program may claim.

import WaylandClient

/// What `lsd` says an application is.
package struct DockApplication: Equatable, Sendable {
    package var identifier: String
    package var name: String
    /// An icon file, or what a port's entry names, "" for none.
    package var icon: String

    package init(identifier: String, name: String, icon: String = "") {
        self.identifier = identifier; self.name = name; self.icon = icon
    }
}

package struct DockTile: Equatable, Sendable {
    package enum Kind: Equatable, Sendable {
        case application, trash
        /// A minimised window, by the WindowServer's number for it.
        case minimized(window: UInt32)
    }

    package var kind: Kind
    package var name: String
    /// "" when `lsd` knows no application for it.
    package var identifier: String
    package var icon: String
    package var isKept: Bool
    /// The WindowServer's number while it runs.
    package var app: UInt32?
    package var processID: Int32
    package var isHidden: Bool

    package init(kind: Kind, name: String, identifier: String, icon: String, isKept: Bool, app: UInt32?,
                 processID: Int32, isHidden: Bool) {
        self.kind = kind; self.name = name; self.identifier = identifier; self.icon = icon
        self.isKept = isKept; self.app = app; self.processID = processID; self.isHidden = isHidden
    }

    /// Its windows, for its menu.
    package var windows: [ShellWindow] = []

    package var isRunning: Bool { app != nil }

    package static let trash = DockTile(kind: .trash, name: "Trash", identifier: "", icon: "", isKept: true,
                                        app: nil, processID: 0, isHidden: false)
}

/// The Finder's bundle identifier: its tile is the first, always there.
package let finderIdentifier = "com.otorongo.finder"

/// The Dock's applications, in the order shown.
package struct DockModel: Equatable, Sendable {
    /// Those kept in the Dock, in their order.
    package var kept: [DockApplication] = []
    /// Everything running, as last told.
    private var running: [ShellApplication] = []
    /// What each running application is, by process; nil is "not known".
    private var identities: [Int32: DockApplication?] = [:]
    /// The order applications that aren't kept first appeared in.
    private var arrivals: [UInt32] = []
    /// The minimised windows, in the order they were minimised.
    private var minimized: [UInt32] = []

    package init(kept: [DockApplication] = []) {
        self.kept = kept
    }

    /// Keep an application in the Dock, at the end of those kept, or stop.
    package mutating func keep(_ application: DockApplication, _ kept: Bool) {
        let there = self.kept.contains { $0.identifier == application.identifier }
        if kept, !there { self.kept.append(application) }
        if !kept, application.identifier != finderIdentifier {
            self.kept.removeAll { $0.identifier == application.identifier }
        }
    }

    /// Move a kept application to place `index` among those kept (a drag in the Dock). The Finder stays first, and
    /// nothing goes before it. False when nothing moved.
    @discardableResult
    package mutating func move(_ identifier: String, toKeptIndex index: Int) -> Bool {
        guard identifier != finderIdentifier, let from = kept.firstIndex(where: { $0.identifier == identifier }) else { return false }
        let floor = kept.first?.identifier == finderIdentifier ? 1 : 0
        let to = min(max(index, floor), kept.count - 1)
        guard to != from else { return false }
        kept.insert(kept.remove(at: from), at: to)
        return true
    }

    /// The running applications changed. The processes still to be asked
    /// about are returned.
    package mutating func running(_ list: [ShellApplication]) -> [Int32] {
        running = list
        let down = list.flatMap { $0.windows.filter(\.isMinimized).map(\.id) }
        minimized.removeAll { !down.contains($0) }
        minimized += down.filter { !minimized.contains($0) }
        let apps = Set(list.map(\.app))
        arrivals.removeAll { !apps.contains($0) }
        // New ones join at the end, lowest number (oldest) first.
        arrivals += apps.subtracting(arrivals).sorted()
        let processes = Set(list.map(\.processID))
        identities = identities.filter { processes.contains($0.key) }
        return list.map(\.processID).filter { $0 > 0 && identities[$0] == nil }
    }

    /// `lsd` has answered about `process`.
    package mutating func identified(_ process: Int32, as application: DockApplication?) {
        guard running.contains(where: { $0.processID == process }) else { return }
        identities[process] = .some(application)
    }

    package var tiles: [DockTile] {
        var out = kept.map {
            DockTile(kind: .application, name: $0.name, identifier: $0.identifier, icon: $0.icon, isKept: true,
                     app: nil, processID: 0, isHidden: false)
        }
        for app in arrivals {
            guard let said = running.first(where: { $0.app == app }) else { continue }
            let known = identities[said.processID] ?? nil
            // Not shown until `lsd` has said: it may be one that is kept.
            if said.processID > 0, identities[said.processID] == nil { continue }
            if let known, let i = out.firstIndex(where: { $0.identifier == known.identifier }) {
                // A second process of one application joins its tile.
                if out[i].app == nil {
                    out[i].app = said.app
                    out[i].processID = said.processID
                    out[i].isHidden = said.isHidden
                }
                out[i].windows += said.windows
                continue
            }
            let name = known?.name ?? said.windows.first.map(\.title).flatMap { $0.isEmpty ? nil : $0 }
                ?? said.appID
            out.append(DockTile(kind: .application, name: name, identifier: known?.identifier ?? "",
                                icon: known?.icon ?? "", isKept: false, app: said.app,
                                processID: said.processID, isHidden: said.isHidden))
            out[out.count - 1].windows = said.windows
        }
        // After the separator, an icon for each minimised window: its
        // application's. (Jaguar showed the window's own picture: D5 puts
        // that in Phase 6.)
        let windows: [DockTile] = minimized.compactMap { id in
            guard let owner = running.first(where: { $0.windows.contains { $0.id == id } }),
                  let window = owner.windows.first(where: { $0.id == id }) else { return nil }
            let known = identities[owner.processID] ?? nil
            return DockTile(kind: .minimized(window: id), name: window.title.isEmpty ? owner.appID : window.title,
                            identifier: known?.identifier ?? "", icon: known?.icon ?? "", isKept: false, app: nil,
                            processID: owner.processID, isHidden: false)
        }
        return out + windows + [.trash]
    }
}
