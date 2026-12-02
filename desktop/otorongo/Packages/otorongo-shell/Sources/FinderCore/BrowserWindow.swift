// SPDX-License-Identifier: BSD-2-Clause
//
// A Finder browser window (PHASE4 S5.6, D14): the toolbar, the status bar,
// and the folder in icon or list view. It goes into folders in place; Back
// and Forward retrace.
//
// The toolbar's item widths are filemanager-2's, measured from its labels'
// middles: the general rule, fitted to menu-1, puts them elsewhere
// (refcheck/toolbar-appkit.md).

@_spi(Otorongo) import AppKit

package enum ViewMode: String, Sendable {
    case icons, list, columns
}

@MainActor
package protocol BrowserWindowOwner: AnyObject {
    func browserWindowClosed(_ window: BrowserWindow)
    /// It shows another place.
    func browserWindowMoved(_ window: BrowserWindow)
    /// What it shows was read, the folder's time as it was before.
    func browserWindowLoaded(_ window: BrowserWindow, _ loaded: Loaded)
    /// Its things were pressed or selected.
    func browserWindowPressed(_ window: BrowserWindow)
    func browserWindowDrop(_ window: BrowserWindow, _ files: [FilePath], onto folder: FilePath,
        allowing allowed: NSDragOperation) -> DropAction?
    func browserWindowPlaced(_ window: BrowserWindow, _ places: [(FilePath, IconPlace)])
    func browserWindowAcceptDrop(_ window: BrowserWindow, _ files: [FilePath], onto folder: FilePath, at place: IconPlace?,
        allowing allowed: NSDragOperation) -> Bool
    func browserWindowRenamed(_ window: BrowserWindow, _ file: FilePath, to name: String)
}

@MainActor
package final class BrowserWindow: NSObject, NSWindowDelegate, NSToolbarDelegate, IconViewDelegate,
                                    ListViewDelegate {
    package let window: NSWindow
    package let system: any FinderSystem
    package weak var owner: (any BrowserWindowOwner)?
    package private(set) var history: History
    package private(set) var order = SortOrder()
    package private(set) var viewMode: ViewMode
    /// Show dot files and the whole of the disk's top.
    package var showsAllFiles = false { didSet { if showsAllFiles != oldValue { reload() } } }
    package private(set) var content = Content()
    /// The room left where it is shown, as read.
    private var free: Int64?
    /// What is in the folders open in the list, as last read.
    private var childCache: [FilePath: [Entry]] = [:]
    /// The volume of the folder shown, as read.
    package private(set) var folderDevice: UInt64?
    /// Reads asked for, in order. One that lands for another place, or after
    /// a later one has, is dropped: nothing stale is shown, or selectable.
    private var asked = 0, landed = 0
    /// What is waiting for what is shown to be read.
    private var afterLoad: [() -> Void] = []
    /// What is shown has been read, for this place.
    package var isLoaded: Bool { asked == landed }

    package let status: StatusBar
    private let scroll: NSScrollView
    package let iconView: IconView
    package let listView: FinderListView
    package private(set) var columns: FinderColumns!
    package let back: NavigationButton
    package let forward: NavigationButton
    package let viewSwitch: NSSegmentedControl
    package let search = NSSearchField(frame: NSRect(x: 0, y: 0, width: 120, height: 20))
    /// What the search field holds: only names with it in them are shown.
    package private(set) var filter = ""

    /// filemanager-2's window is 615 × 428: the title bar's 23, the
    /// toolbar's 56, and this.
    package static let size = NSSize(width: 615, height: 349)

    private static var scrollerWidth: CGFloat { NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) }

    /// What the window's controls send their actions to.
    private var actions: BrowserActions!

    package init(system: any FinderSystem, place: Place, viewMode: ViewMode = .icons) {
        self.system = system
        history = History(place)
        self.viewMode = viewMode
        window = NSWindow(contentRect: NSRect(origin: NSPoint(x: 100, y: 100), size: Self.size),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        let content = window.contentView!
        let below = Self.size.height - StatusBar.height
        status = StatusBar(frame: NSRect(x: 0, y: below, width: Self.size.width, height: StatusBar.height))
        status.autoresizingMask = [.width, .minYMargin]
        scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: Self.size.width, height: below))
        scroll.autoresizingMask = [.width, .height]
        scroll.hasHorizontalScroller = true
        iconView = IconView(frame: scroll.bounds)
        let sys = system
        listView = FinderListView(now: { sys.now }, calendar: sys.calendar)
        let actions = BrowserActions()
        back = NavigationButton(forward: false, target: actions, action: Selector("goBack:"))
        forward = NavigationButton(forward: true, target: actions, action: Selector("goForward:"))
        viewSwitch = NSSegmentedControl(images: ViewGlyphs.images, trackingMode: .selectOne, target: nil, action: nil)
        super.init()
        actions.browser = self
        self.actions = actions
        // The columns follow the window's order and its choice of files.
        columns = FinderColumns(frame: scroll.frame) { [weak self] path in
            guard let self else { return [] }
            return Content.of(.folder(path), from: self.system.source, order: self.order, all: self.showsAllFiles).entries
        }
        columns.system = system
        content.addSubview(columns.browser)
        columns.onOpen = { [weak self] entry in
            // A folder is gone into by its column; a file opens.
            if let item = entry.item, !item.kind.isBrowsable { self?.system.open(item) }
        }
        columns.onSelect = { [weak self] in
            guard let self else { return }
            self.showStatus()
            self.owner?.browserWindowPressed(self)
        }
        content.addSubview(status)
        content.addSubview(scroll)
        iconView.owner = self
        listView.owner = self
        for (i, width) in [23, 22, 23].enumerated() { viewSwitch.setWidth(CGFloat(width), forSegment: i) }
        viewSwitch.sizeToFit()
        viewSwitch.target = actions
        viewSwitch.action = Selector("switchView:")
        search.target = actions
        search.action = Selector("searched:")
        let toolbar = NSToolbar(identifier: "org.otorongo.finder.browser")
        toolbar._leadingInset = Self.toolbarInset
        toolbar.delegate = self
        window.toolbar = toolbar
        window.delegate = self
        window._onKeyboardArrived = { [weak self] in
            guard let self else { return }
            self.owner?.browserWindowPressed(self)
        }
        window.isReleasedWhenClosed = false
        showMode()
    }

    // MARK: Where it is

    package var place: Place { history.current }

    /// Go to `place`.
    package func go(_ place: Place) {
        guard history.go(place) else { return }
        moved()
    }

    package func goBack(_ sender: Any?) { if history.back() { moved() } }
    package func goForward(_ sender: Any?) { if history.forward() { moved() } }

    /// Up to the folder holding this one.
    package func goUp(_ sender: Any?) {
        if let up = system.places.parent(of: place) { go(up) }
    }

    package func goComputer(_ sender: Any?) { go(.computer) }
    package func goHome(_ sender: Any?) { go(.folder(system.places.home)) }
    package func goFavorites(_ sender: Any?) { go(.folder(system.places.favorites)) }
    package func goApplications(_ sender: Any?) { go(.folder(system.places.applications)) }

    private func moved() {
        filter = ""
        search.stringValue = ""
        iconView.select([])
        listView.outline.deselectAll(nil)
        // Nothing of the last place stays, to be chosen under this one's name,
        // while this one is read.
        content = Content()
        free = nil
        childCache = [:]
        folderDevice = nil
        afterLoad = []
        // Both views, or the one not showing would show the last place's rows
        // under this one's name when it is switched to.
        iconView.show([])
        listView.show([])
        showEntries()
        reload()
        scroll.contentView.scroll(to: .zero)
        scroll.reflectScrolledClipView(scroll.contentView)
        owner?.browserWindowMoved(self)
    }

    // MARK: Showing

    /// Run `work` when what is shown has been read: at once if it has been.
    package func whenShown(_ work: @escaping () -> Void) {
        if isLoaded { work() } else { afterLoad.append(work) }
    }

    /// Read the place again and show it: when it has been read, which is
    /// off the main thread, as a disk may hang.
    package func reload() {
        let showing = place
        asked += 1
        let mine = asked
        let request = LoadRequest(place: showing, order: order, all: showsAllFiles,
                                  expanded: viewMode == .list ? listView.expandedPaths : [])
        system.load(request, key: ObjectIdentifier(self)) { [weak self] loaded in
            guard let self, self.place == showing, mine > self.landed else { return }
            self.landed = mine
            self.show(loaded)
            // What waits for the newest read, not for one that another has
            // overtaken: what it wants may not be in this one.
            if self.isLoaded {
                let waiting = self.afterLoad
                self.afterLoad = []
                for work in waiting { work() }
            }
        }
        showChrome()
    }

    /// What was read is shown.
    private func show(_ loaded: Loaded) {
        content = loaded.content
        free = loaded.free
        childCache = loaded.children
        folderDevice = loaded.folderDevice
        showEntries()
        owner?.browserWindowLoaded(self, loaded)
    }

    private func showChrome() {
        window.title = system.places.title(place)
        titleIcon()
        // The two labels grey together, only while neither button can be
        // used (filemanager-1 against -2).
        let either = history.canGoBack || history.canGoForward
        for item in window.toolbar?.items ?? [] where item.view === back || item.view === forward {
            item.isEnabled = either
        }
        back.isEnabled = history.canGoBack
        forward.isEnabled = history.canGoForward
        if place == .folder(system.places.applications) {
            system.refreshPorts { [weak self] in
                guard let self, self.place == .folder(self.system.places.applications) else { return }
                self.reload()
            }
        }
    }

    private func titleIcon() {
        let name = switch place {
        case .computer: "icon.computer"
        case .folder(let path):
            path == system.places.trash ? "icon.trash" : path == system.places.root ? "icon.disk" : "icon.folder"
        }
        window._titleIcon = NSImage(themeIcon: name, size: NSSize(width: 16, height: 16))
    }

    private var shownEntries: [Entry] {
        guard !filter.isEmpty else { return content.entries }
        let wanted = filter.lowercased()
        return content.entries.filter { $0.name.lowercased().contains(wanted) }
    }

    private func showEntries() {
        switch viewMode {
        case .icons:
            iconView.grid = place == .computer ? .large : .small
            iconView.show(shownEntries)
        case .list:
            listView.mark(order)
            listView.show(shownEntries)
        case .columns:
            columns.show(shownEntries, at: place)
        }
        tile()
        showStatus()
    }

    /// The status bar counts what shows: in a list, its rows, those in open
    /// folders too ("24 items", filemanager-4).
    private func showStatus() {
        guard content.failure == nil else {
            status.text = content.failure!
            return
        }
        let count = viewMode == .list ? listView.outline.numberOfRows : shownEntries.count
        // The column view tells what is chosen in the folder it shows last.
        let chosen = viewMode == .columns ? columns.chosenInShownFolder : 0
        status.text = Words.status(count: count, free: filter.isEmpty ? free : nil, isCut: content.isCut, selected: chosen)
    }

    package func listRowsChanged() {
        tile()
        showStatus()
    }

    /// The vertical scroller shows while there is more than fits; the
    /// horizontal one's track always does (filemanager-1 to -4).
    private func tile() {
        switch viewMode {
        case .icons:
            let height = scroll.frame.height - Self.scrollerWidth
            let rows = iconView.grid.height(count: iconView.entries.count, width: scroll.frame.width - Self.scrollerWidth)
            scroll.hasVerticalScroller = rows > height
            iconView.tile()
        case .list:
            scroll.hasVerticalScroller = true
            listView.outline.tile()
        case .columns:
            return
        }
        scroll.tile()
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    package func setViewMode(_ mode: ViewMode) {
        guard mode != viewMode else { return }
        viewMode = mode
        showMode()
        // What is held now, which is nothing of another place while that is
        // read.
        showEntries()
        reload()
    }

    private func showMode() {
        viewSwitch.selectedSegment = [.icons: 0, .list: 1, .columns: 2][viewMode]!
        scroll.isHidden = viewMode == .columns
        columns.browser.isHidden = viewMode != .columns
        switch viewMode {
        case .icons:
            scroll.documentView = iconView
        case .list:
            scroll.documentView = listView.outline
        case .columns:
            break
        }
    }

    package func switchView(_ sender: Any?) {
        setViewMode([ViewMode.icons, .list, .columns][max(0, min(2, viewSwitch.selectedSegment))])
    }

    package func searched(_ sender: Any?) {
        filter = search.stringValue
        showEntries()
    }

    // MARK: Opening

    /// Select the entries for these files, and show the first.
    package func deselect() {
        iconView.select([])
        listView.outline.deselectAll(nil)
        if viewMode == .columns { columns.show(shownEntries, at: place) }
    }

    package func select(files: [FilePath]) {
        let wanted = Set(files)
        switch viewMode {
        case .icons:
            let indexes = IndexSet(iconView.entries.indices.filter {
                iconView.entries[$0].item.map { wanted.contains($0.path) } == true
            })
            iconView.select(indexes)
            if let first = indexes.first, first < iconView.cells.count {
                iconView.scrollToVisible(iconView.cells[first])
            }
        case .list:
            let outline = listView.outline
            let rows = IndexSet((0..<outline.numberOfRows).filter {
                (outline.item(atRow: $0) as? ListNode)?.entry.item.map { wanted.contains($0.path) } == true
            })
            outline.selectRowIndexes(rows, byExtendingSelection: false)
            if let first = rows.first { outline.scrollRowToVisible(first) }
        case .columns:
            columns.select(files: files)
        }
    }

    package var selectedEntries: [Entry] {
        switch viewMode {
        case .icons: iconView.selectedEntries
        case .list: listView.selectedEntries
        case .columns: columns.selectedEntries
        }
    }

    /// Open one: a folder here, anything else through the system.
    package func open(_ entry: Entry) {
        switch entry.target {
        case .volume(let volume):
            // What has no folder (nothing yet) does nothing.
            if let path = volume.path { go(.folder(path)) }
        case .file(let item):
            if item.kind.isBrowsable, !item.isBroken { go(.folder(item.path)) } else { system.open(item) }
        }
    }

    /// Open several: the folders among them can't all be gone into, so only a
    /// folder alone is.
    package func openAll(_ entries: [Entry]) {
        if entries.count == 1 { return open(entries[0]) }
        for entry in entries { if let item = entry.item, !item.kind.isBrowsable { system.open(item) } }
    }

    package func openSelection(_ sender: Any?) { openAll(selectedEntries) }

    package func iconViewOpen(_ view: IconView, _ entries: [Entry]) { openAll(entries) }
    // A selection changes too when what is shown is read again: only a press
    // or a key chooses the window.
    package func iconViewSelectionDidChange(_ view: IconView) {}
    package func iconViewPressed(_ view: IconView) { owner?.browserWindowPressed(self) }
    package func iconViewRename(_ view: IconView, _ file: FilePath) { rename(file) }

    /// Edit the name of `file` where it shows.
    package func rename(_ file: FilePath) {
        guard !system.trashSeen.holds(file) else { return }
        let done: (FilePath, String) -> Void = { [weak self] file, name in
            guard let self else { return }
            self.owner?.browserWindowRenamed(self, file, to: name)
        }
        switch viewMode {
        case .icons: iconView.rename(file, done: done)
        case .list: listView.rename(file, done: done)
        // Not built in columns: the name is not edited where it shows.
        case .columns: break
        }
    }

    /// The folder a drop onto `entry` goes into; nil for the place shown.
    private func folder(for entry: Entry?) -> FilePath? {
        if let entry { return entry.item?.path }
        if case .folder(let path) = place { return path }
        return nil
    }

    package func iconViewDrop(_ view: IconView, _ files: [FilePath], onto entry: Entry?,
        allowing allowed: NSDragOperation) -> DropAction? {
        guard let folder = folder(for: entry) else { return nil }
        return owner?.browserWindowDrop(self, files, onto: folder, allowing: allowed) ?? nil
    }

    package func iconViewFolder(_ view: IconView) -> FilePath? {
        guard case .folder(let path) = place, path != system.places.trash else { return nil }
        return path
    }

    package func iconViewPlaced(_ view: IconView, _ places: [(FilePath, IconPlace)]) {
        owner?.browserWindowPlaced(self, places)
    }

    package func iconViewAcceptDrop(_ view: IconView, _ files: [FilePath], onto entry: Entry?, at place: IconPlace?,
        allowing allowed: NSDragOperation) -> Bool {
        guard let folder = folder(for: entry) else { return false }
        return owner?.browserWindowAcceptDrop(self, files, onto: folder, at: place, allowing: allowed) ?? false
    }

    package func listDrop(_ files: [FilePath], onto entry: Entry?,
        allowing allowed: NSDragOperation) -> DropAction? {
        iconViewDrop(iconView, files, onto: entry, allowing: allowed)
    }
    package func listAcceptDrop(_ files: [FilePath], onto entry: Entry?,
        allowing allowed: NSDragOperation) -> Bool {
        iconViewAcceptDrop(iconView, files, onto: entry, at: nil, allowing: allowed)
    }
    package func listRename(_ file: FilePath) { rename(file) }
    package func listPressed() { owner?.browserWindowPressed(self) }

    /// What is at `path`, if it is in an open folder of the list.
    package func cachedItem(at path: FilePath) -> FileItem? {
        for entries in childCache.values {
            if let item = entries.lazy.compactMap(\.item).first(where: { $0.path == path }) { return item }
        }
        return nil
    }

    /// What is in an open folder: nil while it is being read.
    package func listEntries(in item: FileItem) -> [Entry]? {
        guard item.kind.isBrowsable else { return [] }
        if let known = childCache[item.path] { return known }
        let showing = place, path = item.path, asking = order, all = showsAllFiles
        let request = LoadRequest(place: .folder(path), order: order, all: showsAllFiles)
        // Answered at once, where nothing waits for a disk: then it is the
        // answer here, not a later arrival.
        let inCall = Box(true)
        system.load(request, key: ObjectIdentifier(self)) { [weak self] loaded in
            // Not for a place left, nor an order or a choice of files since
            // changed: that read is read again with the next.
            guard let self, self.place == showing, self.order == asking, self.showsAllFiles == all else { return }
            self.childCache[path] = loaded.content.entries
            if !inCall.value { self.listView.childrenArrived(path, loaded.content.entries) }
        }
        inCall.value = false
        return childCache[path]
    }

    private final class Box {
        var value: Bool
        init(_ value: Bool) { self.value = value }
    }
    package func listOpen(_ entries: [Entry]) { openAll(entries) }
    package func listSort(_ order: SortOrder) {
        self.order = order
        reload()
    }

    // MARK: Toolbar

    private enum Item: String {
        case back, forward, view, computer, home, favorites, applications, search

        var label: String {
            switch self {
            case .view: "View"
            default: rawValue.prefix(1).uppercased() + rawValue.dropFirst()
            }
        }

        var width: CGFloat {
            switch self {
            case .back: 39
            case .forward: 58
            case .view: 86
            case .computer: 66
            case .home: 48
            case .favorites: 60
            case .applications: 81
            case .search: 139
            }
        }
    }

    static let toolbarInset: CGFloat = 9

    private static var identifiers: [NSToolbarItem.Identifier] {
        let named: (Item) -> NSToolbarItem.Identifier = { NSToolbarItem.Identifier($0.rawValue) }
        return [named(.back), named(.forward), named(.view), .separator, named(.computer), named(.home),
                named(.favorites), named(.applications), named(.search)]
    }

    package func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        Self.identifiers
    }
    package func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        Self.identifiers
    }

    package func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                         willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        guard let kind = Item(rawValue: identifier.rawValue) else { return nil }
        let item = NSToolbarItem(itemIdentifier: identifier)
        item.label = kind.label
        item._width = kind.width
        // The buttons are enabled by where the window has been, not by the
        // toolbar's validation.
        item.autovalidates = false
        func place(_ icon: String, _ action: String) {
            item.image = NSImage(themeIcon: icon, size: NSSize(width: 32, height: 32))
            item.target = actions
            item.action = Selector(action)
        }
        switch kind {
        case .back: item.view = back
        case .forward: item.view = forward
        case .view: item.view = viewSwitch
        case .search: item.view = search
        case .computer: place("icon.computer", "goComputer:")
        case .home: place("icon.home", "goHome:")
        case .favorites: place("icon.favorites", "goFavorites:")
        case .applications: place("icon.applications", "goApplications:")
        }
        return item
    }

    // MARK: Window

    package func windowDidResize(_ notification: Notification) { tile() }

    package func windowWillClose(_ notification: Notification) { owner?.browserWindowClosed(self) }

    /// A window that comes to the front shows what is there now.
    package func windowDidBecomeKey(_ notification: Notification) { reload() }

    package func show() {
        reload()
        window.makeKeyAndOrderFront(nil)
        _ = window.makeFirstResponder(viewMode == .icons ? iconView : listView.outline)
    }
}

/// The targets of a browser window's controls.
@Responder
@MainActor
final class BrowserActions: NSObject {
    weak var browser: BrowserWindow?

    @IBAction func goBack(_ sender: Any?) { browser?.goBack(sender) }
    @IBAction func goForward(_ sender: Any?) { browser?.goForward(sender) }
    @IBAction func goComputer(_ sender: Any?) { browser?.goComputer(sender) }
    @IBAction func goHome(_ sender: Any?) { browser?.goHome(sender) }
    @IBAction func goFavorites(_ sender: Any?) { browser?.goFavorites(sender) }
    @IBAction func goApplications(_ sender: Any?) { browser?.goApplications(sender) }
    @IBAction func switchView(_ sender: Any?) { browser?.switchView(sender) }
    @IBAction func searched(_ sender: Any?) { browser?.searched(sender) }
}
