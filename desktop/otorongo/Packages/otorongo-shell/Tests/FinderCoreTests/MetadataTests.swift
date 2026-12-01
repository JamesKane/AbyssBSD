// SPDX-License-Identifier: BSD-2-Clause
//
// The icons' places (PHASE4 S5.6), in a folder of the test's own: kept in
// attributes where the file system takes them, else in the folder's file.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@testable import FinderCore

@Suite struct MetadataTests {
    private func folder() -> (Folder, FilePath, FilePath) {
        let box = Folder()
        box.directory("d")
        box.directory("other")
        box.file("d/a")
        return (box, FilePath(box.string + "/d")!, FilePath(box.string + "/d/a")!)
    }

    @Test(arguments: [Int32(0), 95])
    func aPlaceIsRememberedForEachSurface(refusal: Int32) {
        let (box, d, a) = folder()
        // 0 stands for the real attributes; else the folder's file.
        let metadata = refusal == 0 ? Metadata() : Metadata(refusingAttributesWith: refusal)
        #expect(metadata.places(of: [a], in: d, on: .window).isEmpty)
        #expect(metadata.put(a, at: IconPlace(x: 160, y: 85), on: .window))
        #expect(metadata.put(a, at: IconPlace(x: 70, y: 300), on: .desktop))
        #expect(metadata.put(a, at: IconPlace(x: 170, y: 90), on: .window))
        #expect(metadata.places(of: [a], in: d, on: .window) == [a: IconPlace(x: 170, y: 90)])
        #expect(metadata.places(of: [a], in: d, on: .desktop) == [a: IconPlace(x: 70, y: 300)])
        withExtendedLifetime(box) {}
    }

    @Test func theFoldersFileTakesAnyNameAndGoesWhenNotNeeded() throws {
        let (box, d, a) = folder()
        let odd = try #require(d.appending(Array("two\nlines 1 2".utf8)))
        let descriptor = odd.withCString { open($0, O_WRONLY | O_CREAT, 0o600) }
        close(descriptor)
        let refusing = Metadata(refusingAttributesWith: 95)
        #expect(refusing.put(odd, at: IconPlace(x: 1, y: 2), on: .window))
        #expect(refusing.put(a, at: IconPlace(x: 3, y: 4), on: .window))
        #expect(refusing.places(of: [a, odd], in: d, on: .window)
                == [a: IconPlace(x: 3, y: 4), odd: IconPlace(x: 1, y: 2)])
        // Once the attributes take them, nothing is left for the file.
        let taking = Metadata()
        #expect(taking.put(a, at: IconPlace(x: 5, y: 6), on: .window))
        #expect(taking.put(odd, at: IconPlace(x: 7, y: 8), on: .window))
        #expect(!FileOperations.exists(d.appending(Metadata.folderFile)!))
        withExtendedLifetime(box) {}
    }

    /// Many at once, as one write of the folder's file: and which could be
    /// kept nowhere is said.
    @Test func manyAreKeptAtOnceAndWhatCannotBeIsSaid() throws {
        let (box, d, a) = folder()
        box.file("d/b")
        let b = d.appending("b")!
        let refusing = Metadata(refusingAttributesWith: 95)
        let places = [(a, IconPlace(x: 1, y: 2)), (b, IconPlace(x: 3, y: 4))]
        #expect(refusing.put(places, on: .window).isEmpty)
        #expect(refusing.places(of: [a, b], in: d, on: .window).count == 2)
        // A file of that name that isn't ours: nowhere to keep them.
        let file = try #require(d.appending(Metadata.folderFile))
        #expect(FileManager.default.createFile(atPath: file.description, contents: Data("notes".utf8)))
        #expect(refusing.put(places, on: .window) == [a, b])
        #expect(FileManager.default.contents(atPath: file.description) == Data("notes".utf8))
        withExtendedLifetime(box) {}
    }

    /// A file moved elsewhere has no place there.
    @Test func aPlaceBelongsToItsFolder() throws {
        let (box, d, a) = folder()
        let metadata = Metadata()
        metadata.put(a, at: IconPlace(x: 160, y: 85), on: .window)
        let other = try #require(FilePath(box.string + "/other"))
        let moved = try FileOperations.move(a, into: other)
        #expect(metadata.places(of: [moved], in: other, on: .window).isEmpty)
        let back = try FileOperations.move(moved, into: d)
        #expect(metadata.places(of: [back], in: d, on: .window) == [back: IconPlace(x: 160, y: 85)])
    }

    /// What isn't a plain file under the folder file's name is left alone,
    /// never waited on or written through; and junk in one is passed over.
    @Test func aStrangeFolderFileIsNotTrusted() throws {
        let (box, d, a) = folder()
        let file = try #require(d.appending(Metadata.folderFile))
        box.file("victim", bytes: 4)
        #expect(file.withCString { symlink(box.string + "/victim", $0) } == 0)
        let refusing = Metadata(refusingAttributesWith: 95)
        #expect(!refusing.put(a, at: IconPlace(x: 1, y: 2), on: .window))
        #expect(refusing.places(of: [a], in: d, on: .window).isEmpty)
        _ = file.withCString { unlink($0) }
        #expect(file.withCString { mkfifo($0, 0o600) } == 0)
        #expect(!refusing.put(a, at: IconPlace(x: 1, y: 2), on: .window))
        #expect(refusing.places(of: [a], in: d, on: .window).isEmpty)
        _ = file.withCString { unlink($0) }
        let junk = Array("w x y a\0w 1 2 ..\0nonsense\0w 9999999999999999999999 1 a\0w 999999999 7 a\0".utf8)
        #expect(FileManager.default.createFile(atPath: file.description, contents: Data(junk)))
        #expect(refusing.places(of: [a], in: d, on: .window) == [a: IconPlace(x: IconPlace.limit, y: 7)])
        // And not written over: what isn't understood would be lost.
        #expect(!refusing.put(a, at: IconPlace(x: 1, y: 1), on: .window))
        #expect(FileManager.default.contents(atPath: file.description) == Data(junk))
    }

    @Test func iconsGoWhereTheyWerePutAndTheRestFillRound() {
        let grid = IconGrid.small
        let none = grid.cells([nil, nil, nil], width: 480)
        #expect(none == [grid.cell(0, width: 480), grid.cell(1, width: 480), grid.cell(2, width: 480)])
        // One put over the grid's first place: the others pass it by.
        let some = grid.cells([nil, IconPlace(x: 10, y: 5), nil], width: 480)
        #expect(some[1].origin == NSPoint(x: 10, y: 5))
        #expect(some[0] == grid.cell(1, width: 480) && some[2] == grid.cell(2, width: 480))
    }
}
