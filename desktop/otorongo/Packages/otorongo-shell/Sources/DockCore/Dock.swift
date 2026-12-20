// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock (PHASE4 S3.6): follows what runs, and on a click starts an
// application or brings it forward. What asks another process does it away
// from the main thread: a slow `lsd` or application never stops the Dock.

@_spi(Otorongo) import AppKit
import FinderCore
@_spi(Otorongo) import OtoIPC
import WaylandClient

/// What the Dock asks of the session: `lsd` and applications. Each answer
/// comes on the main actor.
@MainActor
package protocol DockServices: AnyObject {
    func find(_ identifier: String, reply: @escaping @MainActor (DockApplication?) -> Void)
    func identify(_ process: Int32, reply: @escaping @MainActor (DockApplication?) -> Void)
    /// Start it; `reply` has why not, or nil.
    func launch(_ identifier: String, reply: @escaping @MainActor (String?) -> Void)
    /// Tell a running application it was opened again.
    func reopen(_ process: Int32)
    /// Ask a running application to quit, as its Quit does.
    func quit(_ process: Int32)
    /// Have the Finder show the Trash.
    func showTrash()
    /// Have the Finder show where the application `identifier` is, selected
    /// in its folder (a Dock menu's Show In Finder).
    func showInFinder(_ identifier: String)
    /// Put files in the Trash; `reply` has why not, or nil.
    func trash(_ files: [FilePath], reply: @escaping @MainActor (String?) -> Void)
    /// Whether there is anything in the Trash.
    func trashIsEmpty(reply: @escaping @MainActor (Bool) -> Void)
    /// What a running application adds to its tile's menu
    /// (`applicationDockMenu(_:)`), nil for nothing or no answer. Asked each
    /// time the menu is.
    func dockMenu(of process: Int32, reply: @escaping @MainActor (DockApplicationMenu?) -> Void)
    /// Choose an item of that menu, by its verb: the application runs it.
    func chooseDockItem(_ verb: String, of process: Int32)
}

extension DockServices {
    package func dockMenu(of process: Int32, reply: @escaping @MainActor (DockApplicationMenu?) -> Void) { reply(nil) }
    package func chooseDockItem(_ verb: String, of process: Int32) {}
    package func showInFinder(_ identifier: String) {}
}

/// What the Dock asks of the WindowServer.
@MainActor
package protocol DockShell: AnyObject {
    func activate(app: UInt32)
    func activate(window: UInt32)
    /// Say where foreign toplevel `id`'s tile is, in the Dock surface's
    /// coordinates (`set_rectangle`). Nothing by default.
    func setTile(of toplevel: UInt32, _ rectangle: DockTargets.Rectangle)
}

extension DockShell {
    package func setTile(of toplevel: UInt32, _ rectangle: DockTargets.Rectangle) {}
}

@MainActor
package final class Dock {
    private var model = DockModel()
    private unowned let window: NSWindow
    private let view: DockView
    private let services: any DockServices
    private let shell: any DockShell
    private let displayWidth: CGFloat
    private let displayHeight: CGFloat
    /// One line for each change of state, for tests and the session log.
    package var trace: ((String) -> Void)?
    private var traced = ""
    /// The side magnified tiles grow to, nil for none: the person's setting.
    package var largest: CGFloat? {
        didSet {
            view.largest = largest
            show()
        }
    }
    /// What the person chose in Dock preferences, as last applied (`apply(_:)`).
    package private(set) var settings = DockSettings()
    /// The Dock's edge, and the exclusive zone it keeps there, changed: place the surface (the layer).
    package var onPlacement: ((DockPosition, Int32) -> Void)?
    /// The choice of how a window goes to the Dock, when the person has made one.
    package var onMinimizeEffect: ((DockSettings.MinimizeEffect) -> Void)?
    private var switcher = Switcher()
    /// What is kept changed, by the person: to be remembered.
    package var onKeptChange: (([String]) -> Void)?
    /// Processes already asked about, awaiting an answer.
    private var asked: Set<Int32> = []
    /// The WindowServer's last listing, and the standard window list.
    private var listed: [ShellApplication] = []
    private var foreign: [ForeignToplevelInfo] = []
    /// What each foreign toplevel was last told its tile is.
    private var told: [UInt32: DockTargets.Rectangle] = [:]
    private var surfaceSize = NSSize.zero

    // MARK: Auto-hide

    private var autoHide = DockAutoHide()
    /// The time, in seconds from any fixed point: injected by the tests.
    package var clock: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
    /// Ask for `tick()` after this long. The Dock's own is a timer on the run loop; the tests record it.
    package var scheduleWake: (TimeInterval) -> Void = { _ in }
    private var wakeTimer: Timer?
    /// The reduce-effects flag: the Dock goes in and out at once.
    package var reduceEffects = false {
        didSet { autoHide.reduce = reduceEffects }
    }
    /// How far out of sight the Dock is (0 in view, 1 gone), for tests and the log.
    package var hiddenAmount: CGFloat { autoHide.slide(at: clock()) }
    private var tracedHidden = false

    private func hidingPointerEntered() {
        autoHide.pointerEntered(at: clock())
        hidingChanged()
    }

    private func hidingPointerLeft() {
        autoHide.pointerLeft(at: clock())
        hidingChanged()
    }

    /// Time has passed (the wake the Dock asked for).
    package func tick() {
        autoHide.tick(at: clock())
        hidingChanged()
    }

    /// Show the Dock where the slide has it, take the pointer where it should, and ask for the next frame.
    private func hidingChanged() {
        let now = clock()
        let amount = autoHide.slide(at: now)
        view.slide = amount
        view.stripOnly = autoHide.isStrip(at: now)
        window._layerInputRect = view.inputRect
        let hidden = autoHide.enabled && amount >= 1
        if hidden != tracedHidden { tracedHidden = hidden; trace?(hidden ? "hidden" : "revealed") }
        wakeTimer?.invalidate()
        wakeTimer = nil
        if let delay = autoHide.wake(at: now) { scheduleWake(delay) }
    }

    /// The exclusive zone the Dock keeps at its edge: none while it hides, so windows use the whole display.
    private func zone(for settings: DockSettings) -> Int32 {
        settings.autohides ? 0 : Int32(DockLayout.shelfHeight(forTile: CGFloat(settings.tileSize)))
    }

    package init(window: NSWindow, view: DockView, services: any DockServices, shell: any DockShell,
                 displayWidth: CGFloat, displayHeight: CGFloat = 768) {
        self.window = window
        self.view = view
        self.services = services
        self.shell = shell
        self.displayWidth = displayWidth
        self.displayHeight = displayHeight
        view.onThrownAway = { [weak self] files in self?.thrownAway(files) }
        view.onClick = { [weak self] tile in self?.clicked(tile) }
        view.onMove = { [weak self] identifier, over in self?.moved(identifier, overTile: over) }
        view.onMagnify = { [weak self, weak window, weak view] in
            guard let view else { return }
            window?._layerInputRect = view.inputRect
            self?.saidMagnified(view.shown != view.layout)
        }
        window.acceptsMouseMovedEvents = true
        _ = window.makeFirstResponder(view)
        window._onPointerExit = { [weak self, weak view] in
            view?.pointerLeft()
            self?.hidingPointerLeft()
        }
        window._onPointerEnter = { [weak self, weak view] location in
            view?.pointerCame(to: location)
            self?.hidingPointerEntered()
        }
        scheduleWake = { [weak self] delay in
            guard let self else { return }
            self.wakeTimer?.invalidate()
            let timer = Timer(fire: Date(timeIntervalSinceNow: delay), interval: 0, repeats: false) {
                [weak self] _ in MainActor.assumeIsolated { self?.tick() }
            }
            RunLoop.current.add(timer, forMode: .common)
            self.wakeTimer = timer
        }
        view.onMenu = { [weak self] tile, frame in self?.showMenu(tile, at: frame) }
        view.onBounce = { [weak self] line in self?.trace?(line) }
        show()
    }

    package var tiles: [DockTile] { view.tiles }
    package var layout: DockLayout { view.layout }

    /// Keep these applications in the Dock, in this order. One that `lsd`
    /// doesn't know is left out.
    package func keep(_ identifiers: [String]) {
        // The Finder comes first whatever was kept.
        let identifiers = [finderIdentifier] + identifiers.filter { $0 != finderIdentifier }
        var found: [String: DockApplication] = [:]
        var waiting = identifiers.count
        for identifier in identifiers {
            services.find(identifier) { [weak self] app in
                found[identifier] = app
                waiting -= 1
                guard waiting == 0, let self else { return }
                self.model.kept = identifiers.compactMap { found[$0] }
                self.show()
            }
        }
    }

    /// The WindowServer's word on what runs.
    package func running(_ list: [ShellApplication]) {
        listed = list
        let unknown = model.running(list)
        defer { for id in view.bouncingIdentifiers where model.tiles.contains(where: { $0.identifier == id && $0.isRunning }) { view.stopBouncing(id) } }
        asked.formIntersection(list.map(\.processID))
        for process in unknown where asked.insert(process).inserted {
            services.identify(process) { [weak self] app in
                guard let self else { return }
                self.asked.remove(process)
                self.model.identified(process, as: app)
                self.show()
            }
        }
        show()
    }

    /// The standard window list changed.
    package func foreignToplevels(_ list: [ForeignToplevelInfo]) {
        foreign = list
        told = told.filter { id, _ in list.contains { $0.id == id } }
        placeTiles()
    }

    /// Tell the WindowServer where each window's tile is, or will be, for
    /// what changed since it was last told.
    func placeTiles() {
        guard !foreign.isEmpty, surfaceSize.width > 0 else { return }
        let tiles = model.tiles
        let applications = tiles.filter { $0.kind == .application }.count
        let others = tiles.count - applications
        // Where a window not yet minimised will go: one tile more, before the Trash.
        let after = makeLayout(applications: applications, others: others + 1)
        let afterSize = surfaceSize(for: after)
        let shellOf = DockTargets.pair(foreign: foreign, applications: listed)
        for f in foreign {
            guard let w = shellOf[f.id] else { continue }
            let rectangle: DockTargets.Rectangle?
            if let i = tiles.firstIndex(where: { $0.kind == .minimized(window: w) }) {
                rectangle = DockTargets.rectangle(layout: view.layout, index: i, surfaceWidth: surfaceSize.width,
                                                  surfaceHeight: surfaceSize.height, position: settings.position)
            } else {
                rectangle = DockTargets.rectangle(layout: after, index: others - 1 + applications, surfaceWidth: afterSize.width,
                                                  surfaceHeight: afterSize.height, position: settings.position)
            }
            guard let rectangle, told[f.id] != rectangle else { continue }
            told[f.id] = rectangle
            shell.setTile(of: f.id, rectangle)
            trace?("tile \(f.title): \(rectangle.x),\(rectangle.y) \(rectangle.width)x\(rectangle.height)")
        }
    }

    /// The display's length along the Dock's edge.
    private var along: CGFloat { settings.position.isVertical ? displayHeight : displayWidth }

    private func makeLayout(applications: Int, others: Int) -> DockLayout {
        DockLayout(applications: applications, others: others, displayWidth: along,
                   largestTile: CGFloat(settings.tileSize))
    }

    /// The surface's size for a layout: `show()`'s own sum. The shelf's length along the edge by its depth,
    /// then the same in the view's axes.
    private func surfaceSize(for layout: DockLayout) -> NSSize {
        let tall = max(layout.height, layout.frames.first.map { $0.minY + (largest ?? 0) } ?? 0)
        let wide = min(along, layout.width + 2 * layout.spread(largest: largest ?? 0))
        let room = settings.position.isVertical ? DockView.sideLabelRoom : DockView.labelRoom
        return settings.position.viewSize(along: max(layout.width, wide), across: tall + room)
    }

    /// Take the person's choices (at start, and when Dock preferences posts a change). What did not change
    /// is left alone. Each change is one line of the trace.
    package func apply(_ new: DockSettings) {
        let old = settings
        guard new != old else { return }
        settings = new
        trace?("settings \(new.encoded)")
        view.animatesLaunch = new.animatesLaunch
        view.position = new.position
        if new.position != old.position || new.tileSize != old.tileSize || new.autohides != old.autohides {
            trace?("placement \(new.position.rawValue) zone \(zone(for: new))")
            onPlacement?(new.position, zone(for: new))
        }
        if new.autohides != old.autohides {
            autoHide.setEnabled(new.autohides, at: clock())
            hidingChanged()
        }
        if new.largest != largest { largest = new.largest }
        if let effect = new.minimizeEffect, effect != old.minimizeEffect { onMinimizeEffect?(effect) }
        show()
        // Where each window's tile is moves with the shelf.
        told = [:]
        placeTiles()
    }

    private func clicked(_ tile: DockTile) {
        if case .minimized(let window) = tile.kind {
            trace?("restore \(tile.name)")
            shell.activate(window: window)
            return
        }
        if tile.kind == .trash {
            trace?("open the Trash")
            services.showTrash()
            return
        }
        guard tile.kind == .application else { return }
        if let app = tile.app {
            trace?("activate \(tile.name)")
            shell.activate(app: app)
            services.reopen(tile.processID)
        } else if !tile.identifier.isEmpty {
            trace?("launch \(tile.name)")
            let identifier = tile.identifier
            view.startBouncing(identifier)
            services.launch(tile.identifier) { [weak self] why in
                if let why {
                    self?.trace?("launch failed: \(why)")
                    self?.view.stopBouncing(identifier)
                }
            }
        }
    }

    /// A kept application was let go over tile `index`: it takes that tile's place among those kept.
    func moved(_ identifier: String, overTile index: Int) {
        let tiles = model.tiles
        guard index < tiles.count, tiles[index].kind == .application, tiles[index].isKept,
              let to = model.kept.firstIndex(where: { $0.identifier == tiles[index].identifier }),
              model.move(identifier, toKeptIndex: to) else { return }
        trace?("move \(identifier) to \(to)")
        show()
        onKeptChange?(model.kept.map(\.identifier))
    }

    /// Files were let go on the Trash.
    private func thrownAway(_ files: [FilePath]) {
        trace?("throw away \(files.count)")
        services.trash(files) { [weak self] why in
            if let why { self?.trace?("not thrown away: \(why)") }
            self?.lookAtTrash()
        }
    }

    /// Whether the Trash holds anything, which its tile's picture shows.
    package func lookAtTrash() {
        // The service asks each trash by itself and tells of each as it is
        // answered, and starts no look while one is under way.
        services.trashIsEmpty { [weak self] empty in
            guard let self, self.view.trashIsFull == empty else { return }
            self.view.trashIsFull = !empty
            self.trace?(empty ? "Trash empty" : "Trash full")
        }
    }

    private var watchingTrash: Timer?

    /// Look at the Trash every little while: others put things in it.
    package func watchTrash(every seconds: TimeInterval = 2) {
        lookAtTrash()
        watchingTrash?.invalidate()
        let timer = Timer(fire: Date(timeIntervalSinceNow: seconds), interval: seconds, repeats: true) {
            [weak self] _ in MainActor.assumeIsolated { self?.lookAtTrash() }
        }
        RunLoop.current.add(timer, forMode: .common)
        watchingTrash = timer
    }

    /// The application in front changed.
    package func inFront(_ app: UInt32) { switcher.inFront(app) }

    /// ⌘-Tab, or with ⇧.
    package func switchApplications(forward: Bool) {
        switcher.step(forward: forward, running: view.tiles.compactMap(\.app))
        mark()
        if let chosen = view.tiles.first(where: { $0.app != nil && $0.app == switcher.selection }) {
            trace?("switching to \(chosen.name)")
        }
    }

    package func switchingEnded(cancelled: Bool) {
        let chosen = switcher.end(cancelled: cancelled)
        mark()
        guard let chosen, let tile = view.tiles.first(where: { $0.app == chosen }) else { return }
        trace?("switched to \(tile.name)")
        shell.activate(app: chosen)
    }

    private func mark() {
        view.chosen = switcher.selection.flatMap { app in view.tiles.firstIndex { $0.app == app } }
    }

    private var magnified = false

    private func saidMagnified(_ now: Bool) {
        guard now != magnified else { return }
        magnified = now
        trace?(now ? "magnified" : "at rest")
    }

    private func showMenu(_ tile: DockTile, at frame: NSRect) {
        // A running application is asked for its own items first, which go
        // above the Dock's. One that is slow or has none costs the menu a
        // moment (the call is bounded), never its standard rows.
        guard tile.isRunning, tile.processID > 0 else { return present(tile, extras: nil, at: frame) }
        services.dockMenu(of: tile.processID) { [weak self] extras in
            self?.present(tile, extras: extras, at: frame)
        }
    }

    private func present(_ tile: DockTile, extras: DockApplicationMenu?, at frame: NSRect) {
        guard let menu = DockMenu(for: tile, extras: extras) else { return }
        trace?("menu \(tile.name): " + menu.menu.items.filter { !$0.isSeparatorItem }.map(\.title)
            .joined(separator: " | "))
        // The compositor flips it up, there being no room below.
        MenuTracking.begin(menu.menu, in: window, anchor: frame, checked: nil) { [weak self] item in
            guard let item, let command = menu.command(of: item) else { return }
            self?.run(command, for: tile)
        }
    }

    /// Do what was chosen in `tile`'s menu.
    package func run(_ command: DockCommand, for tile: DockTile) {
        let application = DockApplication(identifier: tile.identifier, name: tile.name, icon: tile.icon)
        switch command {
        case .window(let id):
            trace?("window of \(tile.name)")
            shell.activate(window: id)
        case .application(let verb):
            trace?("dock item \(verb) of \(tile.name)")
            if tile.processID > 0 { services.chooseDockItem(verb, of: tile.processID) }
        case .open:
            clicked(tile)
        case .showInFinder:
            trace?("show \(tile.name) in the Finder")
            services.showInFinder(tile.identifier)
        case .quit:
            trace?("quit \(tile.name)")
            if tile.processID > 0 { services.quit(tile.processID) }
        case .keep, .remove:
            trace?("\(command == .keep ? "keep" : "remove") \(tile.name)")
            model.keep(application, command == .keep)
            show()
            onKeptChange?(model.kept.map(\.identifier))
        }
    }

    private func show() {
        let tiles = model.tiles
        let applications = tiles.filter { $0.kind == .application }.count
        let layout = makeLayout(applications: applications, others: tiles.count - applications)
        view.tiles = tiles
        view.layout = layout
        mark()
        // Taller than the shelf by the labels' room, which lets the pointer
        // through.
        // The surface is sized for the tiles at their largest, so that the
        // pointer's moving never resizes it.
        let size = surfaceSize(for: layout)
        if window.frame.size != size { window.setContentSize(size) }
        surfaceSize = size
        defer { placeTiles() }
        window._layerInputRect = view.inputRect
        let line = "tiles " + tiles.map { tile in
            if case .minimized = tile.kind { return "[\(tile.name)]" }
            return tile.name + (tile.isRunning ? "*" : "")
        }.joined(separator: " | ")
        if line != traced {
            traced = line
            trace?(line)
            // Where each is, from the shelf's left: what a script clicks.
            trace?("shelf \(Int(layout.width)) centres " + layout.frames.map { String(Int($0.midX)) }.joined(separator: " "))
        }
    }
}
