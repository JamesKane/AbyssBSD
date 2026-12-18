// SPDX-License-Identifier: BSD-2-Clause
//
// The Trash (PHASE4 D12, **Proposed**). The person's Trash **is** the
// freedesktop home trash, `$XDG_DATA_HOME/Trash`, as the specification
// lays it out (`files/` and, for each, `info/<name>.trashinfo`), so what a
// GTK application throws away is in the Finder's Trash, and the other way
// round. `~/.Trash` is a link to its `files`, where a Mac looks. A file on
// another volume goes to that volume's `.Trash-<uid>`, the specification's
// name (so GTK sees it too; not a Mac's `.Trashes`).
//
// **Emptying is the only thing in the Finder that deletes.** It takes away
// only what is directly in a trash's `files`, and their information.

import Foundation

#if canImport(Glibc)
import Glibc
#endif

package struct Trash: Sendable {
    /// `$XDG_DATA_HOME/Trash`.
    package var home: FilePath
    /// The person's home folder, where `.Trash` stands.
    package var user: FilePath
    package var uid: uid_t
    /// The mounted volumes other than the home's, by where they are.
    package var volumes: @Sendable () -> [FilePath]

    package init(home: FilePath, user: FilePath, uid: uid_t = getuid(),
                 volumes: @escaping @Sendable () -> [FilePath] = { [] }) {
        self.home = home; self.user = user; self.uid = uid; self.volumes = volumes
    }

    /// From a session's environment.
    package init?(environment: [String: String], volumes: @escaping @Sendable () -> [FilePath] = { [] }) {
        guard let user = environment["HOME"].flatMap(FilePath.init(_:)) else { return nil }
        let data = environment["XDG_DATA_HOME"].flatMap(FilePath.init(_:))
            ?? user.appending(".local")!.appending("share")!
        self.init(home: data.appending("Trash")!, user: user, volumes: volumes)
    }

    /// Where the home trash's things are.
    package var files: FilePath { home.appending("files")! }

    private func device(of path: FilePath) -> dev_t? {
        var s = stat()
        return unsafe path.withCString { unsafe lstat($0, &s) } == 0 ? s.st_dev : nil
    }

    /// Make a folder and those above it that are missing, for this person
    /// alone.
    private func make(_ path: FilePath) throws(FileError) {
        if FileOperations.exists(path) { return }
        if let parent = path.parent { try make(parent) }
        guard unsafe path.withCString({ unsafe mkdir($0, 0o700) }) == 0 || errno == EEXIST else { throw .system(errno, path) }
    }

    /// Make the home trash, and `~/.Trash` leading to it where there is
    /// nothing of that name.
    package func prepare() throws(FileError) {
        try make(files)
        try make(home.appending("info")!)
        let link = user.appending(".Trash")!
        if !FileOperations.exists(link) {
            _ = unsafe files.withCString { target in unsafe link.withCString { unsafe symlink(target, $0) } }
        }
    }

    /// A trash directory usable on the volume whose top is `top`: a real
    /// folder of this person's, not a link someone else put there.
    private func volumeTrash(at top: FilePath, making: Bool) -> FilePath? {
        guard let path = top.appending(".Trash-\(uid)") else { return nil }
        if making { _ = unsafe path.withCString { unsafe mkdir($0, 0o700) } }
        var s = stat()
        guard unsafe path.withCString({ unsafe lstat($0, &s) }) == 0, s.st_mode & S_IFMT == S_IFDIR, s.st_uid == uid else {
            return nil
        }
        return path
    }

    /// The top of the volume `path` is on: the highest folder on its device.
    private func top(of path: FilePath) -> FilePath? {
        guard let device = device(of: path) else { return nil }
        var at = path.parent ?? path
        while let up = at.parent, self.device(of: up) == device { at = up }
        return at
    }

    /// Put what is at `path` in the Trash: where it is now.
    @discardableResult
    package func put(_ path: FilePath, now: Date = Date()) throws(FileError) -> FilePath {
        guard path != .root else { throw .intoItself }
        try prepare()
        var trash = home
        var recorded = path.bytes
        // Where it really is, whatever links led there: its volume's top is
        // found from that.
        let real = path.parent.flatMap(FileOperations.resolved)?.appending(path.name) ?? path
        // What holds a trash can't go into it, nor what is in one go again:
        // by the names given, and by where things really are, whatever links
        // lead to either (a home reached through one).
        let kept = [home, user].flatMap { [$0, FileOperations.resolved($0) ?? $0] }
        guard !kept.contains(where: { $0.isWithin(path) || $0.isWithin(real) }) else { throw .intoItself }
        // A trash's own folders too, its information among them: the home's,
        // and that of the volume it is on. No other volume is asked about,
        // which a hung one would make this wait for.
        let listed = volumes()
        let onVolume = top(of: real).flatMap { listed.contains($0) ? volumeTrash(at: $0, making: false) : nil }
        let trashed = ([home, user.appending(".Trash")!, files] + (onVolume.map { [$0] } ?? []))
            .flatMap { [$0, FileOperations.resolved($0) ?? $0] }
        guard !trashed.contains(where: { path.isWithin($0) || real.isWithin($0) }) else { throw .intoItself }
        // Only a volume that will be listed again takes a trash: a folder
        // that merely has a device of its own would hide what went in it.
        if let device = device(of: real), device != self.device(of: files),
           let top = top(of: real), listed.contains(top), let there = volumeTrash(at: top, making: true) {
            trash = there
            // The specification: on another volume, from the volume's top.
            recorded = Array(real.bytes.dropFirst(top == .root ? 1 : top.bytes.count + 1))
            try make(trash.appending("files")!)
            try make(trash.appending("info")!)
        }
        let files = trash.appending("files")!, info = trash.appending("info")!
        // The information is made first, which takes the name: no two things
        // get one.
        var name = path.name
        for n in 1...10_000 {
            if n > 1 { name = Self.numbered(path.name, n) }
            guard let target = files.appending(name), let note = info.appending(name + Array(".trashinfo".utf8)) else {
                throw .badName
            }
            if FileOperations.exists(target) { continue }
            let descriptor = unsafe note.withCString { unsafe open($0, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600) }
            if descriptor < 0 {
                if errno == EEXIST { continue }
                throw .system(errno, note)
            }
            let text = Array(Self.information(path: recorded, deleted: now).utf8)
            var written = unsafe text.withUnsafeBytes { unsafe write(descriptor, $0.baseAddress, text.count) }
            // On the disk before what it tells of is moved.
            if fsync(descriptor) != 0 { written = -1 }
            close(descriptor)
            do throws(FileError) {
                guard written == text.count else { throw .system(EIO, note) }
                try FileOperations.relocate(real, to: target)
            } catch {
                // With a copy there, its information stays with it.
                if !FileOperations.exists(target) { _ = unsafe note.withCString { unsafe unlink($0) } }
                throw error
            }
            return target
        }
        throw .exists(path)
    }

    /// "name 2", the number before the extension, short enough with
    /// ".trashinfo" after it.
    private static func numbered(_ name: [UInt8], _ n: Int) -> [UInt8] {
        let added = Array(" \(n)".utf8)
        var stem = name, ending: [UInt8] = []
        if let dot = name.lastIndex(of: UInt8(ascii: ".")), dot > 0, name.count - dot <= 16 {
            stem = Array(name[..<dot])
            ending = Array(name[dot...])
        }
        let room = FileOperations.maxNameBytes - 10 - added.count - ending.count
        return Array(stem.prefix(max(1, room))) + added + ending
    }

    /// A `.trashinfo`: the path as a URL's, and when.
    static func information(path: [UInt8], deleted: Date) -> String {
        var encoded = ""
        for byte in path {
            switch byte {
            case 0x30...0x39, 0x41...0x5A, 0x61...0x7A, 0x2D, 0x2E, 0x5F, 0x7E, 0x2F:
                encoded.unicodeScalars.append(Unicode.Scalar(byte))
            default:
                let hex = String(byte, radix: 16, uppercase: true)
                encoded += "%" + (hex.count == 1 ? "0" : "") + hex
            }
        }
        var time = time_t(deleted.timeIntervalSince1970)
        var parts = unsafe tm()
        unsafe localtime_r(&time, &parts)
        func two(_ n: Int32) -> String { n < 10 ? "0\(n)" : "\(n)" }
        let date = unsafe "\(parts.tm_year + 1900)-\(two(parts.tm_mon + 1))-\(two(parts.tm_mday))T"
            + "\(two(parts.tm_hour)):\(two(parts.tm_min)):\(two(parts.tm_sec))"
        return "[Trash Info]\nPath=\(encoded)\nDeletionDate=\(date)\n"
    }

    /// Every trash directory there is: the home's, and the volumes'.
    private var trashes: [FilePath] {
        [home] + volumes().compactMap { volumeTrash(at: $0, making: false) }
    }

    /// Whether `path` is a trash's `files`, or in one.
    package func isInTrash(_ path: FilePath) -> Bool { folders.contains { path.isWithin($0) } }

    /// The folders whose contents are in the Trash, looked up once: for asking
    /// of many paths.
    package var folders: [FilePath] {
        [files, user.appending(".Trash")!] + trashes.compactMap { $0.appending("files") }
    }

    /// Something was taken out of a trash by hand: its information goes. A
    /// no-op for anything that wasn't directly in one.
    package func forget(movedFrom path: FilePath) {
        guard !FileOperations.exists(path), var folder = path.parent else { return }
        // `~/.Trash` leads to the home's.
        if folder == user.appending(".Trash") { folder = files }
        // By its name first: any other move asks nothing of any volume, and
        // this one of its own alone.
        guard folder.name == Array("files".utf8), let trash = folder.parent,
              trash == home || (trash.parent.flatMap { volumeTrash(at: $0, making: false) } == trash),
              let note = trash.appending("info")?.appending(path.name + Array(".trashinfo".utf8)) else { return }
        _ = unsafe note.withCString { unsafe unlink($0) }
    }

    /// What one trash held when looked at.
    package struct Part: Equatable, Sendable {
        /// The folder its things are in; nil where there is none.
        package var folder: FilePath?
        package var contents: [FilePath]

        package init(folder: FilePath?, contents: [FilePath]) {
            self.folder = folder
            self.contents = contents
        }
    }

    private func part(of trash: FilePath?) -> Part {
        guard let trash, let folder = trash.appending("files"), Self.isRealFolder(folder),
              let names = try? FileOperations.names(in: folder) else { return Part(folder: nil, contents: []) }
        return Part(folder: folder, contents: names.compactMap { folder.appending($0) })
    }

    /// What the home's trash holds: asks nothing of any other volume.
    package func lookAtHome() -> Part { part(of: home) }

    /// What the trash on the volume mounted at `top` holds: asks that volume
    /// alone, so that each can be asked by a thread of its own.
    package func lookAtVolume(_ top: FilePath) -> Part { part(of: volumeTrash(at: top, making: false)) }

    /// What was in the Trash when looked.
    package struct Seen: Equatable, Sendable {
        /// The folders whose contents are in the Trash.
        package var folders: [FilePath]
        package var contents: [FilePath]

        package init(folders: [FilePath], contents: [FilePath] = []) {
            self.folders = folders
            self.contents = contents
        }

        package var isEmpty: Bool { contents.isEmpty }
        package func holds(_ path: FilePath) -> Bool { folders.contains { path.isWithin($0) } }
    }

    /// Look at every trash. It asks after each mounted volume, and a hung one
    /// makes it wait: not for the main thread.
    package func look() -> Seen { Seen(folders: folders, contents: contents) }

    /// The home's alone, with nothing asked of any disk.
    package var unlooked: Seen {
        Seen(folders: [files, user.appending(".Trash")!])
    }

    /// What is in the Trash: the things in every trash's `files`.
    package var contents: [FilePath] {
        trashes.flatMap { trash -> [FilePath] in
            guard let folder = trash.appending("files"), Self.isRealFolder(folder),
                  let names = try? FileOperations.names(in: folder) else { return [] }
            return names.compactMap { folder.appending($0) }
        }
    }

    /// A folder itself, not a link to one.
    private static func isRealFolder(_ path: FilePath) -> Bool {
        var s = stat()
        return unsafe path.withCString { unsafe lstat($0, &s) } == 0 && s.st_mode & S_IFMT == S_IFDIR
    }

    package var isEmpty: Bool { contents.isEmpty }

    /// Delete everything in the Trash for good: what couldn't be.
    @discardableResult
    package func empty() -> [FileError] {
        trashes.flatMap { empty(trash: $0) }
    }

    /// Delete what is in the trash whose `files` folder is `folder`, if it
    /// is one of this person's (the home's, or its volume's); the others,
    /// and the volumes, are not asked. What couldn't be deleted.
    @discardableResult
    package func empty(filesFolder folder: FilePath, only: [FilePath]? = nil) -> [FileError] {
        guard folder.name == Array("files".utf8), let trash = folder.parent,
              trash == home || (trash.parent.flatMap { volumeTrash(at: $0, making: false) } == trash) else {
            return []
        }
        return empty(trash: trash, only: only)
    }

    /// `only` names what to take away, of what is directly in the trash's
    /// `files`: anything else named is left, and what came since isn't named.
    private func empty(trash: FilePath, only: [FilePath]? = nil) -> [FileError] {
        var failed: [FileError] = []
        guard let files = trash.appending("files"), Self.isRealFolder(files),
              let info = trash.appending("info"),
              var names = try? FileOperations.names(in: files) else { return [] }
        if let only {
            let wanted = Set(only.filter { $0.parent == files }.map(\.name))
            names = names.filter { wanted.contains($0) }
        }
        for name in names {
            guard let thing = files.appending(name) else { continue }
            do throws(FileError) {
                try FileOperations.remove(thing)
                if let note = info.appending(name + Array(".trashinfo".utf8)) { _ = unsafe note.withCString { unsafe unlink($0) } }
            } catch {
                failed.append(error)
            }
        }
        return failed
    }
}
