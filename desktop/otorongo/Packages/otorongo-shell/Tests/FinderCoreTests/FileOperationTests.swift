// SPDX-License-Identifier: BSD-2-Clause
//
// What the Finder does to files (PHASE4 S5.6), each test in a folder of its
// own. Nothing outside it is touched.

import Foundation
import Testing
@_spi(Otorongo) import OtoPlatform
@testable import FinderCore

#if canImport(Glibc)
import Glibc
#endif

private func text(_ path: String) -> String? { try? String(contentsOfFile: path, encoding: .utf8) }

private func link(_ path: String) -> String? { try? FileManager.default.destinationOfSymbolicLink(atPath: path) }

private func put(_ string: String, _ path: String) {
    try! Data(string.utf8).write(to: URL(fileURLWithPath: path))
}

@Suite struct FileOperationTests {
    @Test func newFoldersAndDuplicatesTakeFreeNames() throws {
        let box = Folder()
        let first = try FileOperations.makeFolder(in: box.path)
        let second = try FileOperations.makeFolder(in: box.path)
        #expect(first.description.hasSuffix("/untitled folder"))
        #expect(second.description.hasSuffix("/untitled folder 2"))
        put("x", box.string + "/notes.txt")
        let copy = try FileOperations.duplicate(box.path.appending("notes.txt")!)
        let again = try FileOperations.duplicate(box.path.appending("notes.txt")!)
        #expect(copy.description.hasSuffix("/notes copy.txt") && again.description.hasSuffix("/notes copy 2.txt"))
        #expect(text(again.description) == "x")
        // A name as long as can be keeps within it, between characters.
        let long = String(repeating: "é", count: 120) + ".txt"
        put("y", box.string + "/" + long)
        let copied = try FileOperations.duplicate(box.path.appending(long)!)
        #expect(copied.name.count <= 255 && String(validating: copied.name, as: UTF8.self) != nil)
        #expect(copied.description.hasSuffix(" copy.txt"))
    }

    @Test func renamingRefusesANameTakenOrNoName() throws {
        let box = Folder()
        put("a", box.string + "/a")
        put("b", box.string + "/b")
        let a = box.path.appending("a")!
        #expect(throws: FileError.exists(box.path.appending("b")!)) { try FileOperations.rename(a, to: "b") }
        for bad in ["", ".", "..", "x/y", String(repeating: "n", count: 256)] {
            #expect(throws: FileError.badName) { try FileOperations.rename(a, to: bad) }
        }
        #expect(text(box.string + "/a") == "a" && text(box.string + "/b") == "b")
        let renamed = try FileOperations.rename(a, to: "c")
        #expect(text(renamed.description) == "a" && !FileOperations.exists(a))
        #expect(try FileOperations.rename(renamed, to: "c") == renamed)
    }

    @Test func aMoveNeverWritesOverOrGoesIntoItself() throws {
        let box = Folder()
        let from = box.directory("from"), to = box.directory("to")
        box.directory("from/tree/deep")
        put("1", box.string + "/from/tree/deep/file")
        put("mine", box.string + "/from/same")
        put("theirs", box.string + "/to/same")
        #expect(throws: FileError.exists(to.appending("same")!)) {
            try FileOperations.move(from.appending("same")!, into: to)
        }
        #expect(text(box.string + "/to/same") == "theirs")
        let tree = from.appending("tree")!
        for inside in [tree, tree.appending("deep")!] {
            #expect(throws: FileError.intoItself) { try FileOperations.move(tree, into: inside) }
            #expect(throws: FileError.intoItself) { try FileOperations.copy(tree, into: inside) }
        }
        // Through a link that leads back in, too.
        #expect(symlink(box.string + "/from/tree/deep", box.string + "/back") == 0)
        #expect(throws: FileError.intoItself) { try FileOperations.move(tree, into: box.path.appending("back")!) }
        let moved = try FileOperations.move(tree, into: to)
        #expect(text(moved.description + "/deep/file") == "1" && !FileOperations.exists(tree))
        #expect(try FileOperations.move(moved, into: to) == moved, "where it is already")
    }

    @Test func aCopyKeepsLinksAsLinksAndRefusesAPipeWholly() throws {
        let box = Folder()
        let tree = box.directory("tree"), out = box.directory("out"), other = box.directory("outside")
        put("precious", box.string + "/outside/precious")
        #expect(symlink(other.description, box.string + "/tree/way-out") == 0)
        put("1", box.string + "/tree/file")
        _ = chmod(box.string + "/tree/file", 0o751)
        let copy = try FileOperations.copy(tree, into: out)
        #expect(link(copy.description + "/way-out") == other.description)
        var s = stat()
        #expect(stat(copy.description + "/file", &s) == 0 && s.st_mode & 0o777 == 0o751)
        #expect(mkfifo(box.string + "/tree/pipe", 0o600) == 0)
        let again = box.directory("again")
        #expect(throws: FileError.cannotCopy(tree.appending("pipe")!)) {
            try FileOperations.copy(tree, into: again)
        }
        #expect(try FileOperations.names(in: again).isEmpty, "nothing half made is left")
        #expect(text(box.string + "/outside/precious") == "precious")
    }

    /// Taking apart goes down through folders and never through a link.
    @Test func removingFollowsNoLinkOut() throws {
        let box = Folder()
        let doomed = box.directory("doomed")
        box.directory("doomed/inner")
        let keep = box.directory("keep")
        put("kept", box.string + "/keep/file")
        #expect(symlink(keep.description, box.string + "/doomed/inner/to-keep") == 0)
        #expect(symlink(box.string + "/keep/file", box.string + "/doomed/to-file") == 0)
        try FileOperations.remove(doomed)
        #expect(!FileOperations.exists(doomed) && text(box.string + "/keep/file") == "kept")
        #expect(throws: FileError.badName) { try FileOperations.remove(.root) }
    }
}

/// A move to another volume takes away only what it copied.
@Suite struct CarefulRemovalTests {
    @Test func whatChangedOrAppearedSinceTheCopyStays() throws {
        let box = Folder()
        box.directory("from/sub")
        put("a", box.string + "/from/a")
        put("b", box.string + "/from/sub/b")
        put("c", box.string + "/from/c")
        let from = FilePath(box.string + "/from")!, to = FilePath(box.string + "/to")!
        let copied = try FileOperations.copyTree(from, to: to)
        put("new", box.string + "/from/sub/new")
        put("changed since", box.string + "/from/c")
        #expect(throws: FileError.originalLeft(from)) { try FileOperations.removeCopied(copied.copied, of: from) }
        #expect(text(box.string + "/from/sub/new") == "new")
        #expect(text(box.string + "/from/c") == "changed since")
        #expect(text(box.string + "/from/a") == nil && text(box.string + "/from/sub/b") == nil)
        #expect(text(box.string + "/to/sub/b") == "b")
    }

    @Test func whatIsAsItWasGoes() throws {
        let box = Folder()
        box.directory("from/sub")
        put("a", box.string + "/from/sub/a")
        let from = FilePath(box.string + "/from")!
        let copied = try FileOperations.copyTree(from, to: FilePath(box.string + "/to")!)
        try FileOperations.removeCopied(copied.copied, of: from)
        #expect(!FileOperations.exists(from))
    }
}

/// A move between two file systems, for real: the test's folder and one in
/// the session's runtime folder, where that is another.
@Suite struct AcrossVolumesTests {
    private static var runtime: String? {
        guard let path = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"] else { return nil }
        var a = stat(), b = stat()
        let own = ProcessInfo.processInfo.environment["TMPDIR"] ?? NSTemporaryDirectory()
        guard stat(path, &a) == 0, stat(own, &b) == 0, a.st_dev != b.st_dev, access(path, W_OK) == 0 else { return nil }
        return path
    }

    @Test(.enabled(if: AcrossVolumesTests.runtime != nil))
    func aFolderMovedAcrossArrivesWholeAndLeavesNothing() throws {
        let box = Folder()
        let far = try #require(Self.runtime) + "/oto-across-\(getpid())"
        #expect(mkdir(far, 0o700) == 0)
        let there = try #require(FilePath(far))
        defer { try? FileOperations.remove(there) }
        box.directory("from/sub")
        put("a", box.string + "/from/sub/a")
        #expect(symlink("/nowhere", box.string + "/from/link") == 0)
        let moved = try FileOperations.move(try #require(FilePath(box.string + "/from")), into: there)
        #expect(text(far + "/from/sub/a") == "a" && link(far + "/from/link") == "/nowhere")
        #expect(moved.description == far + "/from" && !FileOperations.exists(FilePath(box.string + "/from")!))
    }
}

/// The whole of a move to another volume, on any host: the rename says it is
/// another.
@Suite struct MoveAcrossTests {
    private static func means(attributes: (@Sendable (FilePath, FilePath) -> Int32)? = nil) -> FileOperations.Means {
        var means = FileOperations.Means.system
        means.rename = { _, _ in EXDEV }
        if let attributes { means.attributes = attributes }
        return means
    }

    private func tree(_ box: Folder) -> (FilePath, FilePath) {
        box.directory("from/sub")
        put("a", box.string + "/from/a")
        put("b", box.string + "/from/sub/b")
        #expect(link(box.string + "/from/a", box.string + "/from/sub/a again") == 0)
        #expect(symlink("a", box.string + "/from/way") == 0)
        return (FilePath(box.string + "/from")!, FilePath(box.string + "/to")!)
    }

    private func attribute(_ name: String, _ path: String) -> String? {
        Platform.extendedAttribute(name, at: Array(path.utf8), limit: 100).map { String(decoding: $0, as: UTF8.self) }
    }

    private func set(_ name: String, _ value: String, _ path: String) {
        #expect(Platform.setExtendedAttribute(name, Array(value.utf8), at: Array(path.utf8)) == 0)
    }

    private func number(_ path: String) -> [UInt64] {
        var s = stat()
        #expect(lstat(path, &s) == 0)
        return [UInt64(truncatingIfNeeded: s.st_ino), UInt64(truncatingIfNeeded: s.st_nlink)]
    }

    @Test func attributesAndASecondNameGoWithIt() throws {
        let box = Folder()
        let (from, to) = tree(box)
        set("test.colour", "red", box.string + "/from/a")
        set("test.folder", "yes", box.string + "/from/sub")
        set("otorongo.place", "1 2 3", box.string + "/from/sub/b")
        // Read only: its attributes go on before its mode does.
        set("test.locked", "kept", box.string + "/from/sub/b")
        #expect(chmod(box.string + "/from/sub/b", 0o400) == 0)
        try FileOperations.relocate(from, to: to, by: Self.means())
        #expect(!FileOperations.exists(from))
        #expect(attribute("test.colour", box.string + "/to/a") == "red")
        #expect(attribute("test.folder", box.string + "/to/sub") == "yes")
        #expect(attribute("test.locked", box.string + "/to/sub/b") == "kept")
        // The icon's place was the old folder's.
        #expect(attribute("otorongo.place", box.string + "/to/sub/b") == nil)
        let one = number(box.string + "/to/a")
        #expect(one == number(box.string + "/to/sub/a again") && one[1] == 2)
        #expect(link(box.string + "/to/way") == "a")
    }

    @Test func whatCannotBeCarriedLeavesTheOriginalToo() throws {
        let box = Folder()
        let (from, to) = tree(box)
        #expect(throws: FileError.originalLeft(from)) {
            try FileOperations.relocate(from, to: to, by: Self.means(attributes: { _, _ in ENOTSUP }))
        }
        #expect(text(box.string + "/from/sub/b") == "b" && text(box.string + "/to/sub/b") == "b")
        // A plain copy goes on without it.
        let copy = try FileOperations.copy(from, into: FilePath(box.directory("else").description)!)
        #expect(FileOperations.exists(copy))
    }

    private static func run(_ program: String, _ arguments: [String]) -> String? {
        for folder in ["/usr/bin/", "/bin/"] where access(folder + program, X_OK) == 0 {
            let process = Process(), out = Pipe()
            process.executableURL = URL(fileURLWithPath: folder + program)
            process.arguments = arguments
            process.standardOutput = out
            process.standardError = Pipe()
            guard (try? process.run()) != nil else { return nil }
            let data = out.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            return process.terminationStatus == 0 ? String(decoding: data, as: UTF8.self) : nil
        }
        return nil
    }

    /// An entry for another user, as this host's file system writes one; nil
    /// where it takes none.
    private static var entry: String? {
        let box = Folder()
        put("x", box.string + "/probe")
        for entry in ["u:0:r", "u:0:r::allow"] where run("setfacl", ["-m", entry, box.string + "/probe"]) != nil {
            return entry
        }
        return nil
    }

    @Test(.enabled(if: MoveAcrossTests.entry != nil))
    func anAccessListGoesWithIt() throws {
        let box = Folder()
        let (from, to) = tree(box)
        let entry = try #require(Self.entry)
        #expect(Self.run("setfacl", ["-m", entry, box.string + "/from/sub/b"]) != nil)
        func list(_ path: String) -> [Substring] {
            (Self.run("getfacl", [path]) ?? "").split(separator: "\n").filter { !$0.hasPrefix("#") }
        }
        let before = list(box.string + "/from/sub/b")
        #expect(before.count > 3)
        try FileOperations.relocate(from, to: to, by: Self.means())
        #expect(list(box.string + "/to/sub/b") == before)
    }
}

/// What is on a disk mounted inside something is never deleted with it, nor
/// moved away. No test can mount one: the folder called "disk" stands for it.
@Suite struct MountedInsideTests {
    private static let disk: FileOperations.Boundary = { path, _, _ in path.name == Array("disk".utf8) }

    private func tree(_ box: Folder) -> FilePath {
        box.directory("thing/sub/disk")
        put("theirs", box.string + "/thing/sub/disk/file")
        put("mine", box.string + "/thing/mine")
        return FilePath(box.string + "/thing")!
    }

    @Test func removingStopsAtAMountedDisk() throws {
        let box = Folder()
        let thing = tree(box)
        #expect(throws: FileError.self) { try FileOperations.remove(thing, at: Self.disk) }
        #expect(text(box.string + "/thing/sub/disk/file") == "theirs")
        #expect(throws: FileError.self) {
            try FileOperations.remove(try #require(thing.appending("sub")?.appending("disk")), at: Self.disk)
        }
        #expect(text(box.string + "/thing/sub/disk/file") == "theirs")
    }

    @Test func aMoveToAnotherVolumeTakesNothingFromAMountedDisk() throws {
        let box = Folder()
        let thing = tree(box)
        var means = FileOperations.Means.system
        means.rename = { _, _ in EXDEV }
        means.boundary = Self.disk
        let to = try #require(FilePath(box.string + "/to"))
        #expect(throws: FileError.self) { try FileOperations.relocate(thing, to: to, by: means) }
        #expect(text(box.string + "/thing/sub/disk/file") == "theirs" && text(box.string + "/thing/mine") == "mine")
        #expect(!FileOperations.exists(to), "and no part of a copy stays")
    }

    /// The system's own answer: another device, or somewhere a volume is
    /// mounted, which may be the same device (a Linux bind mount).
    @Test func theSystemKnowsADeviceAndAMountPoint() throws {
        let box = Folder()
        let here = try #require(FilePath(box.string))
        #expect(!FileOperations.isMounted(here, device: 5, parent: 5, mounts: []))
        #expect(FileOperations.isMounted(here, device: 6, parent: 5, mounts: []))
        #expect(FileOperations.isMounted(here, device: 5, parent: 5, mounts: [here.bytes]))
        #expect(FileOperations.Means.system.boundary(.root, 1, 1), "the root is mounted somewhere")
    }

    @Test func emptyingTheTrashRemovesWhatHasNoDiskInIt() throws {
        let box = Folder()
        box.directory("thing")
        let thing = try #require(FilePath(box.string + "/thing"))
        try FileOperations.remove(thing)
        #expect(!FileOperations.exists(thing))
    }
}

@Suite struct TrashTests {
    private func trash(_ box: Folder, volumes: [FilePath] = []) -> Trash {
        box.directory("home")
        return Trash(home: FilePath(box.string + "/home/.local/share/Trash")!,
                     user: FilePath(box.string + "/home")!, volumes: { volumes })
    }

    @Test func whatIsThrownAwayIsKeptWithWhereItWasFrom() throws {
        let box = Folder()
        let t = trash(box)
        box.directory("home/work")
        put("one", box.string + "/home/work/a b%.txt")
        let first = try t.put(FilePath(box.string + "/home/work/a b%.txt")!,
                              now: Date(timeIntervalSince1970: 0))
        #expect(first == t.files.appending("a b%.txt"))
        #expect(text(first.description) == "one")
        let note = try #require(text(t.home.description + "/info/a b%.txt.trashinfo"))
        #expect(note.hasPrefix("[Trash Info]\nPath=\(box.string)/home/work/a%20b%25.txt\nDeletionDate=19"), "\(note)")
        // `~/.Trash` leads there, as a Mac's does.
        #expect(link(box.string + "/home/.Trash") == t.files.description)
        put("two", box.string + "/home/work/a b%.txt")
        let second = try t.put(FilePath(box.string + "/home/work/a b%.txt")!)
        #expect(second == t.files.appending("a b% 2.txt") && text(first.description) == "one")
        #expect(t.contents.count == 2 && !t.isEmpty && t.isInTrash(second))
        #expect(throws: FileError.intoItself) { try t.put(second) }
    }

    @Test func whatHoldsTheTrashCannotGoIn() throws {
        let box = Folder()
        let t = trash(box)
        try t.prepare()
        for held in ["/home", "/home/.local", "/home/.local/share/Trash"] {
            #expect(throws: FileError.intoItself, "\(held)") { try t.put(FilePath(box.string + held)!) }
        }
        #expect(throws: FileError.intoItself) { try t.put(box.path) }
        // By any way to them.
        #expect(symlink(box.string, box.string + "/way") == 0)
        #expect(throws: FileError.intoItself) { try t.put(FilePath(box.string + "/way/home")!) }
        #expect(FileOperations.exists(t.files))
        // Nor a trash's own folders, the information among them.
        for own in ["/info", "/files"] {
            #expect(throws: FileError.intoItself, "\(own)") { try t.put(FilePath(t.home.description + own)!) }
        }
    }

    /// Emptying takes only what is in a trash, and never what a link in one
    /// leads to.
    @Test func emptyingDeletesOnlyWhatIsInATrash() throws {
        let box = Folder()
        let volume = box.directory("volume")
        let keep = box.directory("keep")
        put("kept", box.string + "/keep/file")
        let uid = getuid()
        box.directory("volume/.Trash-\(uid)/files/old")
        box.directory("volume/.Trash-\(uid)/info")
        put("note", box.string + "/volume/.Trash-\(uid)/info/old.trashinfo")
        let t = trash(box, volumes: [volume])
        try t.prepare()
        #expect(symlink(keep.description, t.files.description + "/link-out") == 0)
        #expect(symlink(box.string + "/keep/file", box.string + "/volume/.Trash-\(uid)/files/old/file-link") == 0)
        #expect(t.contents.count == 2)
        #expect(t.empty().isEmpty)
        #expect(t.isEmpty && text(box.string + "/keep/file") == "kept")
        #expect(!FileManager.default.fileExists(atPath: box.string + "/volume/.Trash-\(uid)/info/old.trashinfo"))
    }

    /// A trash that is a link, which another could have planted, is no trash:
    /// emptying leaves what it leads to alone.
    @Test func aPlantedLinkIsNoTrash() throws {
        let box = Folder()
        let volume = box.directory("volume")
        let victim = box.directory("victim/files")
        put("kept", victim.description + "/file")
        #expect(symlink(box.string + "/victim", box.string + "/volume/.Trash-\(getuid())") == 0)
        let t = trash(box, volumes: [volume])
        try t.prepare()
        #expect(t.contents.isEmpty && t.empty().isEmpty)
        #expect(text(victim.description + "/file") == "kept")
        // Nor a `files` that is one.
        let other = box.directory("other")
        box.directory("other/.Trash-\(getuid())")
        #expect(symlink(victim.description, box.string + "/other/.Trash-\(getuid())/files") == 0)
        let u = trash(box, volumes: [other])
        #expect(u.empty().isEmpty && text(victim.description + "/file") == "kept")
    }
}
