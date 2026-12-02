// SPDX-License-Identifier: BSD-2-Clause
//
// What the Finder remembers about a file (PHASE4 S5.6, D12): where its icon
// was put. **Proposed:** an extended attribute on the file itself, in the
// user's namespace, saying which folder the place is in, so that a file
// moved elsewhere has none there. Where the attribute can't be set (a file
// system that keeps none; on Linux a link or a special file), the folder's
// `.otorongo-folder` has it instead, by name. Never `.DS_Store`.
//
// A window and the desktop count from different corners, so each has its own.

import Foundation
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

/// Where an icon was put. In a window, its cell's top left corner; on the
/// desktop, the picture's middle from the right edge and from the top.
package struct IconPlace: Equatable, Sendable {
    package var x, y: Int
    /// The furthest a place may be, either way.
    package static let limit = 100_000

    package init(x: Int, y: Int) {
        self.x = min(max(x, 0), Self.limit)
        self.y = min(max(y, 0), Self.limit)
    }
}

package enum IconSurface: Sendable {
    case window, desktop

    var attribute: String { self == .window ? "otorongo.place" : "otorongo.desktop" }
    var letter: UInt8 { UInt8(ascii: self == .window ? "w" : "d") }
}

package struct Metadata: Sendable {
    /// The folder's own file, for what has no attributes.
    package static let folderFile = ".otorongo-folder"
    private static let folderFileLimit = 1 << 20
    private static let recordLimit = 10_000
    private static let valueLimit = 64

    private let setAttribute: @Sendable (String, [UInt8], FilePath) -> Int32

    package init() {
        setAttribute = { Platform.setExtendedAttribute($0, $1, at: $2.bytes) }
    }

    /// As on a file system that keeps no attributes (tests).
    package init(refusingAttributesWith error: Int32) {
        setAttribute = { _, _, _ in error }
    }

    // MARK: Reading

    /// The places of those of `files`, all in `folder`, that have one.
    package func places(of files: [FilePath], in folder: FilePath, on surface: IconSurface) -> [FilePath: IconPlace] {
        guard let parent = Self.number(of: folder) else { return [:] }
        var found: [FilePath: IconPlace] = [:]
        var listed: [[UInt8]: IconPlace]?
        for file in files where file.parent == folder {
            if let value = Platform.extendedAttribute(surface.attribute, at: file.bytes, limit: Self.valueLimit),
               let numbers = Self.numbers(value[...], count: 3), numbers[2] == parent {
                found[file] = IconPlace(x: Self.clamped(numbers[0]), y: Self.clamped(numbers[1]))
                continue
            }
            if listed == nil {
                listed = [:]
                for record in records(in: folder) where record.surface == surface.letter {
                    listed?[record.name] = record.place
                }
            }
            if let place = listed?[file.name] { found[file] = place }
        }
        return found
    }

    // MARK: Writing

    /// Remember where `file` was put. False when nowhere would take it.
    @discardableResult
    package func put(_ file: FilePath, at place: IconPlace, on surface: IconSurface) -> Bool {
        put([(file, place)], on: surface).isEmpty
    }

    /// Remember where each was put: those nowhere would take. Each folder's
    /// file is written once however many are kept in it.
    package func put(_ places: [(FilePath, IconPlace)], on surface: IconSurface) -> [FilePath] {
        var refused: [FilePath] = []
        /// By folder: the names whose old records go, and the new ones.
        var changes: [FilePath: (names: Set<[UInt8]>, adding: [Record], files: [FilePath])] = [:]
        for (file, place) in places {
            guard let folder = file.parent, let parent = Self.number(of: folder) else {
                refused.append(file)
                continue
            }
            let value = Array("\(place.x) \(place.y) \(parent)".utf8)
            let error = setAttribute(surface.attribute, value, file)
            if error == ENOENT {
                refused.append(file)
                continue
            }
            // What the folder's file said before is out of date either way.
            changes[folder, default: ([], [], [])].names.insert(file.name)
            if error != 0 {
                changes[folder]!.adding.append(Record(surface: surface.letter, place: place, name: file.name))
                changes[folder]!.files.append(file)
            }
        }
        for (folder, change) in changes {
            if !rewrite(folder, without: change.names, surface: surface.letter, adding: change.adding) {
                // Those the attributes took are kept all the same.
                refused += change.files
            }
        }
        return refused
    }

    // MARK: The folder's file

    /// "w 160 85 name", each ending in a NUL, which no name has.
    private struct Record {
        var surface: UInt8
        var place: IconPlace
        var name: [UInt8]

        var bytes: [UInt8] {
            [surface] + Array(" \(place.x) \(place.y) ".utf8) + name + [0]
        }

        init(surface: UInt8, place: IconPlace, name: [UInt8]) {
            self.surface = surface
            self.place = place
            self.name = name
        }

        init?(_ bytes: ArraySlice<UInt8>) {
            let space = UInt8(ascii: " ")
            let parts = bytes.split(separator: space, maxSplits: 3, omittingEmptySubsequences: false)
            guard parts.count == 4, parts[0].count == 1,
                  let x = Metadata.numbers(parts[1], count: 1), let y = Metadata.numbers(parts[2], count: 1),
                  FilePath.isName(parts[3]) else { return nil }
            surface = parts[0].first!
            place = IconPlace(x: Metadata.clamped(x[0]), y: Metadata.clamped(y[0]))
            name = Array(parts[3])
        }
    }

    /// The folder's records; none when there is no file, or it isn't a plain
    /// one of a reasonable size.
    private func records(in folder: FilePath) -> [Record] { readRecords(folder)?.records ?? [] }

    /// What of the folder's file could be read; `whole` when all of it was
    /// understood, and it may be written again from the records.
    private func readRecords(_ folder: FilePath) -> (records: [Record], whole: Bool)? {
        guard let path = folder.appending(Self.folderFile),
              let bytes = Self.contents(of: path) else { return nil }
        let parts = bytes.split(separator: 0)
        let records = parts.prefix(Self.recordLimit).compactMap { Record($0) }
        return (records, records.count == parts.count && (bytes.isEmpty || bytes.last == 0))
    }

    private static func contents(of path: FilePath) -> [UInt8]? {
        // Never waited on, and never through a link.
        let descriptor = unsafe path.withCString { unsafe open($0, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC) }
        guard descriptor >= 0 else { return nil }
        defer { close(descriptor) }
        var s = stat()
        guard unsafe fstat(descriptor, &s) == 0, s.st_mode & mode_t(S_IFMT) == mode_t(S_IFREG),
              s.st_size <= folderFileLimit else { return nil }
        var bytes: [UInt8] = []
        var chunk = [UInt8](repeating: 0, count: 8192)
        while bytes.count <= folderFileLimit {
            let n = unsafe read(descriptor, &chunk, chunk.count)
            if n < 0 { return nil }
            if n == 0 { break }
            bytes += chunk[0..<n]
        }
        return bytes
    }

    /// Write the folder's file again, whole, in place of the old.
    @discardableResult
    private func rewrite(_ folder: FilePath, without names: Set<[UInt8]>, surface: UInt8,
                         adding: [Record]) -> Bool {
        guard let path = folder.appending(Self.folderFile) else { return false }
        var s = stat()
        let there = unsafe path.withCString { unsafe lstat($0, &s) } == 0
        // Something else by that name isn't ours to replace.
        if there, s.st_mode & mode_t(S_IFMT) != mode_t(S_IFREG) { return false }
        // Nor one of that name that isn't wholly ours: writing it again would
        // lose what wasn't understood.
        let old = readRecords(folder)
        if there, old?.whole != true { return false }
        var records = old?.records ?? []
        let before = records.count
        records.removeAll { names.contains($0.name) && $0.surface == surface }
        if adding.isEmpty, records.count == before { return true }
        records += adding
        if records.isEmpty { return unsafe path.withCString { unsafe unlink($0) } == 0 }
        let bytes = records.suffix(Self.recordLimit).flatMap(\.bytes)
        let unique = "\(getpid()).\(UInt32.random(in: .min ... .max))"
        guard let temporary = folder.appending("\(Self.folderFile).\(unique)") else { return false }
        let descriptor = unsafe temporary.withCString { unsafe open($0, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o644) }
        guard descriptor >= 0 else { return false }
        var written = 0
        while written < bytes.count {
            let n = unsafe bytes.withUnsafeBytes { unsafe write(descriptor, $0.baseAddress! + written, bytes.count - written) }
            if n <= 0 { break }
            written += n
        }
        // On the disk before it takes the old one's place.
        let kept = fsync(descriptor) == 0
        close(descriptor)
        let done = unsafe kept && written == bytes.count && temporary.withCString { from in
            unsafe path.withCString { unsafe rename(from, $0) == 0 }
        }
        if !done { _ = unsafe temporary.withCString { unsafe unlink($0) } }
        return done
    }

    // MARK: Numbers

    /// `count` decimal numbers with spaces between, and nothing else.
    private static func numbers(_ bytes: ArraySlice<UInt8>, count: Int) -> [UInt64]? {
        let parts = bytes.split(separator: UInt8(ascii: " "), omittingEmptySubsequences: false)
        guard parts.count == count else { return nil }
        let numbers = parts.compactMap { part -> UInt64? in
            guard !part.isEmpty, part.count <= 20 else { return nil }
            var value: UInt64 = 0
            for byte in part {
                guard (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(byte) else { return nil }
                let (times, a) = value.multipliedReportingOverflow(by: 10)
                let (sum, b) = times.addingReportingOverflow(UInt64(byte - UInt8(ascii: "0")))
                if a || b { return nil }
                value = sum
            }
            return value
        }
        return numbers.count == count ? numbers : nil
    }

    private static func clamped(_ value: UInt64) -> Int { Int(min(value, UInt64(IconPlace.limit))) }

    /// The folder's number on its volume, which stays when it is renamed.
    private static func number(of folder: FilePath) -> UInt64? {
        var s = stat()
        return unsafe folder.withCString { unsafe stat($0, &s) } == 0 ? UInt64(truncatingIfNeeded: s.st_ino) : nil
    }
}
