// SPDX-License-Identifier: BSD-2-Clause
//
// What a Finder window asks of the system, so that the tests and the
// reference scenes can speak for it.

import Foundation

/// A disk, or what stands beside the disks in the computer's window.
package struct Volume: Equatable, Sendable {
    package var name: String
    /// A theme icon's name.
    package var icon: String
    /// Where it opens; nil for what can't be opened.
    package var path: FilePath?

    package init(name: String, icon: String, path: FilePath?) {
        self.name = name; self.icon = icon; self.path = path
    }
}

@MainActor
package protocol FinderSystem: AnyObject {
    var places: Places { get }
    var volumes: [Volume] { get }
    func listing(_ path: FilePath) throws(FolderListing.Failure) -> FolderListing
    func item(at path: FilePath) -> FileItem?
    func freeSpace(at path: FilePath) -> Int64?
    var now: Date { get }
    var calendar: Calendar { get }
    /// Open what isn't a folder to look into: an application, a document.
    func open(_ item: FileItem)
}

/// The session's own.
@MainActor
package final class LocalSystem: FinderSystem {
    package let places: Places
    /// What opening does; the Finder gives it (`lsd`).
    package var opener: (FileItem) -> Void = { _ in }

    package init(places: Places) { self.places = places }

    package var volumes: [Volume] {
        [Volume(name: places.diskName, icon: "icon.disk", path: places.root)]
    }

    package func listing(_ path: FilePath) throws(FolderListing.Failure) -> FolderListing {
        try FolderListing.read(path)
    }
    package func item(at path: FilePath) -> FileItem? { FileItem.at(path) }
    package func freeSpace(at path: FilePath) -> Int64? { FolderListing.freeSpace(at: path) }
    package var now: Date { Date() }
    package var calendar: Calendar { Calendar.current }
    package func open(_ item: FileItem) { opener(item) }
}
