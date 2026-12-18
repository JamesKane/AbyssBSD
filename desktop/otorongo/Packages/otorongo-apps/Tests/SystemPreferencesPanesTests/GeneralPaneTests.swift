// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct GeneralPaneTests {
    func store() -> PreferenceStore {
        let name = "com.otorongo.test.general.\(UUID().uuidString)"
        return PreferenceStore(suiteName: name)
    }

    @Test func theDefaultsAreJaguars() {
        let m = GeneralModel(store())
        #expect(m.appearance == 0 && m.highlight == 0 && m.arrowsTogether && !m.scrollsToHere)
        #expect(m.recentApplications == 10 && m.recentDocuments == 10 && m.smoothing == 0 && m.smoothingLimit == 8)
    }

    @Test func aModelRoundTripsThroughTheStore() {
        let s = store()
        var m = GeneralModel()
        m.appearance = 1; m.highlight = 3; m.arrowsTogether = false; m.scrollsToHere = true
        m.recentApplications = 20; m.recentDocuments = 0; m.smoothing = 2; m.smoothingLimit = 10
        m.write(to: s)
        #expect(GeneralModel(s) == m)
        // Graphite is Jaguar's variant 6.
        #expect(s.int(GeneralKeys.appearance, default: 0) == 6)
    }

    @Test func outOfRangeStoredValuesAreClamped() {
        let s = store()
        s.set(99, for: GeneralKeys.highlight)
        s.set(-4, for: GeneralKeys.smoothing)
        let m = GeneralModel(s)
        #expect(m.highlight == GeneralModel.highlights.count - 1 && m.smoothing == 0)
    }

    @Test func choosingInThePaneIsSavedAtOnce() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = GeneralPane(store: s)
        pane.ensureMainView()
        // The radios exclude one another and the choice is saved.
        #expect(pane.arrowButtons.map { $0.state == .on } == [false, true])
        NSApp.sendAction(Selector("arrowsChosen:"), to: pane, from: pane.arrowButtons[0])
        #expect(pane.arrowButtons.map { $0.state == .on } == [true, false])
        #expect(GeneralModel(s).arrowsTogether == false)
        NSApp.sendAction(Selector("pagingChosen:"), to: pane, from: pane.pagingButtons[1])
        #expect(GeneralModel(s).scrollsToHere)
        // A pop-up.
        let p = try #require(pane.popUp("docs"))
        p.selectItem(at: 3)
        NSApp.sendAction(Selector("popUpChanged:"), to: pane, from: p)
        #expect(GeneralModel(s).recentDocuments == 15)
        let q = try #require(pane.popUp("appearance"))
        q.selectItem(at: 1)
        NSApp.sendAction(Selector("popUpChanged:"), to: pane, from: q)
        #expect(GeneralModel(s).appearance == 1)
        #expect(s.int(GeneralKeys.appearance, default: 0) == 6)
        // The names the notification carries are the toolkit's ColorVariant raw values.
        #expect(GeneralModel.variantNames == ["blue", "graphite"])
        // Choosing a highlight colour is saved and announced to running programs (the object is the index).
        final class Heard: @unchecked Sendable { var objects: [Any] = [] }
        let heard = Heard()
        let token = DistributedNotificationCenter.default().addObserver(
            forName: GeneralKeys.highlightChanged, object: nil, queue: nil) { heard.objects.append($0.object as Any) }
        defer { DistributedNotificationCenter.default().removeObserver(token) }
        let h = try #require(pane.popUp("highlight"))
        h.selectItem(at: 3)
        NSApp.sendAction(Selector("popUpChanged:"), to: pane, from: h)
        #expect(GeneralModel(s).highlight == 3)
        #expect(heard.objects.compactMap { ($0 as? NSNumber)?.intValue } == [3])
    }
}
