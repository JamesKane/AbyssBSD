// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder's windows, menus and desktop (PHASE4 S5.6).

import Testing
@_spi(Otorongo) import AppKit
@testable import FinderCore

@MainActor private final class Shell: FinderShell {
    var activations = 0
    var behind = false
    func activateFinder() -> Bool {
        activations += 1
        return behind
    }
}

@MainActor private var held: [AnyObject] = []

@MainActor private func finder(_ system: FakeSystem = FakeSystem(), _ shell: Shell = Shell()) -> FinderApp {
    let app = NSApplication.shared
    for window in app.windows { window.delegate = nil; window.close() }
    app._backend = OffscreenBackendProvider()
    let finder = FinderApp(system: system, shell: shell)
    held += [finder, shell]
    return finder
}

@MainActor private func desktop(_ finder: FinderApp) -> DesktopView {
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1024, height: 768), styleMask: [],
                          backing: .buffered, defer: false)
    let view = DesktopView(frame: NSRect(x: 0, y: 0, width: 1024, height: 768))
    window.contentView = view
    window.orderFront(nil)
    held.append(window)
    finder.show(desktop: view)
    return view
}

@MainActor private func press(_ view: DesktopView, _ p: NSPoint, clicks: Int = 1) {
    let w = view.window!
    view.mouseDown(with: NSEvent.mouseEvent(with: .leftMouseDown, location: view.convert(p, to: nil),
                                            modifierFlags: [], timestamp: 0, windowNumber: w.windowNumber,
                                            context: nil, eventNumber: 0, clickCount: clicks, pressure: 1)!)
}

private func middle(_ r: NSRect) -> NSPoint { NSPoint(x: r.midX, y: r.midY) }

@MainActor @Suite(.serialized) struct DesktopTests {
    /// `empty`'s disk: its picture's middle 73 in from the right, 59 down.
    @Test func theDisksComeFirstDownTheRightSide() {
        let system = FakeSystem()
        system.folders["/Users/kim/Desktop"] = ["Projects/", "notes", ".hidden"]
        let view = desktop(finder(system))
        #expect(view.entries.map(\.name) == ["Disk", "Elsewhere", "notes", "Projects"])
        #expect(middle(view.picture(0)) == NSPoint(x: 951, y: 59))
        #expect(middle(view.picture(1)) == NSPoint(x: 951, y: 139))
        // A full column goes on to the left, above the Dock's room.
        #expect(middle(view.picture(8)) == NSPoint(x: 851, y: 59))
        #expect(view.picture(7).maxY <= 768 - DesktopView.bottomMargin + 48)
    }

    @Test func aPressSelectsAndBringsTheFinderForward() {
        let system = FakeSystem()
        let shell = Shell()
        let app = finder(system, shell)
        let view = desktop(app)
        press(view, middle(view.picture(0)))
        #expect(view.selection == IndexSet(integer: 0) && shell.activations == 1 && app.browsers.isEmpty)
        press(view, NSPoint(x: 10, y: 10))
        #expect(view.selection.isEmpty && shell.activations == 2)
    }

    @Test func aDoubleClickOpensAFolderInItsOwnWindowOnce() {
        let system = FakeSystem()
        system.folders["/Users/kim/Desktop"] = ["Projects/"]
        system.folders["/Users/kim/Desktop/Projects"] = ["Inner/"]
        let app = finder(system)
        let view = desktop(app)
        press(view, middle(view.picture(2)), clicks: 2)
        press(view, middle(view.picture(2)), clicks: 2)
        #expect(app.browsers.count == 1 && app.browsers[0].window.title == "Projects")
        press(view, middle(view.picture(0)), clicks: 2)
        #expect(app.browsers.map(\.window.title) == ["Projects", "Otorongo"])
        app.browsers[0].window.close()
        #expect(app.browsers.map(\.window.title) == ["Otorongo"])
        // What has nowhere to go opens nothing.
        press(view, middle(view.picture(1)), clicks: 2)
        #expect(app.browsers.count == 1)
    }

    @Test func whatChangesInAShownFolderIsShown() {
        let system = FakeSystem()
        system.folders["/Users/kim/Desktop"] = []
        let app = finder(system)
        let view = desktop(app)
        let browser = app.newWindow(.folder(FilePath("/Applications")!))
        system.folders["/Users/kim/Desktop"] = ["new"]
        system.folders["/Applications"]?.append("Later.app")
        // Until a folder's time says so, nothing is read again.
        app.checkForChanges()
        #expect(view.entries.count == 2 && browser.content.entries.count == 3)
        system.changed["/Users/kim/Desktop"] = 5
        app.checkForChanges()
        #expect(view.entries.map(\.name).last == "new" && browser.content.entries.count == 3)
        system.changed["/Applications"] = 6
        app.checkForChanges()
        #expect(browser.content.entries.count == 4)
    }
}

@MainActor @Suite(.serialized) struct FinderAppTests {
    @Test func itDoesNotQuitAndOpenedAgainShowsHome() {
        let app = finder()
        #expect(app.applicationShouldTerminate(.shared) == .terminateCancel)
        #expect(app.applicationShouldHandleReopen(.shared, hasVisibleWindows: true) && app.browsers.isEmpty)
        #expect(!app.applicationShouldHandleReopen(.shared, hasVisibleWindows: false))
        #expect(app.browsers.map(\.window.title) == ["kim"])
    }

    @Test func askedToOpenItShowsAFolderOrTheFileInItsFolder() {
        let shell = Shell()
        let app = finder(FakeSystem(), shell)
        app.application(.shared, open: [URL(fileURLWithPath: "/Applications")])
        #expect(app.browsers.map(\.window.title) == ["Applications"] && shell.activations == 1)
        app.application(.shared, open: [URL(fileURLWithPath: "/Applications/Games"),
                                        URL(fileURLWithPath: "/nowhere"), URL(string: "https://x.org/")!])
        #expect(app.browsers.count == 2)
    }

    /// `empty`'s menu bar.
    @Test func itsMenusAreTheFinders() {
        let menu = finder().mainMenu()
        #expect(menu.items.map(\.title) == ["Finder", "File", "Edit", "View", "Go", "Window", "Help"])
        let all = menu.items.flatMap { $0.submenu?.items ?? [] }.map(\.title)
        #expect(!all.contains { $0.hasPrefix("Quit") })
    }

    @Test func itsMenuItemsActOnTheWindowInFront() throws {
        let app = finder()
        let menu = app.mainMenu()
        func item(_ title: String) throws -> NSMenuItem {
            try #require(menu.items.flatMap { $0.submenu?.items ?? [] }.first { $0.title == title })
        }
        func allowed(_ title: String) throws -> Bool {
            let it = try item(title)
            return (it.target as? NSMenuItemValidation)?.validateMenuItem(it) ?? false
        }
        func choose(_ title: String) throws {
            let it = try item(title)
            _ = NSApplication.shared.sendAction(try #require(it.action), to: it.target, from: it)
        }
        #expect(try allowed("Home") && !allowed("Back") && !allowed("as List"))
        try choose("Computer")
        #expect(app.browsers.count == 1 && app.front === app.browsers.first)
        #expect(try !allowed("Enclosing Folder") && allowed("as List"))
        try choose("Applications")
        #expect(try app.browsers.count == 1 && allowed("Back") && allowed("Enclosing Folder"))
        try choose("as List")
        #expect(app.front?.viewMode == .list)
        #expect(try allowed("as List") && item("as List").state == .on)
        try choose("Back")
        #expect(app.front?.place == .computer)
        try choose("New Finder Window")
        #expect(app.browsers.count == 2 && app.front?.window.title == "kim")
        try choose("Close Window")
        #expect(app.browsers.count == 1)
    }
}
