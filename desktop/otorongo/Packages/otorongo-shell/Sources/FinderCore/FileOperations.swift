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

    package var description: String {
        switch self {
        case .system(let code, let path): "\(path): \(String(cString: strerror(code)))"
        case .exists(let path): "There is already something called \u{201C}\(String(decoding: path.name, as: UTF8.self))\u{201D}."
        case .badName: "That name can\u{2019}t be used."
        case .intoItself: "A folder can\u{2019}t be put into itself."
        case .cannotCopy(let path): "\(path) can\u{2019}t be copied."
        case .tooDeep: "The folders go too deep."
        case .notInTrash(let path): "\(path) isn\u{2019}t in the Trash."
        case .originalLeft(let path): "\(path) was copied, but some of the original is still there."
        }
    }
}

package enum FileOperations {
    static let maxDepth = 128
    /// The most bytes a file's name may have, on the file systems used.
    static let maxNameBytes = 255

    private static func status(_ path: FilePath) -> stat? {
        var status = stat()
        return path.withCString { lstat($0, &status) } == 0 ? status : nil
    }

    package static func exists(_ path: FilePath) -> Bool { status(path) != nil }

    private static func failure(_ path: FilePath) -> FileError { .system(errno, path) }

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
        guard path.withCString({ mkdir($0, 0o777) }) == 0 else { throw failure(path) }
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
        guard path.withCString({ from in target.withCString { to in Glibc.rename(from, to) } }) == 0 else {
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
                if here.withCString({ stat($0, &s) }) == 0, s.st_dev == own.st_dev, s.st_ino == own.st_ino {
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
        return path.withCString { raw in
            guard realpath(raw, &buffer) != nil else { return nil }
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
    static func relocate(_ path: FilePath, to target: FilePath) throws(FileError) {
        if path.withCString({ from in target.withCString { to in Glibc.rename(from, to) } }) == 0 { return }
        guard errno == EXDEV else { throw failure(path) }
        try removeCopied(try copyTree(path, to: target), of: path)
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
                if item.path.withCString({ rmdir($0) }) != 0 { left = true }
            } else if now.st_size != item.own.st_size || modified(now) != modified(item.own) {
                left = true
            } else if item.path.withCString({ unlink($0) }) != 0 {
                left = true
            }
        }
        if left { throw .originalLeft(whole) }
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
    static func copyTree(_ source: FilePath, to target: FilePath) throws(FileError) -> [Copied] {
        guard !exists(target) else { throw .exists(target) }
        var copied: [Copied] = []
        do {
            try copyOne(source, to: target, depth: 0, into: &copied)
        } catch {
            // Only what this call made: `target` wasn't there before.
            try? remove(target)
            throw error
        }
        return copied
    }

    private static func copyOne(_ source: FilePath, to target: FilePath, depth: Int,
                                into copied: inout [Copied]) throws(FileError) {
        guard depth < maxDepth else { throw .tooDeep }
        guard let own = status(source) else { throw failure(source) }
        // A folder before what is in it.
        copied.append(Copied(path: source, own: own))
        switch own.st_mode & S_IFMT {
        case S_IFDIR:
            guard target.withCString({ mkdir($0, 0o700) }) == 0 else { throw failure(target) }
            for name in try names(in: source) {
                guard let from = source.appending(name), let to = target.appending(name) else { throw .badName }
                try copyOne(from, to: to, depth: depth + 1, into: &copied)
            }
            _ = target.withCString { chmod($0, own.st_mode & 0o7777) }
        case S_IFLNK:
            var buffer = [CChar](repeating: 0, count: 4097)
            let length = source.withCString { readlink($0, &buffer, 4096) }
            guard length >= 0 else { throw failure(source) }
            buffer[length] = 0
            guard target.withCString({ symlink(buffer, $0) }) == 0 else { throw failure(target) }
        case S_IFREG:
            try copyFile(source, to: target, mode: own.st_mode & 0o777)
        default:
            throw .cannotCopy(source)
        }
        keepTimes(of: own, on: target)
    }

    private static func copyFile(_ source: FilePath, to target: FilePath, mode: mode_t) throws(FileError) {
        // Not followed and not waited for: it was a plain file a moment ago.
        let input = source.withCString { open($0, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC) }
        guard input >= 0 else { throw failure(source) }
        defer { close(input) }
        var opened = stat()
        guard fstat(input, &opened) == 0, opened.st_mode & S_IFMT == S_IFREG else { throw .cannotCopy(source) }
        let output = target.withCString { open($0, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0o600) }
        guard output >= 0 else { throw failure(target) }
        var closed = false
        defer { if !closed { close(output) } }
        var buffer = [UInt8](repeating: 0, count: 256 * 1024)
        while true {
            let count = read(input, &buffer, buffer.count)
            if count == 0 { break }
            if count < 0 {
                if errno == EINTR { continue }
                throw failure(source)
            }
            var written = 0
            while written < count {
                let n = buffer.withUnsafeBytes { write(output, $0.baseAddress! + written, count - written) }
                if n < 0 {
                    if errno == EINTR { continue }
                    throw failure(target)
                }
                written += n
            }
        }
        _ = fchmod(output, mode)
        // The file's contents on the disk before any original may be taken
        // away (the folders aren't synced); a failure to write may show only
        // now.
        guard fsync(output) == 0 else { throw failure(target) }
        closed = true
        guard close(output) == 0 else { throw failure(target) }
    }

    private static func keepTimes(of own: stat, on target: FilePath) {
        #if canImport(Darwin)
        let times = [own.st_atimespec, own.st_mtimespec]
        #else
        let times = [own.st_atim, own.st_mtim]
        #endif
        _ = target.withCString { utimensat(AT_FDCWD, $0, times, AT_SYMLINK_NOFOLLOW) }
    }

    /// The names in a folder, without "." and "..".
    package static func names(in folder: FilePath) throws(FileError) -> [[UInt8]] {
        guard let directory = folder.withCString({ opendir($0) }) else { throw failure(folder) }
        defer { closedir(directory) }
        var names: [[UInt8]] = []
        while let entry = readdir(directory) {
            let name: [UInt8] = withUnsafeBytes(of: entry.pointee.d_name) { Array($0.prefix { $0 != 0 }) }
            if FilePath.isName(name) { names.append(name) }
        }
        return names
    }

    // MARK: Taking away

    /// Take away what is at `path` and all in it, following no link. Private
    /// to the two that may: a failed copy, of what it made, and the Trash's
    /// emptying.
    static func remove(_ path: FilePath) throws(FileError) {
        guard let parent = path.parent else { throw .badName }
        let folder = parent.withCString { open($0, O_RDONLY | O_DIRECTORY | O_CLOEXEC) }
        guard folder >= 0 else { throw failure(parent) }
        defer { close(folder) }
        try remove(named: path.name, in: folder, path: path, depth: 0)
    }

    /// Each step is taken from the open folder above it, never by a path, so
    /// that nothing swapped for a link on the way leads outside.
    private static func remove(named name: [UInt8], in folder: Int32, path: FilePath, depth: Int)
        throws(FileError) {
        guard depth < maxDepth else { throw .tooDeep }
        let cName = name.map { CChar(bitPattern: $0) } + [0]
        var own = stat()
        guard fstatat(folder, cName, &own, AT_SYMLINK_NOFOLLOW) == 0 else { throw failure(path) }
        guard own.st_mode & S_IFMT == S_IFDIR else {
            guard unlinkat(folder, cName, 0) == 0 else { throw failure(path) }
            return
        }
        let inner = openat(folder, cName, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard inner >= 0 else { throw failure(path) }
        // `closedir` closes the descriptor it is given: it gets a copy.
        let listed = dup(inner)
        guard listed >= 0, let directory = fdopendir(listed) else {
            if listed >= 0 { close(listed) }
            close(inner)
            throw failure(path)
        }
        var names: [[UInt8]] = []
        while let entry = readdir(directory) {
            let name: [UInt8] = withUnsafeBytes(of: entry.pointee.d_name) { Array($0.prefix { $0 != 0 }) }
            if FilePath.isName(name) { names.append(name) }
        }
        closedir(directory)
        defer { close(inner) }
        for name in names {
            guard let child = path.appending(name) else { throw .badName }
            try remove(named: name, in: inner, path: child, depth: depth + 1)
        }
        guard unlinkat(folder, cName, AT_REMOVEDIR) == 0 else { throw failure(path) }
    }
}
