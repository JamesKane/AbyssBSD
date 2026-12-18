// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder as an application (PHASE4 S5.6): its windows, its menus and the
// desktop. As on a Mac it doesn't quit, and it is the application in front
// when no other is.

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoPlatform

/// What the Finder asks of the shell's connection: the WindowServer lets only
/// it bring an application forward.
@MainActor
package protocol FinderShell: AnyObject {
    /// Bring the Finder to the front.
    func activateFinder()
}

@MainActor
package final class FinderApp: NSObject, NSApplicationDelegate, BrowserWindowOwner, DesktopDelegate {
    package let system: any FinderSystem
    package weak var shell: (any FinderShell)?
    package private(set) var browsers: [BrowserWindow] = []
    package private(set) var desktop: DesktopView?
    /// A line for each change, for the smoke run.
    package var trace: (String) -> Void = { _ in }

    private var actions: FinderActions!
    private var watch: Timer?
    /// The folders shown tell when they change (inotify, kqueue); the timer is only the safety net.
    private var watcher: DirectoryWatcher?
    private var watcherSource: DispatchSourceRead?
    private var seen: [FilePath: Int64] = [:]
    /// Volumes asked after, for what no window shows: nil for none yet.
    var devices: [Device: (device: UInt64, at: Date)] = [:]
    var askingDevices: Set<Device> = []
    private var cascade = 0
    /// The desktop was pressed in last, not a window: the file commands act
    /// on it.
    private(set) var desktopIsTarget = false
    /// Questions and notices on screen.
    private(set) var alerts: [FinderAlert] = []

    /// How often what is shown is looked at again, while the system tells of
    /// no change: seconds.
    /// How often the folders' times are looked at as well: the net beneath the watcher, for what it cannot see (a
    /// name that is not text, a network disk, the system's limit on watches).
    package static let watchInterval = 10.0

    package init(system: any FinderSystem, shell: (any FinderShell)? = nil) {
        self.system = system
        self.shell = shell
        super.init()
        actions = FinderActions(self)
    }

    // MARK: Windows

    /// A new browser window at `place`.
    @discardableResult
    package func newWindow(_ place: Place) -> BrowserWindow {
        let browser = BrowserWindow(system: system, place: place)
        browser.owner = self
        // Each a step down and right of the last.
        let step = CGFloat(cascade % 8) * 22
        cascade += 1
        browser.window.setFrameOrigin(NSPoint(x: 80 + step, y: 200 - step))
        browsers.append(browser)
        desktopIsTarget = false
        browser.show()
        trace("window \(system.places.title(place))")
        return browser
    }

    /// The window in front, if it is a browser's.
    package var front: BrowserWindow? {
        let key = NSApplication.shared.keyWindow
        return browsers.first { $0.window === key }
    }

    /// Show `place`: in a window already showing it, else a new one.
    package func reveal(_ place: Place) {
        if let there = browsers.first(where: { $0.place == place }) {
            there.show()
        } else {
            newWindow(place)
        }
        shell?.activateFinder()
    }

    package func browserWindowClosed(_ window: BrowserWindow) {
        browsers.removeAll { $0 === window }
        trace("closed \(window.window.title)")
    }

    package func browserWindowDrop(_ window: BrowserWindow, _ files: [FilePath], onto folder: FilePath,
        allowing allowed: NSDragOperation)
        -> DropAction? {
        dropAction(files, onto: folder, allowing: allowed)
    }

    package func browserWindowPlaced(_ window: BrowserWindow, _ places: [(FilePath, IconPlace)]) {
        place(places, on: .window)
    }

    package func browserWindowAcceptDrop(_ window: BrowserWindow, _ files: [FilePath], onto folder: FilePath, at place: IconPlace?,
        allowing allowed: NSDragOperation)
        -> Bool {
        drop(files, onto: folder, at: place, allowing: allowed)
    }

    package func browserWindowRenamed(_ window: BrowserWindow, _ file: FilePath, to name: String) {
        desktopIsTarget = false
        rename(file, to: name)
    }

    package func browserWindowMoved(_ window: BrowserWindow) {
        trace("shows \(window.window.title)")
    }

    /// What a window shows was read: its folder's time, from before.
    package func browserWindowLoaded(_ window: BrowserWindow, _ loaded: Loaded) {
        trace("lists \(window.window.title): \(loaded.content.entries.map(\.name).joined(separator: " | "))")
        if case .folder(let path) = window.place, let time = loaded.folderTime { seen[path] = time }
        refreshWatches()
    }

    // MARK: Asked to open

    /// A folder is shown in a window; a file is shown in its folder's,
    /// selected. Nothing is run for being asked for from outside.
    package func application(_ application: NSApplication, open urls: [URL]) {
        for url in urls where url.isFileURL {
            guard let path = FilePath(url.path) else { continue }
            system.status(of: path) { [weak self] item in
                guard let self, let item else { return }
                if item.kind.isBrowsable {
                    self.reveal(.folder(path))
                } else if let folder = path.parent {
                    self.reveal(.folder(folder))
                    let window = self.browsers.first { $0.place == .folder(folder) }
                    window?.whenShown { window?.select(files: [path]) }
                }
            }
        }
    }

    // MARK: The desktop

    /// Reads of the desktop asked for, and the last to land; what waits for
    /// it to be shown.
    private var desktopAsked = 0, desktopLanded = 0
    private var desktopAfterLoad: [() -> Void] = []
    /// The desktop's folder's volume, as read.
    var desktopDevice: UInt64?

    /// Run `work` when the desktop has been read: at once if it has.
    package func whenDesktopShown(_ work: @escaping () -> Void) {
        if desktopAsked == desktopLanded { work() } else { desktopAfterLoad.append(work) }
    }

    /// Read what the desktop holds (the disks, then what is in ~/Desktop) and
    /// show it, when it has been read.
    package func reloadDesktop() {
        desktopAsked += 1
        let mine = desktopAsked
        let request = LoadRequest(place: .folder(system.places.desktop), isDesktop: true)
        system.load(request, key: ObjectIdentifier(self)) { [weak self] loaded in
            guard let self, mine > self.desktopLanded else { return }
            self.desktopLanded = mine
            self.desktopDevice = loaded.folderDevice
            if let time = loaded.folderTime { self.seen[self.system.places.desktop] = time }
            self.refreshWatches()
            self.desktop?.show(loaded.content.entries)
            // What waits for the newest read, not one another has overtaken.
            guard self.desktopAsked == self.desktopLanded else { return }
            let waiting = self.desktopAfterLoad
            self.desktopAfterLoad = []
            for work in waiting { work() }
        }
    }

    /// Show the desktop in `view`; `then` runs when it has been read.
    package func show(desktop view: DesktopView, then: (() -> Void)? = nil) {
        desktop = view
        view.owner = self
        view.window?._onKeyboardArrived = { [weak self] in self?.desktopChosen() }
        reloadDesktop()
        if let then { whenDesktopShown(then) }
    }

    // What the file commands act on is the desktop or a window as the person
    // last had it: pressed in, or given the keyboard (a window by its title
    // bar, which only the window server sees). The desktop and the windows
    // are on two connections, read in no certain order, so each is weighed by
    // when the keyboard came to it: what is heard late of an earlier time
    // changes nothing.

    /// When what is acted on was given the keyboard.
    private var chosenAt: UInt32?

    private func choose(desktop: Bool, keyboardAt serial: UInt32?) {
        if let serial {
            // Serials go round: later by less than half the circle.
            if let chosenAt, Int32(bitPattern: serial &- chosenAt) < 0 { return }
            chosenAt = serial
        }
        desktopIsTarget = desktop
    }

    private func desktopChosen() {
        choose(desktop: true, keyboardAt: desktop?.window?._keyboardSerial)
    }

    package func desktopPressed() {
        desktopChosen()
        shell?.activateFinder()
    }

    package func browserWindowPressed(_ window: BrowserWindow) {
        choose(desktop: false, keyboardAt: window.window._keyboardSerial)
    }

    // MARK: Questions

    func ask(_ message: String, detail: String, confirm: String, then: @escaping () -> Void) {
        show(FinderAlert(message, detail: detail, confirm: confirm, confirmed: then) { [weak self] alert in
            self?.alerts.removeAll { $0 === alert }
        })
    }

    /// Say something that went wrong.
    func tell(_ message: String) {
        show(FinderAlert(message) { [weak self] alert in self?.alerts.removeAll { $0 === alert } })
    }

    private func show(_ alert: FinderAlert) {
        // Closing it gives the keyboard to whichever window is next, and the
        // file commands with it: with nothing selected anywhere, one given
        // again does nothing until the person has chosen again.
        deselectAll()
        alerts.append(alert)
        alert.show()
        shell?.activateFinder()
    }

    private func deselectAll() {
        desktop?.deselect()
        for browser in browsers { browser.deselect() }
    }

    /// Read everything shown again, and look at the Trash.
    func reloadAll() {
        reloadShown()
        system.lookAtTrash { [weak self] in self?.reloadShown() }
    }

    private func reloadShown() {
        forgetDevices()
        for browser in browsers { browser.reload() }
        if desktop != nil { reloadDesktop() }
    }

    package func desktopRename(_ file: FilePath, to name: String) {
        desktopIsTarget = true
        rename(file, to: name)
    }

    package func desktopDrop(_ files: [FilePath], onto entry: Entry?,
        allowing allowed: NSDragOperation) -> DropAction? {
        desktopDropFolder(entry).flatMap { dropAction(files, onto: $0, allowing: allowed) }
    }

    /// Where a drop on `entry` of the desktop goes: nil for what takes none.
    private func desktopDropFolder(_ entry: Entry?) -> FilePath? {
        guard let entry else { return system.places.desktop }
        if case .volume(let volume) = entry.target { return volume.path }
        return entry.item?.path
    }

    package var desktopFolder: FilePath { system.places.desktop }

    package func desktopPlaced(_ places: [(FilePath, IconPlace)]) {
        place(places, on: .desktop)
    }

    package func desktopAcceptDrop(_ files: [FilePath], onto entry: Entry?, at place: IconPlace?,
        allowing allowed: NSDragOperation) -> Bool {
        guard let folder = desktopDropFolder(entry) else { return false }
        return drop(files, onto: folder, at: place, on: .desktop, allowing: allowed)
    }

    package func desktopOpen(_ entries: [Entry]) {
        for entry in entries {
            switch entry.target {
            case .volume(let volume):
                if let path = volume.path { reveal(.folder(path)) }
            case .file(let item):
                if item.kind.isBrowsable, !item.isBroken { reveal(.folder(item.path)) } else { system.open(item) }
            }
        }
    }

    // MARK: Watching

    /// The folders whose contents show, with when each was last changed.
    private var shownFolders: [FilePath] {
        var folders = browsers.compactMap { browser -> FilePath? in
            if case .folder(let path) = browser.place { return path }
            return nil
        }
        if desktop != nil { folders.append(system.places.desktop) }
        return folders
    }

    /// Read again what has changed since it was last looked at. (A folder's
    /// time tells of what comes, goes and is renamed, to the second.) The
    /// time is asked of the disk off the main thread, a folder at a time.
    package func checkForChanges() {
        for path in shownFolders {
            system.time(of: path) { [weak self] time in
                guard let self, let was = self.seen[path], was != (time ?? -1) else { return }
                self.reload([path])
            }
        }
    }

    /// Read again whatever shows one of `folders`.
    package func reload(_ folders: Set<FilePath>) {
        for browser in browsers {
            if case .folder(let path) = browser.place, folders.contains(path) { browser.reload() }
        }
        if folders.contains(system.places.desktop), desktop != nil { reloadDesktop() }
    }

    private func lookAtTrash() {
        system.lookAtTrash { [weak self] in self?.reloadShown() }
    }

    /// Watch the folders shown, and no others. A path that is not text cannot be named to the watcher; the timer
    /// still covers it.
    private func refreshWatches() {
        guard let watcher else { return }
        // The Trash is always watched: its tile, the Empty Trash item and the Dock's full/empty picture follow it.
        watcher.setWatched(Set((shownFolders + [system.places.trash]).compactMap { String(validating: $0.bytes, as: UTF8.self) }))
    }

    private func startFolderWatcher() {
        guard watcher == nil, let w = DirectoryWatcher() else { return }
        watcher = w
        let source = DispatchSource.makeReadSource(fileDescriptor: w.descriptor, queue: .main)
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                guard let self, let w = self.watcher else { return }
                let changed = Set(w.changed().compactMap { FilePath(bytes: Array($0.utf8)) })
                if !changed.isEmpty {
                    self.trace("changed \(changed.count)")
                    if changed.contains(self.system.places.trash) { self.lookAtTrash() }
                    self.reload(changed)
                }
            }
        }
        source.resume()
        watcherSource = source
        refreshWatches()
    }

    package func startWatching() {
        lookAtTrash()
        startFolderWatcher()
        watch?.invalidate()
        let timer = Timer(fire: Date(timeIntervalSinceNow: Self.watchInterval), interval: Self.watchInterval,
                          repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.checkForChanges()
                self?.lookAtTrash()
            }
        }
        RunLoop.current.add(timer, forMode: .common)
        watch = timer
    }

    // MARK: The application

    package func applicationDidFinishLaunching(_ notification: Notification) {
        NSApplication.shared.mainMenu = mainMenu()
    }

    /// The Finder doesn't quit.
    package func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        .terminateCancel
    }

    /// Opened again (its Dock tile): with no window, one of the home folder.
    package func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if flag { return true }
        newWindow(.folder(system.places.home))
        return false
    }

    // MARK: Menus

    /// `empty`'s bar: Finder, File, Edit, View, Go, Window, Help. Only what
    /// works is in them.
    package func mainMenu() -> NSMenu {
        let bar = NSMenu()
        func menu(_ title: String, _ items: [MenuLine]) {
            let menu = NSMenu(title: title)
            for line in items {
                guard let line = line.item else {
                    menu.addItem(NSMenuItem.separator())
                    continue
                }
                let item = menu.addItem(withTitle: line.title, action: Selector(line.action), keyEquivalent: line.key)
                if let modifiers = line.modifiers { item.keyEquivalentModifierMask = modifiers }
                if line.ofFinder { item.target = actions }
            }
            let holder = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            bar.addItem(holder)
            bar.setSubmenu(menu, for: holder)
        }
        let up = String(UnicodeScalar(NSUpArrowFunctionKey)!)
        let delete = "\u{7f}"
        menu("Finder", [
            .app("About the Finder", "orderFrontStandardAboutPanel:"), .line,
            .finder("Empty Trash\u{2026}", "emptyTrash:", delete, [.command, .shift]), .line,
            .app("Hide Finder", "hide:", "h"),
            .app("Hide Others", "hideOtherApplications:", "h", [.command, .option]),
            .app("Show All", "unhideAllApplications:"),
        ])
        menu("File", [
            .finder("New Finder Window", "newFinderWindow:", "n"),
            .finder("New Folder", "newFolder:", "n", [.command, .shift]),
            .finder("Open", "openSelection:", "o"),
            .finder("Close Window", "closeWindow:", "w"), .line,
            .finder("Duplicate", "duplicate:", "d"), .line,
            .finder("Move to Trash", "moveToTrash:", delete),
        ])
        menu("Edit", [
            .app("Cut", "cut:", "x"), .app("Copy", "copy:", "c"), .app("Paste", "paste:", "v"),
            .app("Select All", "selectAll:", "a"),
        ])
        menu("View", [.finder("as Icons", "viewAsIcons:", "1"), .finder("as List", "viewAsList:", "2"), .finder("as Columns", "viewAsColumns:", "3"), .line,
                      .finder("Show All Files", "toggleAllFiles:", ".", [.command, .shift])])
        menu("Go", [
            .finder("Back", "goBack:", "["), .finder("Forward", "goForward:", "]"),
            .finder("Enclosing Folder", "goUp:", up), .line,
            .finder("Computer", "goComputer:", "c", [.command, .shift]),
            .finder("Home", "goHome:", "h", [.command, .shift]),
            .finder("Favorites", "goFavorites:", "f", [.command, .shift]),
            .finder("Applications", "goApplications:", "a", [.command, .shift]),
        ])
        menu("Window", [.app("Minimize", "performMiniaturize:", "m"), .app("Zoom", "performZoom:")])
        menu("Help", [])
        return bar
    }

    private struct MenuLine {
        var item: MenuLine.Item?
        struct Item {
            var title: String, action: String, key: String
            var modifiers: NSEvent.ModifierFlags?
            var ofFinder: Bool
        }
        var title: String { item!.title }
        static let line = MenuLine(item: nil)
        static func app(_ title: String, _ action: String, _ key: String = "",
                        _ modifiers: NSEvent.ModifierFlags? = nil) -> MenuLine {
            MenuLine(item: Item(title: title, action: action, key: key, modifiers: modifiers, ofFinder: false))
        }
        static func finder(_ title: String, _ action: String, _ key: String = "",
                           _ modifiers: NSEvent.ModifierFlags? = nil) -> MenuLine {
            MenuLine(item: Item(title: title, action: action, key: key, modifiers: modifiers, ofFinder: true))
        }
    }
}

/// The targets of the Finder's menu items: each acts on the window in front.
@Responder
@MainActor
final class FinderActions: NSObject, NSMenuItemValidation {
    private weak var finder: FinderApp?
    init(_ finder: FinderApp) { self.finder = finder }

    @IBAction func newFinderWindow(_ sender: Any?) {
        guard let finder else { return }
        finder.newWindow(.folder(finder.system.places.home))
    }
    @IBAction func openSelection(_ sender: Any?) {
        guard let finder else { return }
        if finder.desktopIsTarget { finder.desktopOpen(finder.selectedEntries) } else { finder.front?.openSelection(sender) }
    }
    @IBAction func newFolder(_ sender: Any?) { finder?.makeFolder() }
    @IBAction func duplicate(_ sender: Any?) { finder?.duplicateSelection() }
    @IBAction func moveToTrash(_ sender: Any?) { finder?.trashSelection() }
    @IBAction func emptyTrash(_ sender: Any?) { finder?.askToEmptyTrash() }
    @IBAction func closeWindow(_ sender: Any?) { finder?.front?.window.performClose(sender) }
    @IBAction func viewAsIcons(_ sender: Any?) { finder?.front?.setViewMode(.icons) }
    @IBAction func viewAsList(_ sender: Any?) { finder?.front?.setViewMode(.list) }
    @IBAction func viewAsColumns(_ sender: Any?) { finder?.front?.setViewMode(.columns) }
    @IBAction func toggleAllFiles(_ sender: Any?) { finder?.front?.showsAllFiles.toggle() }
    @IBAction func goBack(_ sender: Any?) { finder?.front?.goBack(sender) }
    @IBAction func goForward(_ sender: Any?) { finder?.front?.goForward(sender) }
    @IBAction func goUp(_ sender: Any?) { finder?.front?.goUp(sender) }
    @IBAction func goComputer(_ sender: Any?) { go(.computer) }
    @IBAction func goHome(_ sender: Any?) { if let finder { go(.folder(finder.system.places.home)) } }
    @IBAction func goFavorites(_ sender: Any?) { if let finder { go(.folder(finder.system.places.favorites)) } }
    @IBAction func goApplications(_ sender: Any?) { if let finder { go(.folder(finder.system.places.applications)) } }

    /// In the window in front; with none, in a new one.
    private func go(_ place: Place) {
        if let front = finder?.front { front.go(place) } else { finder?.newWindow(place) }
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        let action = item.action?.description ?? ""
        switch action {
        case "newFinderWindow:", "goComputer:", "goHome:", "goFavorites:", "goApplications:": return true
        case "emptyTrash:": return finder.map { !$0.system.trashSeen.isEmpty } ?? false
        case "newFolder:": return finder?.targetFolder != nil
        case "duplicate:", "moveToTrash:":
            guard let finder, !finder.isEditingName else { return false }
            return finder.selectedFiles.contains { !finder.system.trashSeen.holds($0) }
        case "openSelection:": return finder.map { !$0.selectedEntries.isEmpty } ?? false
        default: break
        }
        guard let front = finder?.front else { return false }
        switch action {
        case "goBack:": return front.history.canGoBack
        case "goForward:": return front.history.canGoForward
        case "goUp:": return front.place != .computer
        case "viewAsIcons:":
            item.state = front.viewMode == .icons ? .on : .off
        case "viewAsList:":
            item.state = front.viewMode == .list ? .on : .off
        case "viewAsColumns:":
            item.state = front.viewMode == .columns ? .on : .off
        case "toggleAllFiles:":
            item.state = front.showsAllFiles ? .on : .off
        default: break
        }
        return true
    }
}
