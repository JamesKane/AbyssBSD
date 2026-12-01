// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock's Trash (PHASE4 S5.6).

import Testing
import FinderCore
@_spi(Otorongo) import AppKit
@testable import DockCore

@MainActor private final class Services: DockServices {
    var shown = 0
    var thrown: [FilePath] = []
    func find(_ identifier: String, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(nil) }
    func identify(_ process: Int32, reply: @escaping @MainActor (DockApplication?) -> Void) { reply(nil) }
    func launch(_ identifier: String, reply: @escaping @MainActor (String?) -> Void) { reply(nil) }
    func reopen(_ process: Int32) {}
    func quit(_ process: Int32) {}
    func showTrash() { shown += 1 }
    func trash(_ files: [FilePath], reply: @escaping @MainActor (String?) -> Void) {
        thrown += files
        reply(nil)
    }
    func trashIsEmpty(reply: @escaping @MainActor (Bool) -> Void) { reply(thrown.isEmpty) }
}

@MainActor private final class Shell: DockShell {
    func activate(app: UInt32) {}
    func activate(window: UInt32) {}
}

@MainActor @Suite(.serialized) struct TrashTileTests {
    @Test func aClickShowsItAndWhatIsDroppedFillsIt() {
        let app = NSApplication.shared
        app._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 105), styleMask: [],
                              backing: .buffered, defer: false)
        let view = DockView(frame: NSRect(x: 0, y: 0, width: 300, height: 105))
        window.contentView = view
        let services = Services(), shell = Shell()
        let dock = Dock(window: window, view: view, services: services, shell: shell, displayWidth: 1024)
        var said: [String] = []
        dock.trace = { said.append($0) }
        dock.keep([])
        #expect(view.tiles.map(\.name) == ["Trash"])
        dock.lookAtTrash()
        #expect(!view.trashIsFull)
        view.onClick?(view.tiles[0])
        #expect(services.shown == 1)
        let two = [FilePath("/home/kim/a")!, FilePath("/home/kim/b")!]
        view.onThrownAway?(two)
        #expect(services.thrown == two && view.trashIsFull)
        #expect(said.contains("throw away 2") && said.contains("Trash full"))
        withExtendedLifetime((dock, shell, window)) {}
    }
}
