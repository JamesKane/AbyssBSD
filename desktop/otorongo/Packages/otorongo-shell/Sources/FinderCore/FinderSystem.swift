// SPDX-License-Identifier: BSD-2-Clause
//
// What a Finder window asks of the system, so that the tests and the
// reference scenes can speak for it.

import Foundation

#if canImport(Glibc)
import Glibc
#endif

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
    var trash: Trash { get }
    /// Where those of `files`, all in `folder`, had their icons put.
    func iconPlaces(of files: [FilePath], in folder: FilePath, on surface: IconSurface) -> [FilePath: IconPlace]
    /// Remember where icons were put, off this thread; `then` hears how many
    /// could be kept nowhere.
    func setIconPlaces(_ places: [(FilePath, IconPlace)], on surface: IconSurface,
                       then: @escaping @MainActor (Int) -> Void)
    /// The Trash as last looked at. Nothing is asked of a disk to read it, so
    /// that a hung volume can't stop what only asks what is in the Trash.
    var trashSeen: Trash.Seen { get }
    /// Look again, off this thread; `then` hears, if it has changed.
    func lookAtTrash(then: @escaping @MainActor () -> Void)
    /// The volume `path` is on; `following` a link to where it leads.
    func device(of path: FilePath, following: Bool) -> UInt64?
    /// Do something to files, off this thread; `then` hears what came of it,
    /// on it.
    func perform(_ work: @escaping @Sendable () -> FileResult, then: @escaping @MainActor (FileResult) -> Void)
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
    package let trash: Trash
    private let metadata = Metadata()

    package func iconPlaces(of files: [FilePath], in folder: FilePath,
                            on surface: IconSurface) -> [FilePath: IconPlace] {
        metadata.places(of: files, in: folder, on: surface)
    }

    package func setIconPlaces(_ places: [(FilePath, IconPlace)], on surface: IconSurface,
                               then: @escaping @MainActor (Int) -> Void) {
        let metadata = metadata
        perform({ FileResult(made: metadata.put(places, on: surface), problem: nil) }) { then($0.made.count) }
    }

    private var seen: Trash.Seen?
    package var trashSeen: Trash.Seen { seen ?? trash.unlooked }
    /// A look is under way, and another has been asked for since it began. A
    /// hung volume leaves one under way, and no more are started.
    private var looking = false, lookAgain = false

    package func lookAtTrash(then: @escaping @MainActor () -> Void) {
        let trash = trash
        if worksAtOnce {
            let found = trash.look()
            guard found != seen else { return }
            seen = found
            return then()
        }
        guard !looking else {
            lookAgain = true
            return
        }
        looking = true
        nonisolated(unsafe) let loop = RunLoop.current
        nonisolated(unsafe) let heard: @MainActor (Trash.Seen) -> Void = { [weak self] found in
            guard let self else { return }
            self.looking = false
            let changed = found != self.seen
            self.seen = found
            if self.lookAgain {
                self.lookAgain = false
                self.lookAtTrash(then: then)
            }
            if changed { then() }
        }
        // Not under the operations' lock: neither waits for the other.
        Thread.detachNewThread {
            let found = trash.look()
            loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { heard(found) }
            }, forMode: .common)
        }
    }
    /// File work on this thread, at once (tests).
    package var worksAtOnce = false
    /// What opening does; the Finder gives it.
    package var opener: (FileItem) -> Void = { _ in }
    /// What there is to open that has no bundle; the Finder gives it
    /// (`lsd`'s list). Called off the main thread.
    package var listPorts: @Sendable () -> [PortApplication]? = { nil }
    package private(set) var ports: [PortApplication] = []
    private var listing = false
    private var waiting: [@MainActor () -> Void] = []

    package init(places: Places, trash: Trash) {
        self.places = places
        self.trash = trash
    }

    package func device(of path: FilePath, following: Bool) -> UInt64? {
        var s = stat()
        let found = path.withCString { following ? stat($0, &s) : lstat($0, &s) } == 0
        return found ? UInt64(truncatingIfNeeded: s.st_dev) : nil
    }

    /// One operation at a time, in the order asked: two at once could trip
    /// over each other, and two places for one icon be kept the wrong way
    /// round.
    private let worker = Worker()

    package func perform(_ work: @escaping @Sendable () -> FileResult,
                         then: @escaping @MainActor (FileResult) -> Void) {
        if worksAtOnce { return then(work()) }
        nonisolated(unsafe) let loop = RunLoop.current
        nonisolated(unsafe) let then = then
        worker.add {
            let result = work()
            loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { then(result) }
            }, forMode: .common)
        }
    }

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

/// A thread that does what it is given, one after another.
private final class Worker: @unchecked Sendable {
    private let condition = NSCondition()
    /// Both under `condition`.
    private var waiting: [@Sendable () -> Void] = []
    private var started = false

    func add(_ work: @escaping @Sendable () -> Void) {
        condition.lock()
        defer { condition.unlock() }
        waiting.append(work)
        if !started {
            started = true
            Thread.detachNewThread { [self] in run() }
        }
        condition.signal()
    }

    private func run() {
        while true {
            condition.lock()
            while waiting.isEmpty { condition.wait() }
            let next = waiting.removeFirst()
            condition.unlock()
            next()
        }
    }
}
