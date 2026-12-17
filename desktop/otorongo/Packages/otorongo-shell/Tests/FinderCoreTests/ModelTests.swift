// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder's model (PHASE4 S5.6), over folders the tests make.

import Foundation
import Testing
@testable import FinderCore

#if canImport(Glibc)
import Glibc
#endif

/// A folder of the test's own, removed when it ends.
final class Folder {
    let string = NSTemporaryDirectory() + "oto-finder-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
    var path: FilePath { FilePath(string)! }

    init() { try! FileManager.default.createDirectory(atPath: string, withIntermediateDirectories: true) }
    deinit { try? FileManager.default.removeItem(atPath: string) }

    @discardableResult
    func directory(_ name: String) -> FilePath {
        try! FileManager.default.createDirectory(atPath: string + "/" + name, withIntermediateDirectories: true)
        return FilePath(string + "/" + name)!
    }

    @discardableResult
    func file(_ name: String, bytes: Int = 0) -> FilePath {
        precondition(FileManager.default.createFile(atPath: string + "/" + name,
                                                    contents: Data(repeating: 65, count: bytes)))
        return FilePath(string + "/" + name)!
    }
}

@Suite struct FilePathTests {
    @Test func aPathIsAbsoluteAndOfRealNames() {
        #expect(FilePath("/a//b/")?.description == "/a/b" && FilePath("/")?.description == "/")
        for bad in ["", "a/b", "./a", "/a/./b", "/a/../b", "/..", "/a\u{0}b"] {
            #expect(FilePath(bad) == nil, "\(bad)")
        }
        let path = FilePath("/a/b")!
        #expect(path.parent == FilePath("/a") && path.parent?.parent == .root && FilePath.root.parent == nil)
        #expect(path.name == Array("b".utf8) && FilePath.root.name.isEmpty)
        for bad in ["", ".", "..", "x/y"] { #expect(path.appending(bad) == nil, "\(bad)") }
        #expect(path.appending("...")?.description == "/a/b/...")
        #expect(path.isWithin(FilePath("/a")!) && path.isWithin(path) && path.isWithin(.root))
        #expect(!FilePath("/ab")!.isWithin(FilePath("/a")!) && !FilePath("/a")!.isWithin(path))
    }

    /// A name need not be text: the bytes are what is acted on.
    @Test func aNameThatIsNotTextKeepsItsBytes() throws {
        let folder = Folder()
        let path = try #require(folder.path.appending([0x66, 0xFF, 0x67]))
        let made = path.withCString { open($0, O_CREAT | O_WRONLY, 0o600) }
        // A file system may refuse such a name; then there is nothing to list.
        guard made >= 0 else { return }
        close(made)
        let items = try FolderListing.read(folder.path).items
        #expect(items.map(\.path) == [path])
        #expect(path.exactString == nil && items[0].displayName == "f\u{FFFD}g")
    }
}

@Suite struct ListingTests {
    @Test func whatIsThereIsToldFromItsStatus() throws {
        let folder = Folder()
        folder.directory("Folder"); folder.directory("Tool.app"); folder.directory("Kit.framework")
        folder.directory(".hidden")
        folder.file("notes.txt", bytes: 5000)
        #expect(mkfifo(folder.string + "/pipe", 0o600) == 0)
        #expect(symlink("Folder", folder.string + "/to-folder") == 0)
        #expect(symlink("nowhere", folder.string + "/to-nothing") == 0)
        let listing = try FolderListing.read(folder.path)
        let by = Dictionary(uniqueKeysWithValues: listing.items.map { ($0.displayName, $0) })
        #expect(by.count == 8 && !listing.isCut)
        #expect(by["Folder"]?.kind == .folder && by["Folder"]?.size == nil)
        #expect(by["Tool"]?.kind == .application, "shown without its suffix")
        #expect(by["Kit.framework"]?.kind == .package)
        #expect(by["notes.txt"]?.kind == .document && by["notes.txt"]?.size == 5000)
        #expect(by["pipe"]?.kind == .special && by["pipe"]?.size == nil)
        #expect(by["to-folder"]?.kind == .folder && by["to-folder"]?.isAlias == true)
        #expect(by["to-nothing"]?.isBroken == true && by["to-nothing"]?.kind == .document)
        #expect(by[".hidden"]?.isDotFile == true)
        #expect(Words.kind(by["to-folder"]!) == "Alias")
    }

    @Test func aListingIsCutAtItsLimitAndAFailureIsSaid() throws {
        let folder = Folder()
        for n in 0..<5 { folder.file("f\(n)") }
        let cut = try FolderListing.read(folder.path, limit: 3)
        #expect(cut.items.count == 3 && cut.isCut)
        #expect(throws: FolderListing.Failure.system(ENOENT)) {
            try FolderListing.read(folder.path.appending("missing")!)
        }
        #expect(throws: FolderListing.Failure.system(ENOTDIR)) { try FolderListing.read(folder.path.appending("f0")!) }
        #expect((FolderListing.freeSpace(at: folder.path) ?? 0) > 0)
    }
}

@Suite struct SortingTests {
    private func item(_ name: String, size: Int64? = nil, modified: Int64 = 0, kind: FileKind = .document) -> FileItem {
        FileItem(path: FilePath("/f/" + name)!, kind: kind, size: size, modified: modified)
    }

    @Test func namesAreReadAsAPersonReadsThem() {
        let names = ["file10", "File2", "file1", "iMovie", "Image Capture", "iChat", "a007", "a7b", "a08"]
        let sorted = SortOrder().sorted(names.map { item($0) }).map(\.displayName)
        #expect(sorted == ["a007", "a7b", "a08", "file1", "File2", "file10", "iChat", "Image Capture", "iMovie"])
        #expect(SortOrder.compareNames("a99999999999999999999", "a100000000000000000000") < 0)
        #expect(SortOrder.compareNames("same", "SAME") == 0)
    }

    @Test func otherColumnsSettleTiesByName() {
        let items = [item("b", size: 10, modified: 5), item("a", size: 10, modified: 9),
                     item("c", kind: .folder), item("d", size: 99, modified: 5)]
        func order(_ key: SortKey, _ ascending: Bool = true) -> [String] {
            SortOrder(key, ascending: ascending).sorted(items).map(\.displayName)
        }
        #expect(order(.name, false) == ["d", "c", "b", "a"])
        #expect(order(.size) == ["d", "a", "b", "c"], "largest first, what isn't counted last")
        #expect(order(.modified) == ["a", "b", "d", "c"], "newest first")
        #expect(order(.kind) == ["a", "b", "d", "c"])
        #expect(order(.size, false) == ["c", "a", "b", "d"])
    }
}

@Suite struct WordsTests {
    private var calendar: Calendar {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(identifier: "UTC")!
        return c
    }

    private func at(_ year: Int, _ month: Int, _ day: Int, _ hour: Int, _ minute: Int) -> Int64 {
        let parts = DateComponents(year: year, month: month, day: day, hour: hour, minute: minute)
        return Int64(calendar.date(from: parts)!.timeIntervalSince1970)
    }

    /// The dates of filemanager-3 and -4.
    @Test func datesReadAsTheReferencesDo() {
        let now = Date(timeIntervalSince1970: TimeInterval(at(2002, 8, 20, 15, 0)))
        func says(_ seconds: Int64) -> String { Words.date(seconds, now: now, calendar: calendar) }
        #expect(says(at(2002, 8, 20, 8, 3)) == "Today, 8:03 AM")
        #expect(says(at(2002, 7, 29, 1, 23)) == "7/29/02, 1:23 AM")
        #expect(says(at(1976, 4, 1, 5, 24)) == "4/1/76, 5:24 AM")
        #expect(says(at(2002, 8, 19, 23, 59)) == "Yesterday, 11:59 PM")
        #expect(says(at(2001, 1, 2, 0, 5)) == "1/2/01, 12:05 AM")
        #expect(says(at(2001, 1, 2, 12, 0)) == "1/2/01, 12:00 PM")
    }

    @Test func sizesAndTheStatusLine() {
        #expect(Words.size(nil) == "--" && Words.size(0) == "Zero KB" && Words.size(1) == "1 KB")
        #expect(Words.size(4096) == "4 KB" && Words.size(4097) == "5 KB")
        #expect(Words.size(1_572_864) == "1.5 MB" && Words.size(1_084_479_242) == "1.01 GB")
        #expect(Words.status(count: 21, free: 1_084_479_242) == "21 items, 1.01 GB available")
        #expect(Words.status(count: 2, free: nil) == "2 items")
        #expect(Words.status(count: 1, free: 512) == "1 item, 0 KB available")
        #expect(Words.status(count: 0, free: nil) == "0 items")
        #expect(Words.status(count: 10_000, free: nil, isCut: true) == "first 10000 items")
    }
}

@Suite struct PlacesTests {
    @Test func historyGoesBackAndForwardAndANewPlaceForgetsWhatWasAhead() {
        let a = Place.folder(FilePath("/a")!), b = Place.folder(FilePath("/a/b")!)
        var history = History(.computer)
        #expect(!history.canGoBack && !history.canGoForward && !history.back())
        #expect(history.go(a) && history.go(b) && !history.go(b))
        #expect(history.back() && history.current == a && history.canGoForward)
        #expect(history.back() && history.current == .computer)
        #expect(history.forward() && history.current == a)
        history.go(.computer)
        #expect(!history.canGoForward && history.canGoBack)
        for n in 0..<(History.limit + 5) { history.go(.folder(FilePath("/n\(n)")!)) }
        var steps = 0
        while history.back() { steps += 1 }
        #expect(steps == History.limit)
    }

    @Test func theTopOfTheDiskShowsWhatAMacsDoes() throws {
        let disk = Folder()
        for name in ["Applications", "Library", "System", "home", "etc", "usr", ".snap"] { disk.directory(name) }
        let places = Places(home: disk.directory("home/jim"), root: disk.path, environment: [:], userName: "Jim Midnite")
        let items = try FolderListing.read(disk.path).items
        let shown = SortOrder().sorted(places.shown(items, of: disk.path, all: false))
        #expect(shown.map { places.name(of: $0) }.sorted() == ["Applications", "Library", "System", "Users"])
        #expect(places.shown(items, of: disk.path, all: true).count == items.count)
        #expect(places.title(.folder(disk.path)) == "Otorongo" && places.title(.computer) == "Jim Midnite\u{2019}s Computer")
        #expect(places.title(.folder(disk.path.appending("home")!)) == "Users")
        #expect(places.title(.folder(places.trash)) == "Trash")
        #expect(places.parent(of: .folder(disk.path)) == .computer && places.parent(of: .computer) == nil)
        #expect(places.parent(of: .folder(places.home)) == .folder(disk.path.appending("home")!))
        // Below the top only dot files are left out, and a /Users is itself.
        disk.directory("Users")
        let again = places.shown(try FolderListing.read(disk.path).items, of: disk.path, all: false)
        #expect(again.map { places.name(of: $0) }.sorted() == ["Applications", "Library", "System", "Users"])
        #expect(!again.contains { $0.path == disk.path.appending("home") })
    }

    /// ADR-0008: the Applications of the top of the disk are /usr/local/Applications, with no link at /.
    @Test func theTopOfTheDiskShowsUsrLocalApplicationsAsApplications() throws {
        let disk = Folder()
        for name in ["Library", "System", "etc", "usr/local/Applications"] { disk.directory(name) }
        let places = Places(home: disk.directory("home/jim"), root: disk.path, environment: [:], userName: "Jim Midnite")
        #expect(places.applications == disk.path.appending("usr")!.appending("local")!.appending("Applications")!)
        let shown = places.shown(try FolderListing.read(disk.path).items, of: disk.path, all: false)
        #expect(shown.map { places.name(of: $0) }.sorted() == ["Applications", "Library", "System", "Users"])
        #expect(shown.contains { $0.path == places.applications })
        // A link at / is the same folder: not listed twice.
        #expect(symlink(places.applications.description, disk.string + "/Applications") == 0)
        let linked = Places(home: places.home, root: disk.path, environment: [:], userName: "Jim")
        #expect(linked.shown(try FolderListing.read(disk.path).items, of: disk.path, all: false)
            .filter { linked.name(of: $0) == "Applications" }.count == 1)
    }
}
