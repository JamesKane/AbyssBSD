// SPDX-License-Identifier: BSD-2-Clause
//
// What a Finder window can show, and where it has been. A place is a folder
// of the system's, or the computer, which holds the disks and is no folder
// (filemanager-1).
//
// **Presentation only** (WINDOWSERVER-AND-SHELL §7.3): at the top of the
// startup disk only Applications, Library, System and Users are shown unless
// all files are; /home is shown as Users where there is no /Users. The paths
// are never changed.

import Foundation
#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

package enum Place: Hashable, Sendable {
    case computer
    case folder(FilePath)
}

/// Where the Finder's named places are.
package struct Places: Sendable {
    package var home: FilePath
    package var applications: FilePath
    package var root: FilePath
    /// What the startup disk is called.
    package var diskName: String
    /// Who the computer is: "Jim Midnite" gives "Jim Midnite’s Computer".
    package var userName: String

    /// /home, where there is no /Users, as told at the start: what a title
    /// uses, which is made on the main thread. Listings ask afresh.
    private let usersShownAs: FilePath?

    /// Where the top-level Applications are (ADR-0008): the first existing folder of the session's
    /// system entries in `OTO_APPLICATION_DIRS` (those outside `home`), then `/usr/local/Applications`
    /// and `/Applications` (a link to it, optionally). With none there, `/usr/local/Applications`.
    package static func applicationsFolder(home: FilePath, root: FilePath = .root,
                                           environment: [String: String],
                                           exists: (FilePath) -> Bool = { FileItem.at($0) != nil }) -> FilePath {
        var candidates: [FilePath] = []
        for entry in (environment["OTO_APPLICATION_DIRS"] ?? "").split(separator: ":") where entry.hasPrefix("/") {
            guard let path = FilePath(String(entry)), !path.isWithin(home) else { continue }
            candidates.append(path)
        }
        let local = root.appending("usr")!.appending("local")!.appending("Applications")!
        candidates += [local, root.appending("Applications")!]
        return candidates.first(where: exists) ?? local
    }

    package init(home: FilePath, applications: FilePath? = nil, root: FilePath = .root,
                 environment: [String: String] = ProcessInfo.processInfo.environment,
                 diskName: String = "Otorongo", userName: String) {
        usersShownAs = FileItem.at(root.appending("Users")!) == nil ? root.appending("home") : nil
        self.home = home
        self.applications = applications ?? Self.applicationsFolder(home: home, root: root, environment: environment)
        self.root = root
        self.diskName = diskName
        self.userName = userName
    }

    package var favorites: FilePath { home.appending("Library")!.appending("Favorites")! }
    package var trash: FilePath { home.appending(".Trash")! }
    package var desktop: FilePath { home.appending("Desktop")! }

    package var computerName: String {
        userName.isEmpty ? "Computer" : "\(userName)\u{2019}s Computer"
    }

    /// A window's title.
    package func title(_ place: Place) -> String {
        guard case .folder(let path) = place else { return computerName }
        if path == root { return diskName }
        if path == trash { return "Trash" }
        if path == usersShownAs { return "Users" }
        // By its name alone: an application's without ".app".
        return FileItem(path: path, kind: FileKind.of(mode: S_IFDIR, name: path.name)).displayName
    }

    /// The folder shown as Users at the top of the disk, where it isn't
    /// called that.
    private var shownUsers: FilePath? {
        FileItem.at(root.appending("Users")!) == nil ? root.appending("home") : nil
    }

    private static let atTheTop = ["Applications", "Library", "System", "Users"]

    /// What of `items`, the listing of `path`, is shown: not dot files, and
    /// at the top of the disk only what a Mac's has.
    package func shown(_ items: [FileItem], of path: FilePath, all: Bool) -> [FileItem] {
        guard !all else { return items }
        guard path == root else { return items.filter { !$0.isDotFile && !($0.isDesktopEntry && $0.kind != .folder) } }
        let users = shownUsers
        var out = items.filter { item in
            Self.atTheTop.contains { Array($0.utf8) == item.path.name } || item.path == users
        }
        // Applications live in /usr/local/Applications (ADR-0008): shown at the top as Applications,
        // as /home is as Users, when no Applications of the disk's own is there.
        if applications.parent != root, !out.contains(where: { $0.path.name == Array("Applications".utf8) }),
           let item = FileItem.at(applications) {
            out.append(item)
        }
        return out
    }

    /// The name shown for an item (the startup disk's top calls /home
    /// "Users").
    package func name(of item: FileItem) -> String {
        item.path == shownUsers ? "Users" : item.path == applications && item.path.parent != root ? "Applications" : item.displayName
    }

    /// The place one up: the folder holding it, and above the disk the
    /// computer.
    package func parent(of place: Place) -> Place? {
        guard case .folder(let path) = place else { return nil }
        if path == root { return .computer }
        return path.parent.map { .folder($0) }
    }
}

/// Where a window has been: Back and Forward.
package struct History: Equatable, Sendable {
    private var behind: [Place] = []
    private var ahead: [Place] = []
    package private(set) var current: Place

    /// The most a window remembers behind it.
    package static let limit = 100

    package init(_ start: Place) { current = start }

    package var canGoBack: Bool { !behind.isEmpty }
    package var canGoForward: Bool { !ahead.isEmpty }

    /// Go somewhere new, which forgets what was ahead. False if already
    /// there.
    @discardableResult
    package mutating func go(_ place: Place) -> Bool {
        guard place != current else { return false }
        behind.append(current)
        if behind.count > Self.limit { behind.removeFirst() }
        ahead = []
        current = place
        return true
    }

    @discardableResult
    package mutating func back() -> Bool {
        guard let place = behind.popLast() else { return false }
        ahead.append(current)
        current = place
        return true
    }

    @discardableResult
    package mutating func forward() -> Bool {
        guard let place = ahead.popLast() else { return false }
        behind.append(current)
        current = place
        return true
    }
}
