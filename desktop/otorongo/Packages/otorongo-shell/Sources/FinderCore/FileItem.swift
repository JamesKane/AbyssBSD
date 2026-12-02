// SPDX-License-Identifier: BSD-2-Clause
//
// One thing in a folder, and a folder's listing. What a thing is comes from
// its status alone (`lstat`, and `stat` through a link): nothing is opened,
// since opening a pipe waits for its other end.

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

package enum FileKind: Equatable, Sendable {
    case folder
    case application
    /// A folder shown as one file.
    case package
    case document
    /// A pipe, a socket or a device.
    case special

    /// Whether opening it shows what is in it.
    package var isBrowsable: Bool { self == .folder }

    private static let packageSuffixes = ["bundle", "framework", "pkg", "rtfd"]

    /// What a thing with this mode and name is.
    static func of(mode: mode_t, name: [UInt8]) -> FileKind {
        switch mode & S_IFMT {
        case S_IFREG: return .document
        case S_IFDIR:
            guard let dot = name.lastIndex(of: UInt8(ascii: ".")), dot > 0 else { return .folder }
            let suffix = String(decoding: name[(dot + 1)...], as: UTF8.self).lowercased()
            if suffix == "app" { return .application }
            return packageSuffixes.contains(suffix) ? .package : .folder
        default: return .special
        }
    }
}

package struct FileItem: Equatable, Sendable {
    package var path: FilePath
    /// What it is: for a link, what it leads to (a document when that is
    /// nothing).
    package var kind: FileKind
    /// It is a symbolic link (shown as an alias).
    package var isAlias: Bool
    /// A link whose target isn't there.
    package var isBroken: Bool
    /// In bytes; nil for what a folder holds, which isn't counted.
    package var size: Int64?
    /// Seconds since 1970.
    package var modified: Int64
    /// What it is called where its file's name isn't it: a port's
    /// application, whose file is a desktop entry.
    package var title: String?
    /// The volume it is on (its own, for a link), and the one it leads to:
    /// known from the listing, so that a drag needn't ask a disk.
    package var device: UInt64?
    package var followedDevice: UInt64?

    package init(path: FilePath, kind: FileKind, isAlias: Bool = false, isBroken: Bool = false,
                 size: Int64? = nil, modified: Int64 = 0, title: String? = nil,
                 device: UInt64? = nil, followedDevice: UInt64? = nil) {
        self.path = path; self.kind = kind; self.isAlias = isAlias; self.isBroken = isBroken
        self.size = size; self.modified = modified; self.title = title
        self.device = device; self.followedDevice = followedDevice
    }

    /// The name shown: an application's without ".app".
    package var displayName: String {
        if let title { return title }
        var name = path.name
        if kind == .application, name.count > 4 { name.removeLast(4) }
        return String(decoding: name, as: UTF8.self)
    }

    /// Names that start with a dot aren't shown unless all files are.
    package var isDotFile: Bool { path.name.first == UInt8(ascii: ".") }
    /// A desktop entry, which the Finder shows only among all files: what it
    /// stands for is an application (FOREIGN-APPS).
    package var isDesktopEntry: Bool { path.name.reversed().starts(with: ".desktop".utf8.reversed()) }

    /// The status of what is at `path`; nil when nothing is.
    package static func at(_ path: FilePath) -> FileItem? {
        var status = stat()
        guard unsafe path.withCString({ unsafe lstat($0, &status) }) == 0 else { return nil }
        let own = UInt64(truncatingIfNeeded: status.st_dev)
        var isAlias = false, isBroken = false
        if status.st_mode & S_IFMT == S_IFLNK {
            isAlias = true
            var target = stat()
            if unsafe path.withCString({ unsafe stat($0, &target) }) == 0 {
                status = target
            } else {
                isBroken = true
            }
        }
        let kind = isBroken ? .document : FileKind.of(mode: status.st_mode, name: path.name)
        #if canImport(Darwin)
        let modified = Int64(status.st_mtimespec.tv_sec)
        #else
        let modified = Int64(status.st_mtim.tv_sec)
        #endif
        return FileItem(path: path, kind: kind, isAlias: isAlias, isBroken: isBroken,
                        size: kind == .document && !isBroken ? Int64(status.st_size) : nil, modified: modified,
                        device: own, followedDevice: isBroken ? nil : UInt64(truncatingIfNeeded: status.st_dev))
    }
}

package struct FolderListing: Equatable, Sendable {
    package var items: [FileItem]
    /// More was there than is listed.
    package var isCut: Bool

    package init(items: [FileItem], isCut: Bool) {
        self.items = items
        self.isCut = isCut
    }

    /// The most a window lists: past this a folder would stall the Finder.
    package static let limit = 10_000

    package enum Failure: Error, Equatable {
        /// The system's error number: not there, not a folder, not allowed.
        case system(Int32)
    }

    /// What is in the folder at `path`, in no order, without "." and "..".
    package static func read(_ path: FilePath, limit: Int = limit) throws(Failure) -> FolderListing {
        guard let directory = unsafe path.withCString({ unsafe opendir($0) }) else { throw .system(errno) }
        defer { unsafe closedir(directory) }
        var items: [FileItem] = []
        var isCut = false
        while let entry = unsafe readdir(directory) {
            let name: [UInt8] = unsafe withUnsafeBytes(of: entry.pointee.d_name) { raw in
                unsafe Array(raw.prefix(while: { $0 != 0 }))
            }
            guard let child = path.appending(name) else { continue }
            if items.count >= limit {
                isCut = true
                break
            }
            // One gone since it was named is left out.
            if let item = FileItem.at(child) { items.append(item) }
        }
        return FolderListing(items: items, isCut: isCut)
    }

    /// The room free to this user where `path` is, in bytes.
    package static func freeSpace(at path: FilePath) -> Int64? {
        var status = statvfs()
        guard unsafe path.withCString({ unsafe statvfs($0, &status) }) == 0 else { return nil }
        let blocks = UInt64(status.f_bavail), size = UInt64(status.f_frsize)
        let (bytes, overflow) = blocks.multipliedReportingOverflow(by: size)
        return overflow || bytes > UInt64(Int64.max) ? Int64.max : Int64(bytes)
    }
}
