// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder's file commands, renaming and dropped files (PHASE4 S5.6), over
// the real system in a folder of the test's own: nothing outside it is
// touched.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@testable import FinderCore

@MainActor private var held: [AnyObject] = []

/// A home of the test's own, with a Finder on it.
@MainActor private final class Home {
    let box = Folder()
    let system: LocalSystem
    let finder: FinderApp
    let desktop: DesktopView

    init() {
        let app = NSApplication.shared
        for window in app.windows { window.delegate = nil; window.close() }
        app._backend = OffscreenBackendProvider()
        let home = box.directory("home")
        box.directory("home/Desktop")
        box.directory("home/work/sub")
        box.file("home/work/a.txt", bytes: 3)
        box.file("home/work/b.txt")
        let trash = Trash(home: home.appending("trash")!, user: home)
        system = LocalSystem(places: Places(home: home, userName: "Kim"), trash: trash)
        system.worksAtOnce = true
        finder = FinderApp(system: system)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1024, height: 768), styleMask: [],
                              backing: .buffered, defer: false)
        desktop = DesktopView(frame: NSRect(x: 0, y: 0, width: 1024, height: 768))
        window.contentView = desktop
        window.orderFront(nil)
        finder.show(desktop: desktop)
        held += [window, finder]
    }

    func at(_ relative: String) -> FilePath { FilePath(box.string + "/home/" + relative)! }
    func has(_ relative: String) -> Bool { FileOperations.exists(at(relative)) }

    /// A window on work/, with `names` selected as a press there would.
    func work(_ names: [String] = [], mode: ViewMode = .icons) -> BrowserWindow {
        let browser = finder.newWindow(.folder(at("work")))
        browser.setViewMode(mode)
        browser.select(files: names.map { at("work/" + $0) })
        finder.browserWindowPressed(browser)
        return browser
    }
}

@MainActor private func names(_ browser: BrowserWindow) -> [String] { browser.content.entries.map(\.name) }

@MainActor private func key(_ view: NSView, _ characters: String) {
    NSApp.sendEvent(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                                     windowNumber: view.window!.windowNumber, context: nil,
                                     characters: characters, charactersIgnoringModifiers: characters,
                                     isARepeat: false, keyCode: 0)!)
}

@MainActor private func type(_ editor: NameEditor, _ text: String) {
    for character in text { key(editor, String(character)) }
}

@MainActor @Suite(.serialized) struct FileActionTests {
    @Test func aNewFolderIsMadeSelectedAndNamed() throws {
        let home = Home()
        let browser = home.work()
        home.finder.makeFolder()
        #expect(home.has("work/untitled folder") && names(browser).contains("untitled folder"))
        let editor = try #require(browser.iconView.nameEditor)
        #expect(editor.stringValue == "untitled folder" && browser.selectedEntries.map(\.name) == ["untitled folder"])
        // Its name is selected: what is typed takes its place.
        type(editor, "Pictures")
        key(editor, "\r")
        #expect(home.has("work/Pictures") && !home.has("work/untitled folder"))
        #expect(browser.iconView.nameEditor == nil && browser.selectedEntries.map(\.name) == ["Pictures"])
    }

    @Test func returnEditsANameAndEscapeLeavesIt() throws {
        let home = Home()
        let browser = home.work(["a.txt"])
        _ = browser.window.makeFirstResponder(browser.iconView)
        key(browser.iconView, "\r")
        let editor = try #require(browser.iconView.nameEditor)
        type(editor, "gone")
        key(editor, "\u{1b}")
        #expect(home.has("work/a.txt") && !home.has("work/gone") && browser.iconView.nameEditor == nil)
        // A name already taken is refused, and said.
        home.finder.rename(home.at("work/a.txt"), to: "b.txt")
        #expect(home.has("work/a.txt") && home.finder.alerts.map(\.message)
                == ["There is already something called \u{201C}b.txt\u{201D}."])
        home.finder.alerts[0].accept(nil)
        #expect(home.finder.alerts.isEmpty)
    }

    /// What is shown isn't always the file's name: left alone, it renames
    /// nothing.
    @Test func aNameLeftAsShownRenamesNothing() {
        let box = Folder()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [],
                              backing: .buffered, defer: false)
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        window.contentView = host
        var heard: [String?] = []
        let editor = NameEditor.begin("Users", in: NSRect(x: 0, y: 0, width: 100, height: 19), of: host) {
            heard.append($0)
        }
        key(editor, "\r")
        #expect(heard == [nil])
        window.close()
        withExtendedLifetime(box) {}
    }

    @Test func theSelectionIsDuplicatedAndThrownAway() {
        let home = Home()
        let browser = home.work(["a.txt", "b.txt"])
        home.finder.duplicateSelection()
        #expect(home.has("work/a copy.txt") && home.has("work/b copy.txt"))
        browser.select(files: [home.at("work/a.txt"), home.at("work/sub")])
        home.finder.trashSelection()
        #expect(!home.has("work/a.txt") && !home.has("work/sub") && home.has("trash/files/a.txt"))
        #expect(!names(browser).contains("a.txt"))
        browser.go(.folder(home.system.places.trash))
        #expect(names(browser) == ["a.txt", "sub"] && browser.window.title == "Trash")
        #expect(browser.status.text == "2 items")
        // What is in the Trash is neither thrown away again nor copied.
        browser.select(files: home.system.trash.contents)
        #expect(browser.selectedEntries.count == 2 && home.finder.targetFolder == nil)
        home.finder.trashSelection()
        home.finder.duplicateSelection()
        #expect(home.system.trash.contents.count == 2)
    }

    @Test func theTrashIsEmptiedOnlyOnTheWord() throws {
        let home = Home()
        home.finder.askToEmptyTrash()
        #expect(home.finder.alerts.isEmpty, "an empty Trash isn't asked about")
        home.finder.trash([home.at("work/a.txt")])
        home.finder.askToEmptyTrash()
        let first = try #require(home.finder.alerts.first)
        first.refuse(nil)
        #expect(home.has("trash/files/a.txt") && home.finder.alerts.isEmpty)
        home.finder.askToEmptyTrash()
        try #require(home.finder.alerts.first).accept(nil)
        #expect(!home.has("trash/files/a.txt") && home.system.trash.isEmpty && home.has("work/b.txt"))
    }

    @Test func theDesktopIsWhatIsActedOnAfterAPressThere() {
        let home = Home()
        home.box.file("home/Desktop/note")
        home.finder.reloadAll()
        let browser = home.work(["a.txt"])
        #expect(home.finder.selectedFiles == [home.at("work/a.txt")])
        home.finder.desktopPressed()
        home.desktop.select(files: [home.at("Desktop/note")])
        #expect(home.finder.selectedFiles == [home.at("Desktop/note")])
        home.finder.makeFolder()
        #expect(home.has("Desktop/untitled folder") && home.desktop.nameEditor != nil)
        home.finder.browserWindowPressed(browser)
        #expect(home.finder.selectedFiles == [home.at("work/a.txt")])
    }

    /// A new window is what is acted on, though the desktop was pressed in
    /// to open it.
    @Test func aWindowOpenedFromTheDesktopIsActedOn() {
        let home = Home()
        home.finder.desktopPressed()
        _ = home.finder.newWindow(.folder(home.at("work")))
        home.finder.makeFolder()
        #expect(home.has("work/untitled folder") && !home.has("Desktop/untitled folder"))
    }

    /// A press on the desktop, then the keyboard back to the window already
    /// active (its title bar pressed, which only the window server sees): the
    /// window is acted on again.
    @Test func theKeyboardBackAtAWindowChoosesItAgain() throws {
        let home = Home()
        home.box.file("home/Desktop/note")
        home.finder.reloadAll()
        let browser = home.work(["b.txt"])
        home.finder.desktopPressed()
        home.desktop.select(files: [home.at("Desktop/note")])
        let arrived = try #require(browser.window._onKeyboardArrived)
        arrived()
        #expect(home.finder.selectedFiles == [home.at("work/b.txt")])
        let back = try #require(home.desktop.window?._onKeyboardArrived)
        back()
        #expect(home.finder.selectedFiles == [home.at("Desktop/note")])
    }

    /// The desktop is on one connection and the windows on another, read in
    /// either order: what is heard late of an earlier time changes nothing.
    @Test(arguments: [UInt32(10), UInt32.max - 5])
    func whatIsHeardLateOfAnEarlierTimeChangesNothing(earlier: UInt32) throws {
        let home = Home()
        home.box.file("home/Desktop/note")
        home.finder.reloadAll()
        let browser = home.work(["b.txt"])
        let arrived = try #require(browser.window._onKeyboardArrived)
        let desktopWindow = try #require(home.desktop.window)
        let back = try #require(desktopWindow._onKeyboardArrived)
        // The window was pressed first, the desktop after, and the desktop is
        // heard of first. (The second pair goes round past zero.)
        desktopWindow._keyboardSerial = earlier &+ 20
        back()
        home.finder.desktopPressed()
        home.desktop.select(files: [home.at("Desktop/note")])
        browser.window._keyboardSerial = earlier
        arrived()
        home.finder.browserWindowPressed(browser)
        #expect(home.finder.selectedFiles == [home.at("Desktop/note")])
        // And a later one counts.
        browser.window._keyboardSerial = earlier &+ 40
        arrived()
        #expect(home.finder.selectedFiles == [home.at("work/b.txt")])
        home.finder.desktopPressed()
        #expect(home.finder.selectedFiles == [home.at("work/b.txt")], "a press old news too")
    }

    /// Closing an alert hands the keyboard, and the commands, to whatever is
    /// next: nothing is left selected for a command given again to take.
    @Test func anAlertLeavesNothingSelected() throws {
        let home = Home()
        home.box.file("home/Desktop/note")
        home.finder.reloadAll()
        let browser = home.work(["b.txt"])
        home.finder.desktopPressed()
        home.desktop.select(files: [home.at("Desktop/note")])
        home.finder.rename(home.at("Desktop/note"), to: "a/b")
        let alert = try #require(home.finder.alerts.first)
        #expect(home.desktop.selectedEntries.isEmpty && browser.selectedEntries.isEmpty)
        alert.accept(nil)
        let arrived = try #require(browser.window._onKeyboardArrived)
        arrived()
        home.finder.trashSelection()
        #expect(home.has("work/b.txt") && home.has("Desktop/note"))
    }

    /// What is shown being read again chooses nothing: the commands still act
    /// on the desktop.
    @Test func aReloadLeavesTheDesktopActedOn() {
        let home = Home()
        home.box.file("home/Desktop/note")
        home.finder.reloadAll()
        let browser = home.work(["b.txt"])
        home.finder.desktopPressed()
        home.desktop.select(files: [home.at("Desktop/note")])
        // A file arrives above the window's selected one: its row moves.
        home.box.file("home/work/aa.txt")
        browser.reload()
        #expect(home.finder.selectedFiles == [home.at("Desktop/note")])
    }

    @Test func noFileCommandWhileANameIsTyped() throws {
        let home = Home()
        let browser = home.work(["a.txt"])
        browser.rename(home.at("work/a.txt"))
        let item = try #require(home.finder.mainMenu().items.flatMap { $0.submenu?.items ?? [] }
            .first { $0.title == "Move to Trash" })
        #expect((item.target as? NSMenuItemValidation)?.validateMenuItem(item) == false)
        browser.go(.computer)
    }

    /// A name need not be text, and is carried as its bytes.
    @Test func aDraggedNameIsItsBytes() throws {
        let odd = try #require(FilePath(bytes: Array("/tmp/a b%".utf8) + [0xFF, 0x0A]))
        let url = try #require(DraggedFiles.url(of: odd))
        #expect(DraggedFiles.path(of: url) == odd)
        #expect(DraggedFiles.path(of: try #require(URL(string: "file://elsewhere/x"))) == nil)
        #expect(DraggedFiles.path(of: try #require(URL(string: "https://x/y"))) == nil)
    }

    @Test func aDropMovesWithinAVolumeAndNeverWhereItCannot() {
        let home = Home()
        let finder = home.finder
        let a = home.at("work/a.txt"), sub = home.at("work/sub")
        #expect(finder.dropAction([a], onto: sub) == .move)
        #expect(finder.dropAction([a], onto: home.at("work")) == nil, "where it is")
        #expect(finder.dropAction([sub], onto: sub) == nil && finder.dropAction([home.at("work")], onto: sub) == nil)
        #expect(finder.dropAction([a], onto: home.system.places.trash) == .trash)
        #expect(finder.dropAction([], onto: sub) == nil)
        #expect(finder.drop([a], onto: sub) && home.has("work/sub/a.txt") && !home.has("work/a.txt"))
        #expect(finder.drop([home.at("work/sub/a.txt")], onto: home.system.places.trash))
        #expect(home.has("trash/files/a.txt"))
        let thrown = home.system.trash.contents[0]
        #expect(finder.dropAction([thrown], onto: home.system.places.trash) == nil)
        #expect(finder.dropAction([thrown], onto: home.at("work")) == .move, "and taken out again")
        #expect(finder.dropAction([home.at("work/b.txt")], onto: home.at("trash/files")) == nil)
    }

    /// What may only be copied is never moved, nor thrown away.
    @Test func whatIsOfferedForCopyingStaysWhereItIs() {
        let home = Home()
        let a = home.at("work/a.txt"), sub = home.at("work/sub")
        #expect(home.finder.dropAction([a], onto: sub, allowing: .copy) == .copy)
        #expect(home.finder.dropAction([a], onto: home.system.places.trash, allowing: .copy) == nil)
        #expect(home.finder.dropAction([a], onto: sub, allowing: .link) == nil)
        // As another application's copy-only drag arrives.
        #expect(home.finder.dropAction([a], onto: sub, allowing: [.copy, .generic]) == .copy)
        #expect(home.finder.drop([a], onto: sub, allowing: .copy))
        #expect(home.has("work/a.txt") && home.has("work/sub/a.txt"))
    }

    @Test func whereAnIconIsPutIsShownAndKept() throws {
        let home = Home()
        let browser = home.work()
        let a = home.at("work/a.txt")
        home.finder.browserWindowPlaced(browser, [(a, IconPlace(x: 300, y: 200))])
        let i = try #require(names(browser).firstIndex(of: "a.txt"))
        #expect(browser.iconView.cells[i].origin == NSPoint(x: 300, y: 200))
        // A window opened later finds it there.
        let again = home.finder.newWindow(.folder(home.at("work")))
        #expect(again.iconView.cells[i].origin == NSPoint(x: 300, y: 200))
        home.box.file("home/Desktop/note")
        home.finder.reloadAll()
        home.finder.desktopPlaced([(home.at("Desktop/note"), IconPlace(x: 500, y: 300))])
        let note = try #require(home.desktop.entries.firstIndex { $0.name == "note" })
        #expect(home.desktop.picture(note).midX == 524 && home.desktop.picture(note).midY == 300)
    }

    @Test func whatIsTakenOutOfTheTrashLeavesNoInformationBehind() {
        let home = Home()
        home.finder.trash([home.at("work/a.txt")])
        #expect(home.has("trash/info/a.txt.trashinfo"))
        let thrown = home.system.trashSeen.contents
        #expect(home.finder.drop(thrown, onto: home.at("work")))
        #expect(home.has("work/a.txt") && !home.has("trash/info/a.txt.trashinfo"))
    }

    @Test func theOldNameOfTheTrashLeadsToTheSameInformation() {
        let home = Home()
        home.finder.trash([home.at("work/b.txt")])
        let through = home.at(".Trash/b.txt")
        #expect(home.has(".Trash/b.txt"))
        #expect(home.finder.drop([through], onto: home.at("work")))
        #expect(home.has("work/b.txt") && !home.has("trash/info/b.txt.trashinfo"))
    }

    /// A folder named like a desktop entry is a folder.
    @Test func aFolderNamedLikeADesktopEntryShows() {
        let home = Home()
        home.box.directory("home/work/notes.desktop")
        home.box.file("home/work/thing.desktop")
        let shown = names(home.work())
        #expect(shown.contains("notes.desktop") && !shown.contains("thing.desktop"))
    }

    @Test func aPortOrADiskIsNeverThrownAwayOrDragged() {
        let port = Entry(name: "Geany", icon: "", target: .file(
            FileItem(path: FilePath("/usr/share/applications/geany.desktop")!, kind: .application, title: "Geany")))
        let disk = Entry(name: "Disk", icon: "", target: .volume(Volume(name: "Disk", icon: "", path: .root)))
        #expect(port.changeable == nil && disk.changeable == nil)
    }

    @Test func theListRenamesWithReturnToo() throws {
        let home = Home()
        let browser = home.work(["b.txt"], mode: .list)
        _ = browser.window.makeFirstResponder(browser.listView.outline)
        key(browser.listView.outline, "\r")
        let editor = try #require(browser.listView.nameEditor)
        type(editor, "c.txt")
        key(editor, "\r")
        #expect(home.has("work/c.txt") && !home.has("work/b.txt"))
        #expect(browser.selectedEntries.map(\.name) == ["c.txt"])
    }

    @Test func theMenusOfferWhatTheSelectionAllows() throws {
        let home = Home()
        let menu = home.finder.mainMenu()
        func allowed(_ title: String) throws -> Bool {
            let item = try #require(menu.items.flatMap { $0.submenu?.items ?? [] }.first { $0.title == title })
            return (item.target as? NSMenuItemValidation)?.validateMenuItem(item) ?? false
        }
        #expect(try !allowed("Move to Trash") && !allowed("Duplicate") && !allowed("Empty Trash\u{2026}"))
        #expect(try allowed("New Folder"))
        let browser = home.work(["a.txt"])
        #expect(try allowed("Move to Trash") && allowed("Duplicate") && allowed("Open"))
        home.finder.trashSelection()
        #expect(try allowed("Empty Trash\u{2026}"))
        browser.go(.computer)
        #expect(try !allowed("New Folder") && !allowed("Move to Trash"))
    }
}
