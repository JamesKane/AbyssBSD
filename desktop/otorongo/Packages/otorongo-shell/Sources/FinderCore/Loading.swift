// SPDX-License-Identifier: BSD-2-Clause
//
// Reading what a window shows, off the main thread (PHASE4 S5.6): a disk that
// hangs must stop the window showing it and nothing else. What a thread may
// read is a `ContentSource`, a snapshot with nothing of the main actor's in
// it; its answer comes back whole, as `Loaded`.

import Foundation

#if canImport(Glibc)
import Glibc
#endif

/// What reading a place needs, for any thread.
package protocol ContentSource: Sendable {
    var places: Places { get }
    var volumes: [Volume] { get }
    var ports: [PortApplication] { get }
    var trashContents: [FilePath] { get }
    func listing(_ path: FilePath) throws(FolderListing.Failure) -> FolderListing
    func item(at path: FilePath) -> FileItem?
    func freeSpace(at path: FilePath) -> Int64?
    func iconPlaces(of files: [FilePath], in folder: FilePath, on surface: IconSurface) -> [FilePath: IconPlace]
    func device(of path: FilePath, following: Bool) -> UInt64?
}

/// What a window asks to be read.
package struct LoadRequest: Sendable {
    package var place: Place
    package var order: SortOrder
    package var all: Bool
    /// The folders open in a list, whose contents it shows too.
    package var expanded: [FilePath]
    /// The desktop: the disks and ~/Desktop, with the desktop's own places.
    package var isDesktop: Bool

    package init(place: Place, order: SortOrder = SortOrder(), all: Bool = false, expanded: [FilePath] = [],
                 isDesktop: Bool = false) {
        self.place = place; self.order = order; self.all = all; self.expanded = expanded
        self.isDesktop = isDesktop
    }
}

/// What was read.
package struct Loaded: Sendable {
    package var content: Content
    /// The room left, where the status bar says it.
    package var free: Int64?
    /// What is in each folder that was open.
    package var children: [FilePath: [Entry]]
    /// The folder's time before it was read, which a later change is told
    /// from; and its volume (where a link leads).
    package var folderTime: Int64?
    package var folderDevice: UInt64?

    /// Read it. This is what runs off the main thread.
    package static func read(_ request: LoadRequest, from source: any ContentSource) -> Loaded {
        var time: Int64?, device: UInt64?
        if case .folder(let path) = request.place {
            time = source.item(at: path)?.modified
            device = source.device(of: path, following: true)
        }
        var content: Content
        if request.isDesktop {
            let disks = source.volumes.map { Entry(name: $0.name, icon: $0.icon, target: .volume($0)) }
            var files = Content.of(request.place, from: source, order: request.order, all: false).entries
            // The desktop's places aren't those of the Desktop folder's window.
            if case .folder(let path) = request.place {
                let put = source.iconPlaces(of: files.compactMap { $0.item?.path }, in: path, on: .desktop)
                for i in files.indices { files[i].place = files[i].item.flatMap { put[$0.path] } }
            }
            content = Content(entries: disks + files)
        } else {
            content = Content.of(request.place, from: source, order: request.order, all: request.all)
        }
        var free: Int64?
        if case .folder(let path) = request.place, path != source.places.trash, !request.isDesktop {
            free = source.freeSpace(at: path)
        }
        var children: [FilePath: [Entry]] = [:]
        for path in request.expanded {
            children[path] = Content.of(.folder(path), from: source, order: request.order, all: request.all).entries
        }
        return Loaded(content: content, free: free, children: children, folderTime: time, folderDevice: device)
    }
}

/// Something done on another thread, its answer heard on this one's run loop.
enum OffThread {
    @MainActor
    static func run<T: Sendable>(_ work: @escaping @Sendable () -> T, then: @escaping @MainActor (T) -> Void) {
        nonisolated(unsafe) let loop = RunLoop.current
        nonisolated(unsafe) let then = then
        Thread.detachNewThread {
            let result = work()
            unsafe loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { unsafe then(result) }
            }, forMode: .common)
        }
    }
}

/// Whatever the system reads, as the main thread asks for it: answered by
/// reading on the spot where there is no disk to wait for (the tests, the
/// reference scenes), else by another thread.
extension FinderSystem {
    package func load(_ request: LoadRequest, key: AnyHashable, then: @escaping @MainActor (Loaded) -> Void) {
        then(Loaded.read(request, from: source))
    }

    package func time(of folder: FilePath, then: @escaping @MainActor (Int64?) -> Void) {
        then(source.item(at: folder)?.modified)
    }

    package func status(of path: FilePath, then: @escaping @MainActor (FileItem?) -> Void) {
        then(source.item(at: path))
    }

    package func lookUpDevice(of path: FilePath, following: Bool, then: @escaping @MainActor (UInt64?) -> Void) {
        then(source.device(of: path, following: following))
    }
}
