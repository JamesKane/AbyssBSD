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

/// A port's application: it has no bundle, and is shown among the
/// applications all the same.
package struct PortApplication: Equatable, Sendable {
    package var name: String
    /// Its desktop entry's, which opens it.
    package var path: FilePath

    package init(name: String, path: FilePath) {
        self.name = name; self.path = path
    }
}

@MainActor
package protocol FinderSystem: AnyObject {
    /// The ports, as last learnt.
    var ports: [PortApplication] { get }
    /// Learn them again; `then` is called when they have changed.
    func refreshPorts(then: @escaping @MainActor () -> Void)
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
    /// What opening does; the Finder gives it.
    package var opener: (FileItem) -> Void = { _ in }
    /// What there is to open that has no bundle; the Finder gives it
    /// (`lsd`'s list). Called off the main thread.
    package var listPorts: @Sendable () -> [PortApplication]? = { nil }
    package private(set) var ports: [PortApplication] = []
    private var listing = false
    private var waiting: [@MainActor () -> Void] = []

    package init(places: Places) { self.places = places }

    package func refreshPorts(then: @escaping @MainActor () -> Void) {
        waiting.append(then)
        guard !listing else { return }
        listing = true
        // Off the main thread, which a slow answer mustn't stop; back to
        // this thread's run loop.
        nonisolated(unsafe) let loop = RunLoop.current
        let list = listPorts
        Thread.detachNewThread { [weak self] in
            let found = list()
            loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.listing = false
                    let waiting = self.waiting
                    self.waiting = []
                    guard let found, found != self.ports else { return }
                    self.ports = found
                    for then in waiting { then() }
                }
            }, forMode: .common)
        }
    }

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
