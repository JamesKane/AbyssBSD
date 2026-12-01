// SPDX-License-Identifier: BSD-2-Clause
//
// What the Finder does to files (PHASE4 S5.6), each test in a folder of its
// own. Nothing outside it is touched.

import Foundation
import Testing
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
        #expect(throws: FileError.originalLeft(from)) { try FileOperations.removeCopied(copied, of: from) }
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
        try FileOperations.removeCopied(copied, of: from)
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
