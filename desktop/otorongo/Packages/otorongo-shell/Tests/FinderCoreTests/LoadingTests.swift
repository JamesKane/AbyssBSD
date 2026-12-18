// SPDX-License-Identifier: BSD-2-Clause
//
// Reading what a window shows, off the main thread (PHASE4 S5.6): one disk
// that hangs stops the window showing it and nothing else; nothing stale is
// shown or chosen; what waits for a read runs when it lands.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@testable import FinderCore

@MainActor private var held: [AnyObject] = []

/// A reader of disks the test controls: which thread asked, and which folders
/// wait to be let go.
private final class Reader: @unchecked Sendable {
    private let lock = NSLock()
    private var threads: [Bool] = []
    private var gates: [FilePath: DispatchSemaphore] = [:]
    private var calls: [FilePath: Int] = [:]

    var onMain: Int { lock.withLock { threads.count { $0 } } }
    var elsewhere: Int { lock.withLock { threads.count { !$0 } } }
    func calls(to path: FilePath) -> Int { lock.withLock { calls[path] ?? 0 } }

    /// Reads of `path` wait for `release`.
    func hold(_ path: FilePath) { lock.withLock { gates[path] = DispatchSemaphore(value: 0) } }
    func release(_ path: FilePath) {
        let gate = lock.withLock { gates[path] }
        gate?.signal()
    }
    func releaseAll() {
        let all = lock.withLock { Array(gates.values) }
        for gate in all { for _ in 0..<8 { gate.signal() } }
    }

    private func note(_ path: FilePath) {
        let gate: DispatchSemaphore? = lock.withLock {
            threads.append(Thread.isMainThread)
            calls[path, default: 0] += 1
            return gates[path]
        }
        gate?.wait()
    }

    var reads: Reads {
        Reads(listing: { [self] (path) throws(FolderListing.Failure) in
            note(path)
            return try FolderListing.read(path)
        }, item: { [self] path in
            note(path)
            return FileItem.at(path)
        })
    }
}

@MainActor private func spin(until done: () -> Bool, seconds: Double = 2) -> Bool {
    let until = Date(timeIntervalSinceNow: seconds)
    while !done(), Date() < until { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.005)) }
    return done()
}

@MainActor private func names(_ browser: BrowserWindow) -> [String] { browser.content.entries.map(\.name) }

@MainActor @Suite(.serialized) struct LoadingTests {
    @MainActor private struct Setup {
        let box = Folder()
        let reader = Reader()
        let system: LocalSystem
        let finder: FinderApp

        init() {
            let app = NSApplication.shared
            for window in app.windows { window.delegate = nil; window.close() }
            app._backend = OffscreenBackendProvider()
            let home = box.directory("home")
            box.directory("home/hung")
            box.file("home/hung/stuck")
            box.directory("home/fine/inner")
            box.file("home/fine/a.txt")
            box.file("home/fine/b.txt")
            box.directory("home/other")
            box.file("home/other/o.txt")
            system = LocalSystem(places: Places(home: home, userName: "Kim"),
                                 trash: Trash(home: home.appending("trash")!, user: home))
            system.reads = reader.reads
            finder = FinderApp(system: system)
            held.append(finder)
        }

        func path(_ relative: String) -> FilePath { FilePath(box.string + "/home/" + relative)! }
    }

    /// The claim: the main thread makes no file-system call on a folder it
    /// shows. Listing, times and statuses all come from another thread.
    @Test func theMainThreadReadsNoFolderItShows() throws {
        let s = Setup()
        let browser = s.finder.newWindow(.folder(s.path("fine")))
        #expect(spin { browser.isLoaded && names(browser) == ["a.txt", "b.txt", "inner"] })
        s.finder.checkForChanges()
        var told: FileItem?
        var asked = false
        s.system.status(of: s.path("fine/a.txt")) { told = $0; asked = true }
        #expect(spin { asked })
        #expect(told?.path == s.path("fine/a.txt"))
        _ = spin(until: { false }, seconds: 0.1)
        #expect(s.reader.elsewhere > 0 && s.reader.onMain == 0)
    }

    /// One folder hangs: its window shows nothing yet, and another window,
    /// the desktop's loading and a time check all go on.
    @Test func aHungFolderStopsOnlyItsOwnWindow() throws {
        let s = Setup()
        defer { s.reader.releaseAll() }
        s.reader.hold(s.path("hung"))
        let stuck = s.finder.newWindow(.folder(s.path("hung")))
        let fine = s.finder.newWindow(.folder(s.path("fine")))
        #expect(spin { fine.isLoaded })
        #expect(names(fine) == ["a.txt", "b.txt", "inner"])
        #expect(!stuck.isLoaded && names(stuck).isEmpty, "it shows nothing, and is waited for")
        // Asking again for the one that hangs starts no second read of it.
        stuck.reload()
        stuck.reload()
        _ = spin(until: { false }, seconds: 0.05)
        #expect(s.reader.calls(to: s.path("hung")) == 1, "one read waiting, not one for each ask")
        let waiting = s.reader.calls(to: s.path("hung"))
        // Each read waits twice (the folder's time, then its listing), and the
        // one asked for since waits behind the first.
        for _ in 0..<4 { s.reader.release(s.path("hung")) }
        #expect(spin { stuck.isLoaded })
        #expect(names(stuck) == ["stuck"] && waiting >= 1)
    }

    /// Goes to a place and away before it is read: when it lands it is
    /// dropped, and nothing of the first stays under the second's name.
    @Test func whatLandsForAPlaceLeftIsDroppedAndNothingStaleStays() throws {
        let s = Setup()
        defer { s.reader.releaseAll() }
        let browser = s.finder.newWindow(.folder(s.path("fine")))
        #expect(spin { browser.isLoaded })
        browser.select(files: [s.path("fine/a.txt")])
        #expect(browser.selectedEntries.count == 1)
        s.reader.hold(s.path("hung"))
        browser.go(.folder(s.path("hung")))
        #expect(browser.content.entries.isEmpty && browser.selectedEntries.isEmpty,
                "nothing of the last folder is chosen while this is read")
        #expect(browser.window.title == "hung")
        browser.go(.folder(s.path("other")))
        #expect(spin { names(browser) == ["o.txt"] })
        // The first lands late: it isn't shown.
        s.reader.release(s.path("hung"))
        _ = spin(until: { false }, seconds: 0.2)
        #expect(names(browser) == ["o.txt"] && browser.window.title == "other")
    }

    /// A new folder is named when it appears, though it appears when a read
    /// lands, off this thread.
    @Test func aNewFolderIsNamedWhenItLandsInTheWindow() throws {
        let s = Setup()
        let browser = s.finder.newWindow(.folder(s.path("other")))
        #expect(spin { browser.isLoaded })
        s.finder.makeFolder()
        #expect(spin { browser.iconView.nameEditor != nil })
        #expect(names(browser).contains("untitled folder"))
        #expect(browser.selectedEntries.map(\.name) == ["untitled folder"])
        browser.iconView.nameEditor?.abandon()
    }

    /// The desktop is read off the thread too, and what waits for it runs
    /// then, once.
    @Test func theDesktopIsReadOffTheThreadAndWhatWaitsRunsWhenItLands() throws {
        let s = Setup()
        s.box.directory("home/Desktop")
        s.box.file("home/Desktop/note")
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1024, height: 768), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DesktopView(frame: NSRect(x: 0, y: 0, width: 1024, height: 768))
        window.contentView = view
        held.append(window)
        var ran = 0
        s.finder.show(desktop: view) { ran += 1 }
        #expect(spin { ran == 1 })
        #expect(view.entries.map(\.name) == ["Otorongo", "note"])
        _ = spin(until: { false }, seconds: 0.05)
        #expect(ran == 1 && s.reader.onMain == 0)
    }

    /// Which volumes a drag is between isn't guessed: refused until known.
    @Test func aDragIsRefusedUntilTheVolumesAreKnown() throws {
        let s = Setup()
        let a = s.path("fine/a.txt"), inner = s.path("fine/inner")
        // No window shows them: they must be asked after.
        #expect(s.finder.dropAction([a], onto: inner) == nil)
        #expect(spin { s.finder.dropAction([a], onto: inner) == .move })
    }
}
