// SPDX-License-Identifier: BSD-2-Clause
//
// A volume that hangs must not stop the Finder (PHASE4 S5.6): the volumes are
// asked about off the main thread, and only there.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@testable import FinderCore

/// Who asked where the volumes are.
private final class Asked: @unchecked Sendable {
    private let lock = NSLock()
    private var threads: [Bool] = []
    func note() { lock.withLock { threads.append(Thread.isMainThread) } }
    var onMain: Int { lock.withLock { threads.count { $0 } } }
    var elsewhere: Int { lock.withLock { threads.count { !$0 } } }
}

@MainActor private var held: [AnyObject] = []

@MainActor @Suite(.serialized) struct HungVolumeTests {
    @Test func theMainThreadNeverAsksAboutTheVolumes() throws {
        let app = NSApplication.shared
        for window in app.windows { window.delegate = nil; window.close() }
        app._backend = OffscreenBackendProvider()
        let box = Folder()
        let home = box.directory("home")
        box.directory("home/work/sub")
        box.file("home/work/a.txt")
        let asked = Asked()
        let trash = Trash(home: home.appending("trash")!, user: home, volumes: {
            asked.note()
            return []
        })
        let system = LocalSystem(places: Places(home: home, userName: "Kim"), trash: trash)
        let finder = FinderApp(system: system)
        held.append(finder)
        let work = FilePath(box.string + "/home/work")!
        let a = work.appending("a.txt")!
        let browser = finder.newWindow(.folder(work))
        browser.select(files: [a])
        finder.browserWindowPressed(browser)
        // What the menus, a drag and the windows ask.
        let items = finder.mainMenu().items.flatMap { $0.submenu?.items ?? [] }
        for item in items { _ = (item.target as? NSMenuItemValidation)?.validateMenuItem(item) }
        _ = finder.dropAction([a], onto: work.appending("sub")!)
        _ = finder.dropAction([a], onto: system.places.trash)
        _ = finder.targetFolder
        finder.askToEmptyTrash()
        finder.reloadAll()
        browser.go(.folder(system.places.trash))
        finder.trashSelection()
        #expect(asked.onMain == 0)
        let until = Date(timeIntervalSinceNow: 0.5)
        while asked.elsewhere == 0, Date() < until { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.01)) }
        #expect(asked.elsewhere > 0 && asked.onMain == 0)
    }
}
