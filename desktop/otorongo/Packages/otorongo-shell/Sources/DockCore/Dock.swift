// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock (PHASE4 S3.6): follows what runs, and on a click starts an
// application or brings it forward. What asks another process does it away
// from the main thread: a slow `lsd` or application never stops the Dock.

@_spi(Otorongo) import AppKit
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
}

/// What the Dock asks of the WindowServer.
@MainActor
package protocol DockShell: AnyObject {
    func activate(app: UInt32)
}

@MainActor
package final class Dock {
    private var model = DockModel()
    private unowned let window: NSWindow
    private let view: DockView
    private let services: any DockServices
    private let shell: any DockShell
    private let displayWidth: CGFloat
    /// One line for each change of state, for tests and the session log.
    package var trace: ((String) -> Void)?
    private var traced = ""
    /// Processes already asked about, awaiting an answer.
    private var asked: Set<Int32> = []

    package init(window: NSWindow, view: DockView, services: any DockServices, shell: any DockShell,
                 displayWidth: CGFloat) {
        self.window = window
        self.view = view
        self.services = services
        self.shell = shell
        self.displayWidth = displayWidth
        view.onClick = { [weak self] tile in self?.clicked(tile) }
        show()
    }

    package var tiles: [DockTile] { view.tiles }
    package var layout: DockLayout { view.layout }

    /// Keep these applications in the Dock, in this order. One that `lsd`
    /// doesn't know is left out.
    package func keep(_ identifiers: [String]) {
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
        let unknown = model.running(list)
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

    private func clicked(_ tile: DockTile) {
        guard tile.kind == .application else { return }
        if let app = tile.app {
            trace?("activate \(tile.name)")
            shell.activate(app: app)
            services.reopen(tile.processID)
        } else if !tile.identifier.isEmpty {
            trace?("launch \(tile.name)")
            services.launch(tile.identifier) { [weak self] why in
                if let why { self?.trace?("launch failed: \(why)") }
            }
        }
    }

    private func show() {
        let tiles = model.tiles
        let others = tiles.filter { $0.kind == .trash }.count
        let layout = DockLayout(applications: tiles.count - others, others: others, displayWidth: displayWidth)
        view.tiles = tiles
        view.layout = layout
        if window.frame.width != layout.width {
            window.setContentSize(NSSize(width: layout.width, height: DockLayout.shelfHeight))
        }
        let line = "tiles " + tiles.map { $0.name + ($0.isRunning ? "*" : "") }.joined(separator: " | ")
        if line != traced {
            traced = line
            trace?(line)
            // Where each is, from the shelf's left: what a script clicks.
            trace?("shelf \(Int(layout.width)) centres " + layout.frames.map { String(Int($0.midX)) }.joined(separator: " "))
        }
    }
}
