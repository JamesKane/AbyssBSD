// SPDX-License-Identifier: BSD-2-Clause
//
// What a window shows at a place: its entries, in order.

/// One thing a window shows.
package struct Entry: Equatable, Sendable {
    /// What opening it does.
    package enum Target: Equatable, Sendable {
        case file(FileItem)
        /// A disk in the computer's window.
        case volume(Volume)
    }

    package var name: String
    package var icon: String
    package var target: Target
    /// Where its icon was put, where this is shown; nil for a place in the
    /// order.
    package var place: IconPlace?

    package var item: FileItem? {
        if case .file(let item) = target { return item }
        return nil
    }

    /// The same thing as `other`, though it may have changed.
    package func isSame(as other: Entry) -> Bool {
        switch (target, other.target) {
        case (.file(let a), .file(let b)): a.path == b.path
        case (.volume(let a), .volume(let b)): a.name == b.name && a.path == b.path
        default: false
        }
    }

    package static func icon(for item: FileItem) -> String {
        switch item.kind {
        case .folder, .package: "icon.folder"
        case .application: "icon.application"
        case .document, .special: "icon.document"
        }
    }
}

@MainActor
package struct Content {
    package var entries: [Entry] = []
    /// More was there than is listed.
    package var isCut = false
    /// Why nothing is shown, when the folder couldn't be read.
    package var failure: String?

    /// What `system` has at `place`.
    package static func of(_ place: Place, in system: any FinderSystem, order: SortOrder, all: Bool) -> Content {
        let places = system.places
        guard case .folder(let path) = place else {
            let entries = system.volumes.map { Entry(name: $0.name, icon: $0.icon, target: .volume($0)) }
            return Content(entries: entries)
        }
        if path == places.trash {
            // Every trash's things together: the person's, and each volume's.
            let items = order.sorted(system.trashSeen.contents.compactMap { system.item(at: $0) })
            return Content(entries: items.map { Entry(name: $0.displayName, icon: icon($0), target: .file($0)) })
        }
        do {
            let listing = try system.listing(path)
            var there = places.shown(listing.items, of: path, all: all)
            if path == places.applications { there += ports(beside: there, in: system) }
            let items = order.sorted(there)
            let put = system.iconPlaces(of: items.map(\.path), in: path, on: .window)
            let entries = items.map {
                Entry(name: places.name(of: $0), icon: icon($0), target: .file($0), place: put[$0.path])
            }
            return Content(entries: entries, isCut: listing.isCut)
        } catch {
            return Content(failure: "The folder couldn\u{2019}t be read.")
        }
    }

    /// The ports as applications among `items`: those no bundle there is
    /// already called after.
    private static func ports(beside items: [FileItem], in system: any FinderSystem) -> [FileItem] {
        let taken = Set(items.map { $0.displayName.lowercased() })
        return system.ports.filter { !taken.contains($0.name.lowercased()) }.map {
            FileItem(path: $0.path, kind: .application, modified: system.item(at: $0.path)?.modified ?? 0,
                     title: $0.name)
        }
    }

    private static func icon(_ item: FileItem) -> String { Entry.icon(for: item) }
}
