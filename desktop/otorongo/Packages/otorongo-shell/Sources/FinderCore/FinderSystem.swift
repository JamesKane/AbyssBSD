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
    /// What may be read from any thread: the main thread reads nothing of a
    /// disk itself, so that one that hangs stops no more than the window
    /// showing it.
    var source: any ContentSource { get }
    /// Read what a window shows, off this thread; `then` hears it, here. A
    /// second request for the same `key` and place while one is under way
    /// waits for it: a disk that hangs keeps one thread, not many.
    func load(_ request: LoadRequest, key: AnyHashable, then: @escaping @MainActor (Loaded) -> Void)
    /// When a folder was last changed; nil where it can't be told.
    func time(of folder: FilePath, then: @escaping @MainActor (Int64?) -> Void)
    /// What is at `path`.
    func status(of path: FilePath, then: @escaping @MainActor (FileItem?) -> Void)
    /// The volume `path` is on; `following` a link to where it leads.
    func lookUpDevice(of path: FilePath, following: Bool, then: @escaping @MainActor (UInt64?) -> Void)
    /// Remember where icons were put, off this thread; `then` hears how many
    /// could be kept nowhere.
    func setIconPlaces(_ places: [(FilePath, IconPlace)], on surface: IconSurface,
                       then: @escaping @MainActor (Int) -> Void)
    /// The Trash as last looked at. Nothing is asked of a disk to read it, so
    /// that a hung volume can't stop what only asks what is in the Trash.
    var trashSeen: Trash.Seen { get }
    /// Look again, off this thread; `then` hears, if it has changed.
    func lookAtTrash(then: @escaping @MainActor () -> Void)
    /// Do something to files, off this thread; `then` hears what came of it,
    /// on it. Work is begun in the order asked, and runs beside other work
    /// except where both touch the same thing: `paths` are what it touches
    /// (a folder it adds to counts), and none means it waits for everything
    /// and is waited for. Work that hangs holds up only work that touches
    /// what it does.
    func perform(on paths: [FilePath], _ work: @escaping @Sendable () -> FileResult,
                 then: @escaping @MainActor (FileResult) -> Void)
    /// The ports, as last learnt.
    var ports: [PortApplication] { get }
    /// Learn them again; `then` is called when they have changed.
    func refreshPorts(then: @escaping @MainActor () -> Void)
    var places: Places { get }
    var volumes: [Volume] { get }
    var now: Date { get }
    var calendar: Calendar { get }
    /// Open what isn't a folder to look into: an application, a document.
    func open(_ item: FileItem)
}

/// What the real system reads of disks; a test may speak for it.
package struct Reads: Sendable {
    package var listing: @Sendable (FilePath) throws(FolderListing.Failure) -> FolderListing
    package var item: @Sendable (FilePath) -> FileItem?

    package static let system = Reads(
        listing: { (path) throws(FolderListing.Failure) in try FolderListing.read(path) },
        item: { FileItem.at($0) })
}

/// What the session's system reads, copied: for another thread.
private struct LocalSource: ContentSource {
    let places: Places
    let volumes: [Volume]
    let ports: [PortApplication]
    let trashContents: [FilePath]
    let metadata: Metadata
    let reads: Reads

    func listing(_ path: FilePath) throws(FolderListing.Failure) -> FolderListing { try reads.listing(path) }
    func item(at path: FilePath) -> FileItem? { reads.item(path) }
    func freeSpace(at path: FilePath) -> Int64? { FolderListing.freeSpace(at: path) }
    func iconPlaces(of files: [FilePath], in folder: FilePath, on surface: IconSurface) -> [FilePath: IconPlace] {
        metadata.places(of: files, in: folder, on: surface)
    }
    func device(of path: FilePath, following: Bool) -> UInt64? {
        var s = stat()
        let found = unsafe path.withCString { unsafe following ? stat($0, &s) : lstat($0, &s) } == 0
        return found ? UInt64(truncatingIfNeeded: s.st_dev) : nil
    }
}

/// The session's own.
@MainActor
package final class LocalSystem: FinderSystem {
    package let places: Places
    package let trash: Trash
    private let metadata = Metadata()
    /// What is read of disks: the system's, but for a test that watches it.
    package var reads = Reads.system

    package var source: any ContentSource {
        LocalSource(places: places, volumes: volumes, ports: ports, trashContents: trashSeen.contents,
                    metadata: metadata, reads: reads)
    }

    // MARK: Reading, off the thread

    /// A load for a window and a place, and the one asked for since it began.
    private struct Loading {
        var next: (request: LoadRequest, then: @MainActor (Loaded) -> Void)?
    }
    private struct LoadKey: Hashable {
        var key: AnyHashable
        var place: Place
        var isDesktop: Bool
    }
    private var loads: [LoadKey: Loading] = [:]

    package func load(_ request: LoadRequest, key: AnyHashable, then: @escaping @MainActor (Loaded) -> Void) {
        if worksAtOnce { return then(Loaded.read(request, from: source)) }
        let at = LoadKey(key: key, place: request.place, isDesktop: request.isDesktop)
        if loads[at] != nil {
            // Waits for the one under way; the latest asked for is the one.
            loads[at]?.next = (request, then)
            return
        }
        loads[at] = Loading()
        start(request, at, then)
    }

    private func start(_ request: LoadRequest, _ at: LoadKey, _ then: @escaping @MainActor (Loaded) -> Void) {
        let source = source
        OffThread.run({ Loaded.read(request, from: source) }) { [weak self] loaded in
            guard let self else { return }
            let next = self.loads[at]?.next
            self.loads[at] = next == nil ? nil : Loading()
            then(loaded)
            if let next { self.start(next.request, at, next.then) }
        }
    }

    /// Folders being asked their time: one question each.
    private var asking: Set<FilePath> = []

    package func time(of folder: FilePath, then: @escaping @MainActor (Int64?) -> Void) {
        if worksAtOnce { return then(reads.item(folder)?.modified) }
        guard asking.insert(folder).inserted else { return }
        let reads = reads
        OffThread.run({ reads.item(folder)?.modified }) { [weak self] time in
            self?.asking.remove(folder)
            then(time)
        }
    }

    package func status(of path: FilePath, then: @escaping @MainActor (FileItem?) -> Void) {
        if worksAtOnce { return then(reads.item(path)) }
        let reads = reads
        OffThread.run({ reads.item(path) }, then: then)
    }

    package func lookUpDevice(of path: FilePath, following: Bool, then: @escaping @MainActor (UInt64?) -> Void) {
        let source = source
        if worksAtOnce { return then(source.device(of: path, following: following)) }
        OffThread.run({ source.device(of: path, following: following) }, then: then)
    }

    package func setIconPlaces(_ places: [(FilePath, IconPlace)], on surface: IconSurface,
                               then: @escaping @MainActor (Int) -> Void) {
        let metadata = metadata
        // The folders too: each one's metadata file is written whole.
        let touched = places.map { $0.0 } + places.compactMap { $0.0.parent }
        perform(on: touched, { FileResult(made: metadata.put(places, on: surface), problem: nil) }) {
            then($0.made.count)
        }
    }

    // MARK: The Trash, a volume at a time

    private var seen: Trash.Seen?
    package var trashSeen: Trash.Seen { seen ?? trash.unlooked }
    private var homePart: Trash.Part?
    private var volumeParts: [FilePath: Trash.Part] = [:]
    /// Where the volumes are mounted, as last listed.
    private var mountTops: [FilePath] = [.root]
    private var lookingAtHome = false, lookAgain = false
    private var lookingAt: Set<FilePath> = []
    /// What looking at a volume's trash does; a test may make it wait.
    package var lookAtVolume: @Sendable (Trash, FilePath) -> Trash.Part = { $0.lookAtVolume($1) }

    /// The Trash as the parts look, told if it changed.
    private func assembled(_ then: @MainActor () -> Void) {
        let home = trash.unlooked
        var folders = home.folders, contents = homePart?.contents ?? []
        for top in volumeParts.keys.sorted(by: { $0.bytes.lexicographicallyPrecedes($1.bytes) }) {
            guard let part = volumeParts[top] else { continue }
            if let folder = part.folder { folders.append(folder) }
            contents += part.contents
        }
        let found = Trash.Seen(folders: folders, contents: contents)
        guard found != seen else { return }
        seen = found
        then()
    }

    /// Look at each trash with a thread of its own: the home's, and the
    /// volumes', so that one that hangs leaves the others to be seen. A look
    /// of a volume under way is waited for, not started again.
    package func lookAtTrash(then: @escaping @MainActor () -> Void) {
        let trash = trash
        let lookAt = lookAtVolume
        if worksAtOnce {
            homePart = trash.lookAtHome()
            mountTops = trash.volumes()
            volumeParts = [:]
            for top in mountTops { volumeParts[top] = lookAt(trash, top) }
            return assembled(then)
        }
        guard !lookingAtHome else {
            lookAgain = true
            return
        }
        lookingAtHome = true
        OffThread.run({ (trash.lookAtHome(), trash.volumes()) }) { [weak self] found in
            guard let self else { return }
            self.lookingAtHome = false
            self.homePart = found.0
            self.mountTops = found.1.isEmpty ? [.root] : found.1
            self.volumeParts = self.volumeParts.filter { self.mountTops.contains($0.key) }
            for top in self.mountTops where self.lookingAt.insert(top).inserted {
                OffThread.run({ lookAt(trash, top) }) { [weak self] part in
                    guard let self else { return }
                    self.lookingAt.remove(top)
                    self.volumeParts[top] = part
                    self.assembled(then)
                }
            }
            self.assembled(then)
            if self.lookAgain {
                self.lookAgain = false
                self.lookAtTrash(then: then)
            }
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

    // MARK: File work, a file at a time

    /// A piece of work: what it touches (nil for everything), and whom to
    /// tell.
    private struct Work {
        var id: Int
        var touches: [FilePath]?
        var run: @Sendable () -> FileResult
        var then: @MainActor (FileResult) -> Void
    }
    private var waitingWork: [Work] = []
    private var runningWork: [Int: [FilePath]?] = [:]
    private var workNumber = 0

    /// Whether two pieces of work touch the same thing: one's path is the
    /// other's, or in it. By the names given, which a link can alias: two
    /// ways to one file are two files here.
    private static func conflict(_ a: [FilePath]?, _ b: [FilePath]?) -> Bool {
        guard let a, let b else { return true }
        return a.contains { p in b.contains { q in p.isWithin(q) || q.isWithin(p) } }
    }

    package func perform(on paths: [FilePath], _ work: @escaping @Sendable () -> FileResult,
                         then: @escaping @MainActor (FileResult) -> Void) {
        if worksAtOnce { return then(work()) }
        workNumber += 1
        waitingWork.append(Work(id: workNumber, touches: paths.isEmpty ? nil : paths, run: work, then: then))
        startWork()
    }

    /// Begin what may be begun: in the order asked, and not past what is
    /// waiting for what is being worked on, which it too would wait for.
    private func startWork() {
        var held: [[FilePath]?] = []
        var i = 0
        while i < waitingWork.count {
            let next = waitingWork[i]
            if (Array(runningWork.values) + held).contains(where: { Self.conflict($0, next.touches) }) {
                held.append(next.touches)
                i += 1
                continue
            }
            waitingWork.remove(at: i)
            runningWork[next.id] = next.touches
            OffThread.run({ next.run() }) { [weak self] result in
                self?.runningWork[next.id] = nil
                next.then(result)
                self?.startWork()
            }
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
            unsafe loop.add(Timer(timeInterval: 0, repeats: false) { _ in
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

    package var now: Date { Date() }
    package var calendar: Calendar { Calendar.current }
    package func open(_ item: FileItem) { opener(item) }
}
