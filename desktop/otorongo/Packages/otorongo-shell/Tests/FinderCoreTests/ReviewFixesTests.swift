// SPDX-License-Identifier: BSD-2-Clause
//
// What the review of the hung-drive work found (PHASE4 S5.6): each case
// failed before its fix.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@testable import FinderCore

@MainActor private var kept: [AnyObject] = []

@MainActor private func open(_ system: FakeSystem, _ place: String, mode: ViewMode = .icons) -> BrowserWindow {
    NSApplication.shared._backend = OffscreenBackendProvider()
    let browser = BrowserWindow(system: system, place: .folder(FilePath(place)!), viewMode: mode)
    browser.show()
    kept += [browser, system]
    return browser
}

@MainActor private func shown(_ browser: BrowserWindow) -> [String] {
    browser.viewMode == .icons ? browser.iconView.entries.map(\.name) : browser.listView.selectedEntries.map(\.name)
}

@MainActor @Suite(.serialized) struct ReviewFixesTests {
    /// Another view of the same window must not show the last place's rows
    /// under the next one's name, where they can be chosen.
    @Test func switchingViewsInAPlaceBeingReadShowsNothingOfTheLast() {
        let system = FakeSystem()
        let b = open(system, "/Applications", mode: .list)
        b.setViewMode(.icons)
        system.holdsLoads = true
        b.go(.folder(FilePath("/Applications/Games")!))
        b.setViewMode(.list)
        #expect(b.content.entries.isEmpty)
        b.listView.outline.selectAll(nil)
        #expect(b.selectedEntries.isEmpty && b.listView.outline.numberOfRows == 0, "\(b.listView.outline.numberOfRows)")
        b.setViewMode(.icons)
        #expect(b.iconView.entries.isEmpty)
    }

    /// A read that lands while another is still to come runs nothing that
    /// waits for the latest: what it waits for isn't there.
    @Test func whatWaitsIsRunWhenTheLatestReadLands() {
        let system = FakeSystem()
        let b = open(system, "/Applications")
        system.holdsLoads = true
        b.reload()
        b.reload()
        var ran = 0
        b.whenShown { ran += 1 }
        #expect(system.held.count == 2 && ran == 0)
        system.held[0].land()
        #expect(ran == 0, "the older read says nothing of the new thing")
        system.held[1].land()
        #expect(ran == 1)
    }

    @Test func theDesktopsWaitingAlsoWaitsForTheLatest() throws {
        let system = FakeSystem()
        system.folders["/Users/kim/Desktop"] = ["note"]
        NSApplication.shared._backend = OffscreenBackendProvider()
        let finder = FinderApp(system: system)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1024, height: 768), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DesktopView(frame: NSRect(x: 0, y: 0, width: 1024, height: 768))
        window.contentView = view
        kept += [finder, window]
        finder.show(desktop: view)
        system.holdsLoads = true
        finder.reloadDesktop()
        finder.reloadDesktop()
        var ran = 0
        finder.whenDesktopShown { ran += 1 }
        system.held[0].land()
        #expect(ran == 0)
        system.held[1].land()
        #expect(ran == 1)
    }

    /// What is in an open folder of a list is known to the Finder, so that an
    /// application renamed there keeps its ".app".
    @Test func anApplicationInAnOpenListFolderIsKnown() {
        let system = FakeSystem()
        NSApplication.shared._backend = OffscreenBackendProvider()
        let finder = FinderApp(system: system)
        let b = finder.newWindow(.folder(FilePath("/Applications")!))
        b.setViewMode(.list)
        b.listView.expand(named: "Games")
        let app = FilePath("/Applications/Games/Chess.app")!
        #expect(finder.knownItem(at: app)?.kind == .application)
        kept += [finder]
    }

    /// A list's folder that was opened and shut isn't read again at every
    /// reload; and what lands for an order that has gone isn't kept.
    @Test func aShutFolderIsNotReadAgainAndAnOldOrderIsDropped() {
        let system = FakeSystem()
        let b = open(system, "/Applications", mode: .list)
        b.listView.expand(named: "Games")
        let games = Place.folder(FilePath("/Applications/Games")!)
        b.listView.outline.collapseItem(b.listView.outline.item(atRow: 1))
        system.requested = []
        b.reload()
        b.reload()
        #expect(!system.requested.contains(games))
        // Open again with its read held, the order changes, then it lands.
        system.holdsLoads = true
        b.listView.expand(named: "Games")
        #expect(system.requested.contains(games))
        let child = system.held.count - 1
        b.listSort(SortOrder(.name, ascending: false))
        system.held[child].land()
        let item = FileItem(path: FilePath("/Applications/Games")!, kind: .folder)
        #expect(b.listEntries(in: item) == nil, "the old order's answer is not kept")
    }

    /// A lookup that failed, and an answer that went stale, aren't kept for
    /// the session.
    @Test func aDeviceLookedUpAndNotAnsweredIsAskedAgain() {
        let system = FakeSystem()
        NSApplication.shared._backend = OffscreenBackendProvider()
        let finder = FinderApp(system: system)
        kept += [finder]
        system.deviceAnswers = [nil, 7, 7]
        let a = FilePath("/elsewhere/a")!, folder = FilePath("/there")!
        #expect(finder.dropAction([a], onto: folder) == nil, "no answer: refused")
        #expect(finder.dropAction([a], onto: folder) == .move, "asked again, and answered")
    }

    @Test func aDeviceAnswerIsOnlyKeptAWhile() {
        let system = FakeSystem()
        NSApplication.shared._backend = OffscreenBackendProvider()
        let finder = FinderApp(system: system)
        kept += [finder]
        system.deviceAnswers = [7, 7, 8, 8]
        let a = FilePath("/elsewhere/a")!, folder = FilePath("/there")!
        #expect(finder.dropAction([a], onto: folder) == .move)
        finder.forgetDevices()
        system.deviceAnswers = [9, 8]
        #expect(finder.dropAction([a], onto: folder) == .copy, "a disk mounted since is seen")
    }

    /// Emptying takes away what was in the Trash when it was confirmed, and
    /// nothing put there since.
    @Test func emptyingTakesOnlyWhatWasConfirmed() throws {
        let box = Folder()
        let home = box.directory("home")
        box.file("home/a")
        box.file("home/b")
        let trash = Trash(home: home.appending("trash")!, user: home)
        let a = try trash.put(FilePath(box.string + "/home/a")!)
        let folder = try #require(a.parent)
        let b = try trash.put(FilePath(box.string + "/home/b")!)
        #expect(trash.empty(filesFolder: folder, only: [a]).isEmpty)
        #expect(!FileOperations.exists(a) && FileOperations.exists(b))
        // What isn't in that trash's files isn't touched, though named.
        let stranger = FilePath(box.string + "/home/keep")!
        box.file("home/keep")
        #expect(trash.empty(filesFolder: folder, only: [stranger]).isEmpty)
        #expect(FileOperations.exists(stranger))
    }
}
