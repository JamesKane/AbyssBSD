// SPDX-License-Identifier: BSD-2-Clause
//
// The browser window (PHASE4 S5.6), drawn off screen over a system the test
// speaks for.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@testable import FinderCore

@MainActor final class FakeSystem: FinderSystem {
    let places = Places(home: FilePath("/Users/kim")!, applications: FilePath("/Applications")!, userName: "Kim")
    var volumes = [Volume(name: "Disk", icon: "icon.disk", path: .root),
                   Volume(name: "Elsewhere", icon: "icon.globe", path: nil)]
    /// Folders by path, each a list of names; one ending "/" is a folder.
    var folders: [String: [String]] = [
        "/": ["Applications/", "etc/"],
        "/Applications": ["Editor.app", "Games/", "Read Me.txt", ".hidden"],
        "/Applications/Games": ["Chess.app", "notes"],
        "/Users/kim": ["Desktop/"],
    ]
    var unreadable: Set<String> = []
    /// When each folder was last changed.
    var changed: [String: Int64] = [:]
    var opened: [String] = []
    let trash = Trash(home: FilePath("/nonexistent/Trash")!, user: FilePath("/nonexistent")!, uid: 0)
    func setIconPlaces(_ places: [(FilePath, IconPlace)], on surface: IconSurface,
                       then: @escaping @MainActor (Int) -> Void) {}
    var trashSeen: Trash.Seen { trash.unlooked }
    func lookAtTrash(then: @escaping @MainActor () -> Void) {}
    func perform(on paths: [FilePath], _ work: @escaping @Sendable () -> FileResult,
                 then: @escaping @MainActor (FileResult) -> Void) {
        then(work())
    }
    var ports: [PortApplication] = []
    /// What the next refresh finds.
    var newPorts: [PortApplication]?
    func refreshPorts(then: @escaping @MainActor () -> Void) {
        guard let found = newPorts, found != ports else { return }
        ports = found
        newPorts = nil
        then()
    }

    /// What threads may read: a copy of what the test has set.
    var source: any ContentSource {
        FakeSource(places: places, volumes: volumes, ports: ports, folders: folders, unreadable: unreadable,
                   changed: changed)
    }

    /// With loads held back: each lands when the test says, in any order.
    var holdsLoads = false
    private(set) var held: [(request: LoadRequest, land: @MainActor () -> Void)] = []

    /// Every place asked to be read.
    var requested: [Place] = []
    /// What the next lookups of a volume answer; none left, none.
    var deviceAnswers: [UInt64?] = []
    func lookUpDevice(of path: FilePath, following: Bool, then: @escaping @MainActor (UInt64?) -> Void) {
        then(deviceAnswers.isEmpty ? nil : deviceAnswers.removeFirst())
    }

    func load(_ request: LoadRequest, key: AnyHashable, then: @escaping @MainActor (Loaded) -> Void) {
        requested.append(request.place)
        let loaded = Loaded.read(request, from: source)
        if holdsLoads { held.append((request, { then(loaded) })) } else { then(loaded) }
    }

    var now: Date { Date(timeIntervalSince1970: 0) }
    var calendar = Calendar(identifier: .gregorian)
    func open(_ item: FileItem) { opened.append(item.displayName) }
}

/// A `FakeSystem`'s folders, as a thread may read them.
struct FakeSource: ContentSource {
    let places: Places
    let volumes: [Volume]
    let ports: [PortApplication]
    let folders: [String: [String]]
    let unreadable: Set<String>
    let changed: [String: Int64]
    var trashContents: [FilePath] { [] }

    func listing(_ path: FilePath) throws(FolderListing.Failure) -> FolderListing {
        if unreadable.contains(path.description) { throw .system(13) }
        guard let names = folders[path.description] else { throw .system(2) }
        let items = names.map { name -> FileItem in
            let folder = name.hasSuffix("/")
            let plain = folder ? String(name.dropLast()) : name
            let kind: FileKind = folder ? .folder : plain.hasSuffix(".app") ? .application : .document
            return FileItem(path: path.appending(plain)!, kind: kind, size: folder ? nil : 10)
        }
        return FolderListing(items: items, isCut: false)
    }

    func item(at path: FilePath) -> FileItem? {
        folders[path.description] == nil
            ? nil : FileItem(path: path, kind: .folder, modified: changed[path.description] ?? 0)
    }
    func freeSpace(at path: FilePath) -> Int64? { 2 * 1_073_741_824 }
    func iconPlaces(of files: [FilePath], in folder: FilePath, on surface: IconSurface) -> [FilePath: IconPlace] { [:] }
    func device(of path: FilePath, following: Bool) -> UInt64? { 1 }
}

@MainActor private var held: [AnyObject] = []

/// A window of the tests is let go of by hand.

@MainActor private func browser(_ place: Place, _ system: FakeSystem = FakeSystem(),
                                mode: ViewMode = .icons) -> BrowserWindow {
    let app = NSApplication.shared
    app._backend = OffscreenBackendProvider()
    let browser = BrowserWindow(system: system, place: place, viewMode: mode)
    browser.show()
    held.append(browser)
    return browser
}

private func folder(_ path: String) -> Place { .folder(FilePath(path)!) }

@MainActor private func names(_ browser: BrowserWindow) -> [String] {
    switch browser.viewMode {
    case .icons: browser.iconView.entries.map(\.name)
    case .list:
        (0..<browser.listView.outline.numberOfRows).compactMap {
            (browser.listView.outline.item(atRow: $0) as? ListNode)?.entry.name
        }
    case .columns:
        (0..<browser.columns.browser.numberOfRows(inColumn: browser.columns.browser.lastColumn)).compactMap {
            browser.columns.browser.item(atRow: $0, inColumn: browser.columns.browser.lastColumn).flatMap { ($0 as? ColumnNode)?.entry.name }
        }
    }
}

@MainActor private func entry(_ browser: BrowserWindow, _ name: String) -> Entry {
    browser.content.entries.first { $0.name == name }!
}

@MainActor private func click(_ view: NSView, _ p: NSPoint, clicks: Int = 1) {
    let w = view.window!, at = view.convert(p, to: nil)
    for type: NSEvent.EventType in [.leftMouseDown, .leftMouseUp] {
        NSApp.sendEvent(NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: 0,
                                           windowNumber: w.windowNumber, context: nil, eventNumber: 0,
                                           clickCount: clicks, pressure: 1)!)
    }
}

@MainActor @Suite(.serialized) struct BrowserTests {
    @Test func itShowsAFolderWithItsTitleAndStatus() {
        let b = browser(folder("/Applications"))
        #expect(b.window.title == "Applications")
        #expect(names(b) == ["Editor", "Games", "Read Me.txt"])
        #expect(b.status.text == "3 items, 2.00 GB available")
        #expect(!b.back.isEnabled && !b.forward.isEnabled)
        b.showsAllFiles = true
        #expect(names(b).first == ".hidden" && b.status.text.hasPrefix("4 items"))
    }

    @Test func aDoubleClickGoesIntoAFolderAndBackAndForwardRetrace() {
        let system = FakeSystem()
        let b = browser(folder("/Applications"), system)
        let games = b.iconView.grid.picture(1, width: b.iconView.bounds.width)
        click(b.iconView, NSPoint(x: games.midX, y: games.midY))
        #expect(b.iconView.selection == IndexSet(integer: 1) && b.place == folder("/Applications"))
        click(b.iconView, NSPoint(x: games.midX, y: games.midY), clicks: 2)
        #expect(b.place == folder("/Applications/Games") && names(b) == ["Chess", "notes"])
        #expect(b.back.isEnabled && !b.forward.isEnabled && b.iconView.selection.isEmpty)
        b.goBack(nil)
        #expect(b.place == folder("/Applications") && b.forward.isEnabled && !b.back.isEnabled)
        b.goForward(nil)
        #expect(b.window.title == "Games")
        b.goUp(nil)
        #expect(b.place == folder("/Applications") && system.opened.isEmpty)
    }

    @Test func whatIsNotAFolderIsOpenedByTheSystem() {
        let system = FakeSystem()
        let b = browser(folder("/Applications"), system)
        b.open(entry(b, "Editor"))
        b.open(entry(b, "Read Me.txt"))
        #expect(system.opened == ["Editor", "Read Me.txt"] && b.place == folder("/Applications"))
        // Several at once open what isn't a folder.
        system.opened = []
        b.openAll(b.content.entries)
        #expect(system.opened == ["Editor", "Read Me.txt"] && b.place == folder("/Applications"))
    }

    @Test func theComputerHoldsTheDisksAndUpFromTheDiskIsTheComputer() {
        let b = browser(.computer)
        #expect(b.window.title == "Kim\u{2019}s Computer" && names(b) == ["Disk", "Elsewhere"])
        #expect(b.status.text == "2 items")
        b.open(b.content.entries[1])
        #expect(b.place == .computer, "what has no folder opens nothing")
        b.open(b.content.entries[0])
        #expect(b.place == .folder(.root) && b.window.title == "Otorongo")
        b.goUp(nil)
        #expect(b.place == .computer)
    }

    @Test func theColumnViewOpensFoldersIntoColumns() {
        let b = browser(folder("/Applications"))
        b.viewSwitch.selectedSegment = 2
        b.switchView(nil)
        #expect(b.viewMode == .columns)
        let columns = b.columns.browser
        // Jaguar's columns start at the disk's root and open down to the place.
        #expect(columns.lastColumn == 1 && columns.path() == "/Applications")
        #expect((0..<columns.numberOfRows(inColumn: 1)).compactMap {
            (columns.item(atRow: $0, inColumn: 1) as? ColumnNode)?.entry.name
        } == ["Editor", "Games", "Read Me.txt"])
        columns.selectRow(1, inColumn: 1)               // Games: a folder
        #expect(columns.lastColumn == 2 && b.selectedEntries.map(\.name) == ["Games"])
        columns.selectRow(0, inColumn: 2)               // a file in it: a preview, no column
        #expect(columns.lastColumn == 2 && columns.hasPreview)
        #expect(b.selectedEntries.map(\.name) == ["Chess"])
        b.setViewMode(.icons)
        #expect(b.columns.browser.isHidden)
    }

    @Test func theViewSwitchShowsAListWhoseFoldersOpenInPlace() {
        let b = browser(folder("/Applications"))
        #expect(b.viewSwitch.isEnabled(forSegment: 2), "the column view works (D13 ended in T2)")
        b.viewSwitch.selectedSegment = 1
        b.switchView(nil)
        #expect(b.viewMode == .list && names(b) == ["Editor", "Games", "Read Me.txt"])
        b.listView.expand(named: "Games")
        #expect(names(b) == ["Editor", "Games", "Chess", "notes", "Read Me.txt"])
        // The status counts the rows that show.
        #expect(b.status.text == "5 items, 2.00 GB available")
        // Read again, what was open stays open.
        b.reload()
        #expect(names(b).count == 5)
        b.listSort(SortOrder(.name, ascending: false))
        #expect(names(b) == ["Read Me.txt", "Games", "notes", "Chess", "Editor"])
    }

    @Test func searchingShowsTheNamesThatHoldIt() {
        let b = browser(folder("/Applications"))
        b.search.stringValue = "me"
        b.searched(nil)
        #expect(names(b) == ["Games", "Read Me.txt"] && b.status.text == "2 items")
        b.open(entry(b, "Games"))
        #expect(b.search.stringValue.isEmpty && names(b) == ["Chess", "notes"], "a new place is not filtered")
    }

    @Test func aFolderThatCannotBeReadSaysSoAndAMissingTrashIsEmpty() {
        let system = FakeSystem()
        system.unreadable = ["/Applications"]
        let b = browser(folder("/Applications"), system)
        #expect(names(b).isEmpty && b.status.text == "The folder couldn\u{2019}t be read.")
        b.go(.folder(system.places.trash))
        #expect(b.window.title == "Trash" && b.status.text == "0 items")
    }

    /// Ports stand among the applications under their names; their entries'
    /// files show only among all files.
    @Test func portsAreShownAsApplicationsAndNeverAsTheirFiles() {
        let system = FakeSystem()
        system.folders["/Applications/Games"] = ["chess.desktop"]
        system.newPorts = [PortApplication(name: "Geany", path: FilePath("/usr/share/applications/geany.desktop")!),
                           PortApplication(name: "editor", path: FilePath("/usr/share/applications/ed.desktop")!)]
        let b = browser(folder("/Applications"), system)
        // One a bundle is already called after isn't shown twice.
        #expect(names(b) == ["Editor", "Games", "Geany", "Read Me.txt"])
        #expect(entry(b, "Geany").item?.kind == .application)
        b.open(entry(b, "Geany"))
        #expect(system.opened == ["Geany"])
        b.open(entry(b, "Games"))
        #expect(names(b).isEmpty)
        b.showsAllFiles = true
        #expect(names(b) == ["chess.desktop"])
    }

    @Test func theScrollBarShowsOnlyWhileThereIsMore() {
        let system = FakeSystem()
        let b = browser(folder("/Applications"), system)
        let scroll = b.iconView.enclosingScrollView!
        #expect(!scroll.hasVerticalScroller && scroll.hasHorizontalScroller)
        system.folders["/Applications"] = (0..<21).map { "file \($0)" }
        b.reload()
        #expect(scroll.hasVerticalScroller)
        // filemanager-2: 21 things are 591 high.
        #expect(b.iconView.frame.height == 591)
    }
}
