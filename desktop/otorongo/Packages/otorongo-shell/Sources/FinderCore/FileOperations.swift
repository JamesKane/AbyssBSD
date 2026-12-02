// SPDX-License-Identifier: BSD-2-Clause
//
// What the Finder does to files (PHASE4 S5.6): make a folder, rename, copy,
// move and duplicate. All of it on the names' bytes.
//
// **Nothing here destroys anything.** No operation writes over what is
// there: a name already taken is refused, or another is found. A move to
// another volume copies everything before it takes anything away, and takes
// away only what it copied. Deleting for good is the Trash's emptying alone
// (Trash.swift).
//
// **Links are never followed** while copying or taking apart: a link is
// copied as the link it is. Pipes, sockets and devices aren't copied (the
// operation is refused), and none is opened.
//
// **Not guarded:** another program making the same name between the look and
// the rename. These run as the person, on their files.

@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

package enum FileError: Error, Equatable, CustomStringConvertible {
    /// The system's error number, doing something to a file.
    case system(Int32, FilePath)
    case exists(FilePath)
    case badName
    /// A folder can't go into itself.
    case intoItself
    /// A pipe, a socket or a device.
    case cannotCopy(FilePath)
    /// More folders deep than any real tree: a loop.
    case tooDeep
    case notInTrash(FilePath)
    /// Copied to another volume, but some of the original changed while it
    /// was, or wouldn't go.
    case originalLeft(FilePath)
    /// A disk is mounted here: it is not deleted or moved with what holds it.
    case mounted(FilePath)

    package var description: String {
        switch self {
        case .system(let code, let path): unsafe "\(path): \(String(cString: strerror(code)))"
        case .exists(let path): "There is already something called \u{201C}\(String(decoding: path.name, as: UTF8.self))\u{201D}."
        case .badName: "That name can\u{2019}t be used."
        case .intoItself: "A folder can\u{2019}t be put into itself."
        case .cannotCopy(let path): "\(path) can\u{2019}t be copied."
        case .tooDeep: "The folders go too deep."
        case .notInTrash(let path): "\(path) isn\u{2019}t in the Trash."
        case .mounted(let path): "A disk is mounted at \(path), which is left alone."
        case .originalLeft(let path):
            "\(path) was copied, but not all of it could be taken: some of the original is still there."
        }
    }
}

package enum FileOperations {
    static let maxDepth = 128
    /// The most bytes a file's name may have, on the file systems used.
    static let maxNameBytes = 255

    private static func status(_ path: FilePath) -> stat? {
        var status = stat()
        return unsafe path.withCString { unsafe lstat($0, &status) } == 0 ? status : nil
    }

    package static func exists(_ path: FilePath) -> Bool { status(path) != nil }

    private static func failure(_ path: FilePath) -> FileError { .system(errno, path) }

    // MARK: Mounted disks

    /// Whether the folder at a path, of one device in a folder of another's,
    /// has a disk mounted at it.
    typealias Boundary = @Sendable (_ path: FilePath, _ device: UInt64, _ parent: UInt64) -> Bool

    static func isMounted(_ path: FilePath, device: UInt64, parent: UInt64, mounts: Set<[UInt8]>) -> Bool {
        // Its own device, or listed: a folder bound over another is on the
        // same one.
        device != parent || mounts.contains(path.bytes)
    }

    /// As the system has them now.
    static func systemBoundary() -> Boundary {
        let mounts = Set(Platform.mountPoints())
        return { isMounted($0, device: $1, parent: $2, mounts: mounts) }
    }

    private static func device(_ own: stat) -> UInt64 { UInt64(truncatingIfNeeded: own.st_dev) }

    // MARK: Names

    /// `name` in `folder`, or the first of "name 2", "name 3"… that is free,
    /// the number before the extension.
    package static func free(_ name: [UInt8], in folder: FilePath, suffix: [UInt8] = []) throws(FileError) -> FilePath {
        var stem = name, ending: [UInt8] = []
        if let dot = name.lastIndex(of: UInt8(ascii: ".")), dot > 0, name.count - dot <= 16 {
            stem = Array(name[..<dot])
            ending = Array(name[dot...])
        }
        for n in 1...10_000 {
            let added = suffix + (n == 1 ? [] : Array(" \(n)".utf8))
            // A long name gives up the end of its stem.
            var base = stem
            let room = maxNameBytes - added.count - ending.count
            if base.count > room {
                base = Array(base.prefix(max(1, room)))
                // Not in the middle of a character.
                while let last = base.last, last & 0xC0 == 0x80 { base.removeLast() }
                if let last = base.last, last >= 0xC0 { base.removeLast() }
            }
            guard let path = folder.appending(base + added + ending) else { throw .badName }
            if !exists(path) { return path }
        }
        throw .exists(folder.appending(name) ?? folder)
    }

    // MARK: Making and naming

    /// A new folder in `folder`, "untitled folder" or the next free.
    package static func makeFolder(in folder: FilePath) throws(FileError) -> FilePath {
        let path = try free(Array("untitled folder".utf8), in: folder)
        guard unsafe path.withCString({ unsafe mkdir($0, 0o777) }) == 0 else { throw failure(path) }
        return path
    }

    /// Give `path` the name `name`. A change of capitals alone is allowed
    /// where the file system keeps no difference.
    package static func rename(_ path: FilePath, to name: String) throws(FileError) -> FilePath {
        let bytes = Array(name.utf8)
        // A colon was a Mac's separator; a slash is ours.
        guard bytes.count <= maxNameBytes, let folder = path.parent, let target = folder.appending(bytes) else {
            throw .badName
        }
        if target == path { return path }
        if let there = status(target), let own = status(path),
           there.st_dev != own.st_dev || there.st_ino != own.st_ino {
            throw .exists(target)
        }
        guard unsafe path.withCString({ from in unsafe target.withCString { to in unsafe Glibc.rename(from, to) } }) == 0 else {
            throw failure(path)
        }
        return target
    }

    // MARK: Copying and moving

    /// A copy of `path` beside it, "name copy".
    package static func duplicate(_ path: FilePath) throws(FileError) -> FilePath {
        guard let folder = path.parent else { throw .badName }
        let target = try free(path.name, in: folder, suffix: Array(" copy".utf8))
        try copyTree(path, to: target)
        return target
    }

    /// A copy of `path` in `folder`, under its own name.
    package static func copy(_ path: FilePath, into folder: FilePath) throws(FileError) -> FilePath {
        let target = try destination(path, in: folder)
        try copyTree(path, to: target)
        return target
    }

    private static func destination(_ path: FilePath, in folder: FilePath) throws(FileError) -> FilePath {
        guard let target = folder.appending(path.name) else { throw .badName }
        // By what they are, not by their names: a link may lead back in.
        if let own = status(path), own.st_mode & S_IFMT == S_IFDIR {
            var at: FilePath? = folder
            var steps = 0
            while let here = at, steps < maxDepth {
                var s = stat()
                if unsafe here.withCString({ unsafe stat($0, &s) }) == 0, s.st_dev == own.st_dev, s.st_ino == own.st_ino {
                    throw .intoItself
                }
                at = resolved(here)?.parent
                steps += 1
            }
        }
        guard !exists(target) else { throw .exists(target) }
        return target
    }

    /// `path` with no link in it; nil when it can't be told.
    static func resolved(_ path: FilePath) -> FilePath? {
        var buffer = [CChar](repeating: 0, count: 4096)
        return unsafe path.withCString { raw in
            guard unsafe realpath(raw, &buffer) != nil else { return nil }
            return FilePath(bytes: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) })
        }
    }

    /// Move `path` into `folder`. Across volumes, copied and then taken away.
    package static func move(_ path: FilePath, into folder: FilePath) throws(FileError) -> FilePath {
        if path.parent == folder { return path }
        let target = try destination(path, in: folder)
        try relocate(path, to: target)
        return target
    }

    /// Rename `path` to `target`, which is free; copy and take away when they
    /// are on two volumes.
    ///
    /// **Proposed:** the originals go only when the copy has all they had.
    /// What the other volume can't hold (an attribute, an access list, two
    /// names for one file) leaves both, and says so.
    static func relocate(_ path: FilePath, to target: FilePath, by means: Means = .system) throws(FileError) {
        let error = means.rename(path, target)
        if error == 0 { return }
        guard error == EXDEV else { throw .system(error, path) }
        // Mount points are listed with no link in them.
        let real = path.parent.flatMap(resolved)?.appending(path.name) ?? path
        let tree = try copyTree(real, to: target, moving: true, by: means)
        // The folders' entries on the disk too, before any original goes.
        guard tree.whole, flush(tree, at: target) else { throw .originalLeft(path) }
        try removeCopied(tree.copied, of: path)
    }

    /// What a move does it with: the system's, but for a test that must have
    /// two volumes or one that holds no attributes.
    struct Means: Sendable {
        /// 0, or the system's error number.
        var rename: @Sendable (FilePath, FilePath) -> Int32
        /// As `Platform.copyExtendedAttributes`.
        var attributes: @Sendable (FilePath, FilePath) -> Int32
        /// What is mounted where: asked of the system at each move.
        var boundary: Boundary

        static var system: Means { Means(
            rename: { from, to in
                unsafe from.withCString { a in unsafe to.withCString { b in unsafe Glibc.rename(a, b) == 0 ? 0 : errno } }
            },
            attributes: { Platform.copyExtendedAttributes(from: $0.bytes, to: $1.bytes) },
            boundary: systemBoundary()) }
    }

    /// A copy made.
    struct Tree {
        var copied: [Copied] = []
        /// The copies that are folders.
        var folders: [FilePath] = []
        var stoppingAtMounts = false
        /// All the originals had is in the copy.
        var whole = true
        /// Files already copied that have more names than one, by what they
        /// are: their other names are linked to the copy.
        var linked: [[UInt64]: FilePath] = [:]
    }

    /// Have the disk hold the names in the copy's folders, and the copy's own.
    private static func flush(_ tree: Tree, at target: FilePath) -> Bool {
        var folders = tree.folders
        if let parent = target.parent { folders.append(parent) }
        return folders.allSatisfy { folder in
            let descriptor = unsafe folder.withCString { unsafe open($0, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC) }
            guard descriptor >= 0 else { return false }
            defer { close(descriptor) }
            // A file system that can't sync a folder says EINVAL.
            return fsync(descriptor) == 0 || errno == EINVAL
        }
    }

    /// One thing copied, as it was when it was.
    struct Copied {
        var path: FilePath
        var own: stat
    }

    /// Take away the originals of what was copied, the deepest first. What
    /// wasn't copied, or isn't as it was, stays, and so do the folders about
    /// it.
    static func removeCopied(_ copied: [Copied], of whole: FilePath) throws(FileError) {
        var left = false
        for item in copied.reversed() {
            guard let now = status(item.path), now.st_dev == item.own.st_dev, now.st_ino == item.own.st_ino else {
                left = true
                continue
            }
            if now.st_mode & S_IFMT == S_IFDIR {
                // Only an empty one goes.
                if unsafe item.path.withCString({ unsafe rmdir($0) }) != 0 { left = true }
            } else if now.st_size != item.own.st_size || modified(now) != modified(item.own)
                || (item.own.st_nlink == 1 && changed(now) != changed(item.own)) {
                left = true
            } else if unsafe item.path.withCString({ unsafe unlink($0) }) != 0 {
                left = true
            }
        }
        if left { throw .originalLeft(whole) }
    }

    /// When anything about it last changed, its contents written through a
    /// memory map or an attribute among them. (A file with two names changes
    /// so when the other goes.)
    private static func changed(_ own: stat) -> [Int] {
        #if canImport(Darwin)
        [Int(own.st_ctimespec.tv_sec), Int(own.st_ctimespec.tv_nsec)]
        #else
        [Int(own.st_ctim.tv_sec), Int(own.st_ctim.tv_nsec)]
        #endif
    }

    private static func modified(_ own: stat) -> [Int] {
        #if canImport(Darwin)
        [Int(own.st_mtimespec.tv_sec), Int(own.st_mtimespec.tv_nsec)]
        #else
        [Int(own.st_mtim.tv_sec), Int(own.st_mtim.tv_nsec)]
        #endif
    }

    /// Copy what is at `source` to `target`, which must not be there. What
    /// was made is taken away again if all of it can't be.
    @discardableResult
    static func copyTree(_ source: FilePath, to target: FilePath, moving: Bool = false,
                         by means: Means = .system) throws(FileError) -> Tree {
        guard !exists(target) else { throw .exists(target) }
        var tree = Tree()
        // A move's originals go afterwards: nothing on a disk mounted in
        // them may be among them.
        tree.stoppingAtMounts = moving
        do {
            try copyOne(source, to: target, depth: 0, into: &tree, by: means)
        } catch {
            // Only what this call made: `target` wasn't there before.
            try? remove(target)
            throw error
        }
        return tree
    }

    private static func copyOne(_ source: FilePath, to target: FilePath, depth: Int,
                                into tree: inout Tree, by means: Means) throws(FileError) {
        guard depth < maxDepth else { throw .tooDeep }
        guard let own = status(source) else { throw failure(source) }
        if tree.stoppingAtMounts, own.st_mode & S_IFMT == S_IFDIR, let above = source.parent.flatMap(status),
           means.boundary(source, device(own), device(above)) {
            throw .mounted(source)
        }
        // A folder before what is in it.
        tree.copied.append(Copied(path: source, own: own))
        let kind = own.st_mode & S_IFMT
        // A copy is the person's own: another's file would change hands.
        if own.st_uid != getuid() { tree.whole = false }
        // What the user put on it, before the mode may forbid it; its access
        // list after, which setting the mode would change.
        func carry(_ error: Int32) { if error != 0 { tree.whole = false } }
        switch kind {
        case S_IFDIR:
            guard unsafe target.withCString({ unsafe mkdir($0, 0o700) }) == 0 else { throw failure(target) }
            tree.folders.append(target)
            for name in try names(in: source) {
                guard let from = source.appending(name), let to = target.appending(name) else { throw .badName }
                try copyOne(from, to: to, depth: depth + 1, into: &tree, by: means)
            }
            carry(means.attributes(source, target))
            if unsafe target.withCString({ unsafe chmod($0, own.st_mode & 0o7777) }) != 0 { tree.whole = false }
            carry(Platform.copyAccessList(from: source.bytes, to: target.bytes, isDirectory: true))
        case S_IFLNK:
            var buffer = [CChar](repeating: 0, count: 4097)
            let length = unsafe source.withCString { unsafe readlink($0, &buffer, 4096) }
            guard length >= 0 else { throw failure(source) }
            buffer[length] = 0
            guard unsafe target.withCString({ unsafe symlink(buffer, $0) }) == 0 else { throw failure(target) }
            carry(means.attributes(source, target))
        case S_IFREG:
            let key = [UInt64(truncatingIfNeeded: own.st_dev), UInt64(truncatingIfNeeded: own.st_ino)]
            if own.st_nlink > 1 {
                if let first = tree.linked[key] {
                    if unsafe first.withCString({ a in unsafe target.withCString { b in unsafe link(a, b) == 0 } }) { return }
                    // Where there is one name a file, each name has a copy.
                    tree.whole = false
                } else {
                    tree.linked[key] = target
                }
            }
            carry(try copyFile(source, to: target, mode: own.st_mode & 0o777, by: means))
            carry(Platform.copyAccessList(from: source.bytes, to: target.bytes, isDirectory: false))
        default:
            throw .cannotCopy(source)
        }
        keepTimes(of: own, on: target)
    }

    /// The attributes' error number, 0 for all carried.
    private static func copyFile(_ source: FilePath, to target: FilePath, mode: mode_t,
                                 by means: Means) throws(FileError) -> Int32 {
        // Not followed and not waited for: it was a plain file a moment ago.
        let input = unsafe source.withCString { unsafe open($0, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC) }
        guard input >= 0 else { throw failure(source) }
        defer { close(input) }
        var opened = stat()
        guard unsafe fstat(input, &opened) == 0, opened.st_mode & S_IFMT == S_IFREG else { throw .cannotCopy(source) }
        let output = unsafe target.withCString { unsafe open($0, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600) }
        guard output >= 0 else { throw failure(target) }
        var closed = false
        defer { if !closed { close(output) } }
        var buffer = [UInt8](repeating: 0, count: 256 * 1024)
        while true {
            let count = unsafe read(input, &buffer, buffer.count)
            if count == 0 { break }
            if count < 0 {
                if errno == EINTR { continue }
                throw failure(source)
            }
            var written = 0
            while written < count {
                let n = unsafe buffer.withUnsafeBytes { unsafe write(output, $0.baseAddress! + written, count - written) }
                if n < 0 {
                    if errno == EINTR { continue }
                    throw failure(target)
                }
                written += n
            }
        }
        var carried = means.attributes(source, target)
        if fchmod(output, mode) != 0, carried == 0 { carried = errno }
        // The file's contents on the disk before any original may be taken
        // away (the folders aren't synced); a failure to write may show only
        // now.
        guard fsync(output) == 0 else { throw failure(target) }
        closed = true
        guard close(output) == 0 else { throw failure(target) }
        return carried
    }

    private static func keepTimes(of own: stat, on target: FilePath) {
        #if canImport(Darwin)
        let times = [own.st_atimespec, own.st_mtimespec]
        #else
        let times = [own.st_atim, own.st_mtim]
        #endif
        _ = unsafe target.withCString { unsafe utimensat(AT_FDCWD, $0, times, AT_SYMLINK_NOFOLLOW) }
    }

    /// The names in a folder, without "." and "..".
    package static func names(in folder: FilePath) throws(FileError) -> [[UInt8]] {
        guard let directory = unsafe folder.withCString({ unsafe opendir($0) }) else { throw failure(folder) }
        defer { unsafe closedir(directory) }
        var names: [[UInt8]] = []
        while let entry = unsafe readdir(directory) {
            let name: [UInt8] = unsafe withUnsafeBytes(of: entry.pointee.d_name) { unsafe Array($0.prefix { $0 != 0 }) }
            if FilePath.isName(name) { names.append(name) }
        }
        return names
    }

    // MARK: Taking away

    /// Take away what is at `path` and all in it, following no link. Private
    /// to the two that may: a failed copy, of what it made, and the Trash's
    /// emptying.
    static func remove(_ path: FilePath, at boundary: Boundary? = nil) throws(FileError) {
        guard let parent = path.parent else { throw .badName }
        // Mount points are listed with no link in them.
        let real = resolved(parent)?.appending(path.name) ?? path
        let folder = unsafe parent.withCString { unsafe open($0, O_RDONLY | O_DIRECTORY | O_CLOEXEC) }
        guard folder >= 0 else { throw failure(parent) }
        defer { close(folder) }
        try remove(named: path.name, in: folder, path: real, depth: 0, at: boundary ?? systemBoundary())
    }

    /// Each step is taken from the open folder above it, never by a path, so
    /// that nothing swapped for a link on the way leads outside. It stops at
    /// a mounted disk, whose files aren't part of what holds it.
    private static func remove(named name: [UInt8], in folder: Int32, path: FilePath, depth: Int,
                               at boundary: Boundary) throws(FileError) {
        guard depth < maxDepth else { throw .tooDeep }
        let cName = name.map { CChar(bitPattern: $0) } + [0]
        var own = stat()
        guard unsafe fstatat(folder, cName, &own, AT_SYMLINK_NOFOLLOW) == 0 else { throw failure(path) }
        guard own.st_mode & S_IFMT == S_IFDIR else {
            guard unsafe unlinkat(folder, cName, 0) == 0 else { throw failure(path) }
            return
        }
        var above = stat()
        guard unsafe fstat(folder, &above) == 0 else { throw failure(path) }
        guard !boundary(path, device(own), device(above)) else { throw .mounted(path) }
        let inner = unsafe openat(folder, cName, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard inner >= 0 else { throw failure(path) }
        // What was opened is what was looked at, not a disk mounted since.
        var opened = stat()
        guard unsafe fstat(inner, &opened) == 0, opened.st_dev == own.st_dev, opened.st_ino == own.st_ino else {
            close(inner)
            throw .mounted(path)
        }
        // `closedir` closes the descriptor it is given: it gets a copy.
        let listed = dup(inner)
        guard listed >= 0, let directory = unsafe fdopendir(listed) else {
            if listed >= 0 { close(listed) }
            close(inner)
            throw failure(path)
        }
        var names: [[UInt8]] = []
        while let entry = unsafe readdir(directory) {
            let name: [UInt8] = unsafe withUnsafeBytes(of: entry.pointee.d_name) { unsafe Array($0.prefix { $0 != 0 }) }
            if FilePath.isName(name) { names.append(name) }
        }
        unsafe closedir(directory)
        defer { close(inner) }
        for name in names {
            guard let child = path.appending(name) else { throw .badName }
            try remove(named: name, in: inner, path: child, depth: depth + 1, at: boundary)
        }
        guard unsafe unlinkat(folder, cName, AT_REMOVEDIR) == 0 else { throw failure(path) }
    }
}
