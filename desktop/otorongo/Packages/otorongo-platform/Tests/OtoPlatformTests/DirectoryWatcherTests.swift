// SPDX-License-Identifier: BSD-2-Clause
//
// The system tells of a change as the change is made (inotify and kqueue queue the event in the same call), so
// each test reads straight after: no waiting, no timing.

import Foundation
import Testing
@_spi(Otorongo) import OtoPlatform

@Suite struct DirectoryWatcherTests {
    private func scratch() -> String {
        let base = ProcessInfo.processInfo.environment["TMPDIR"] ?? NSTemporaryDirectory()
        let dir = base + "/oto-watch-\(UUID().uuidString)"
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        return dir
    }

    @Test func aNewFileInAWatchedFolderIsReported() throws {
        let dir = scratch(); defer { try? FileManager.default.removeItem(atPath: dir) }
        let w = try #require(DirectoryWatcher())
        #expect(w.watch(dir))
        #expect(w.changed().isEmpty)
        FileManager.default.createFile(atPath: dir + "/a", contents: Data())
        #expect(w.changed() == [dir])
        #expect(w.changed().isEmpty)                        // said once
    }

    @Test func manyChangesAreOneReport() throws {
        let dir = scratch(); defer { try? FileManager.default.removeItem(atPath: dir) }
        let w = try #require(DirectoryWatcher())
        w.watch(dir)
        for i in 0 ..< 5 { FileManager.default.createFile(atPath: dir + "/f\(i)", contents: Data()) }
        #expect(w.changed() == [dir])
    }

    @Test func removingAndRenamingAreReported() throws {
        let dir = scratch(); defer { try? FileManager.default.removeItem(atPath: dir) }
        FileManager.default.createFile(atPath: dir + "/a", contents: Data())
        let w = try #require(DirectoryWatcher())
        w.watch(dir)
        try FileManager.default.moveItem(atPath: dir + "/a", toPath: dir + "/b")
        #expect(w.changed() == [dir])
        try FileManager.default.removeItem(atPath: dir + "/b")
        #expect(w.changed() == [dir])
    }

    @Test func aFolderLetGoIsNotReportedAndTwoAreTold() throws {
        let one = scratch(), two = scratch()
        defer { try? FileManager.default.removeItem(atPath: one); try? FileManager.default.removeItem(atPath: two) }
        let w = try #require(DirectoryWatcher())
        w.setWatched([one, two])
        FileManager.default.createFile(atPath: one + "/x", contents: Data())
        FileManager.default.createFile(atPath: two + "/x", contents: Data())
        #expect(Set(w.changed()) == [one, two])
        w.setWatched([two])
        #expect(w.watched == [two])
        FileManager.default.createFile(atPath: one + "/y", contents: Data())
        #expect(w.changed().isEmpty)
    }

    @Test func aFileOrAMissingPathCannotBeWatched() throws {
        let dir = scratch(); defer { try? FileManager.default.removeItem(atPath: dir) }
        FileManager.default.createFile(atPath: dir + "/file", contents: Data())
        let w = try #require(DirectoryWatcher())
        #expect(!w.watch(dir + "/file"))
        #expect(!w.watch(dir + "/nope"))
    }
}
