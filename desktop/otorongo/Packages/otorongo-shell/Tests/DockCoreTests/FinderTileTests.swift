// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder's tile (PHASE4 S5.6): first, and neither removed nor quit.

import Testing
@testable import DockCore
import WaylandClient

@MainActor @Suite struct FinderTileTests {
    private let finder = DockApplication(identifier: finderIdentifier, name: "Finder", icon: "")
    private let editor = DockApplication(identifier: "editor", name: "Editor", icon: "")

    @Test func itCannotBeTakenOutAndOffersNeitherToQuitNorRemove() throws {
        var model = DockModel(kept: [finder, editor])
        model.keep(finder, false)
        model.keep(editor, false)
        #expect(model.kept == [finder])
        #expect(DockMenu(for: model.tiles[0])?.menu.items.map(\.title) == ["Open"])
        _ = model.running([ShellApplication(app: 3, appID: "finder", processID: 30, isHidden: false,
                                            windows: [ShellWindow(id: 1, title: "kim", isMinimized: false)])])
        model.identified(30, as: finder)
        let tile = model.tiles[0]
        #expect(tile.isRunning && DockMenu(for: tile)?.menu.items.map(\.title) == ["kim"])
    }
}
