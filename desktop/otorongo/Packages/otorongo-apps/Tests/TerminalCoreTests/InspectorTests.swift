// SPDX-License-Identifier: BSD-2-Clause
//
// Terminal's inspector and preferences (PHASE6 S5): the models as values, the
// panels through the responder chain's own `sendAction`.

@_spi(Otorongo) import AppKit
import Foundation
import Testing
@testable import TerminalCore
import TerminalEngine

@MainActor
private func defaults() -> UserDefaults { UserDefaults(suiteName: "com.otorongo.test.terminal.\(UUID().uuidString)")! }

@Suite struct TerminalPreferencesModelTests {
    @Test func defaultsAreJaguarsEightyByTwentyFourOfAShell() {
        let p = TerminalPreferences()
        #expect(p.columns == 80 && p.rows == 24 && !p.runsCommandOnStartup && p.exitBehavior == .keepOpen)
        #expect(p.startupArguments(shell: ["/bin/sh", "-l"]) == ["/bin/sh", "-l"])
    }

    @Test @MainActor func writtenPreferencesComeBackAndBadOnesAreClamped() {
        let d = defaults()
        var p = TerminalPreferences()
        p.runsCommandOnStartup = true
        p.startupCommand = "top -o cpu"
        p.exitBehavior = .closeIfClean
        p.columns = 100
        p.write(to: d)
        #expect(TerminalPreferences(d) == p)
        d.set(5000, forKey: TerminalPrefKeys.columns)
        d.set(-3, forKey: TerminalPrefKeys.rows)
        d.set("nonsense", forKey: TerminalPrefKeys.exitBehavior)
        let q = TerminalPreferences(d)
        #expect(q.columns == 300 && q.rows == 4 && q.exitBehavior == .keepOpen)
    }

    @Test func aStartupCommandSplitsAtBlanksAndAnEmptyOneFallsBackToTheShell() {
        var p = TerminalPreferences()
        p.runsCommandOnStartup = true
        p.startupCommand = "  top   -o cpu "
        #expect(p.startupArguments(shell: ["/bin/sh"]) == ["top", "-o", "cpu"])
        p.startupCommand = "   "
        #expect(p.startupArguments(shell: ["/bin/sh"]) == ["/bin/sh"])
    }

    @Test func exitBehaviourDecidesFromTheStatus() {
        #expect(!ExitBehavior.keepOpen.closes(status: 0))
        #expect(ExitBehavior.close.closes(status: 256))
        #expect(ExitBehavior.closeIfClean.closes(status: 0) && !ExitBehavior.closeIfClean.closes(status: 256))
    }
}

@MainActor
@Suite struct InspectorModelTests {
    @Test func everyPaneHasRowsAndWhatIsNotBuiltIsMarkedSo() {
        let f = TerminalSession().inspectorFacts()
        for pane in InspectorPane.allCases { #expect(!f.rows(for: pane).isEmpty, "\(pane.title)") }
        #expect(InspectorPane.allCases.map(\.title) == ["Shell", "Processes", "Emulation", "Buffer", "Display", "Color", "Window"])
        #expect(f.rows(for: .processes).contains { $0.kind == .unavailable })
        #expect(f.term == TerminalSession.environment["TERM"])
    }

    @Test func factsFollowTheScreen() {
        let s = TerminalSession(rows: 10, columns: 40)
        s.display(Array("\u{1b}]2;hello\u{7}\u{7}\u{1b}[?2004h".utf8))
        let f = s.inspectorFacts()
        #expect(f.columns == 40 && f.rows == 10 && f.title == "hello" && f.bells == 1 && f.bracketedPaste)
        #expect(f.rows(for: .emulation).contains(InspectorRow("Bracketed paste", "On")))
        #expect(f.rows(for: .window) == [InspectorRow("Columns", "40"), InspectorRow("Rows", "10")])
    }

    @Test func aDecodedExit() {
        var f = InspectorFacts()
        f.exitStatus = 3 << 8
        #expect(f.exitDescription == "exited with status 3")
        f.exitStatus = 9
        #expect(f.exitDescription == "killed by signal 9")
    }

    @Test func aLowerLimitDropsHistoryAtOnce() {
        let s = TerminalSession(rows: 3, columns: 20)
        s.display(Array((0..<20).flatMap { Array("line \($0)\r\n".utf8) }))
        #expect(s.screen.scrollback.count > 10)
        s.scrollbackLimit = 5
        #expect(s.screen.scrollback.count == 5)
        s.scrollbackLimit = 0
        #expect(s.screen.scrollback.isEmpty)
    }
}

@MainActor
@Suite struct InspectorPanelTests {
    @Test func theShellPaneNamesTheShellOfAWindowThatRuns() throws {
        let c = TerminalWindowController()
        try c.startShell(command: ["/bin/sh", "-c", "sleep 0.05"], directory: "/")
        let inspector = TerminalInspector()
        inspector.inspect(c)
        let facts = inspector.facts
        #expect(facts.command.first == "/bin/sh" && facts.directory == "/" && facts.isRunning && facts.processID != nil)
        #expect(inspector.labels.contains { $0.stringValue == "/bin/sh" })
        c.session.close()
    }

    @Test func choosingAPaneThroughTheChainShowsIt() {
        let c = TerminalWindowController()
        let inspector = TerminalInspector()
        inspector.inspect(c)
        inspector.popUp.selectItem(at: InspectorPane.window.rawValue)
        #expect(NSApp.sendAction(Selector("paneChanged:"), to: inspector, from: inspector.popUp))
        #expect(inspector.pane == .window)
        #expect(inspector.fields["columns"]?.stringValue == "80" && inspector.fields["rows"]?.stringValue == "24")
    }

    @Test func theWindowPaneResizesTheWindowInCells() {
        let c = TerminalWindowController()
        let inspector = TerminalInspector()
        inspector.inspect(c)
        inspector.select(.window)
        inspector.fields["columns"]?.stringValue = "100"
        inspector.fields["rows"]?.stringValue = "30"
        #expect(NSApp.sendAction(Selector("applySize:"), to: inspector, from: inspector.fields["columns"]))
        #expect(c.session.screen.cols == 100 && c.session.screen.rows == 30)
        #expect(inspector.fields["columns"]?.stringValue == "100")
    }

    @Test func theBufferPaneSetsAndClearsTheHistory() {
        let c = TerminalWindowController()
        c.session.display(Array((0..<60).flatMap { Array("l\($0)\r\n".utf8) }))
        #expect(c.session.screen.scrollback.count > 20)
        let inspector = TerminalInspector()
        inspector.inspect(c)
        inspector.select(.buffer)
        inspector.fields["scrollback"]?.stringValue = "10"
        #expect(NSApp.sendAction(Selector("applyBuffer:"), to: inspector, from: nil))
        #expect(c.session.screen.scrollbackLimit == 10 && c.session.screen.scrollback.count == 10)
        #expect(NSApp.sendAction(Selector("clearBuffer:"), to: inspector, from: nil))
        #expect(c.session.screen.scrollback.isEmpty)
    }

    @Test func aBadNumberLeavesTheSettingAlone() {
        let c = TerminalWindowController()
        let inspector = TerminalInspector()
        inspector.inspect(c)
        inspector.select(.buffer)
        inspector.fields["scrollback"]?.stringValue = "lots"
        NSApp.sendAction(Selector("applyBuffer:"), to: inspector, from: nil)
        #expect(c.session.screen.scrollbackLimit == 10_000)
    }

    @Test func withNoWindowThePanelSaysSo() {
        let inspector = TerminalInspector()
        #expect(inspector.labels.first?.stringValue == "No Terminal window to inspect.")
    }
}

@MainActor
@Suite struct PreferencesWindowTests {
    @Test func theMenuHasPreferencesAndShowInfoWithTheirKeys() {
        let main = TerminalMenus.makeMainMenu()
        let prefs = main.items[0].submenu!.items.first { $0.title == "Preferences\u{2026}" }
        #expect(prefs?.keyEquivalent == "," && prefs?.action == Selector("showPreferences:"))
        let info = main.items[4].submenu!.items.first { $0.title == "Show Info" }
        #expect(info?.keyEquivalent == "i" && info?.action == Selector("showInfo:"))
    }

    @Test func choosingCommandAndEditingItIsKeptInTheDefaults() {
        let d = defaults()
        let w = TerminalPreferencesController(defaults: d)
        var seen: TerminalPreferences?
        w.onChange = { seen = $0 }
        #expect(w.window?.title == "Terminal Preferences")
        #expect(NSApp.sendAction(Selector("startupChanged:"), to: w, from: w.commandRadio))
        #expect(w.preferences.runsCommandOnStartup && w.commandRadio.state == .on && w.shellRadio.state == .off)
        w.commandField.stringValue = "top"
        #expect(NSApp.sendAction(Selector("commandChanged:"), to: w, from: w.commandField))
        #expect(seen?.startupCommand == "top")
        #expect(TerminalPreferences(d).startupArguments(shell: ["/bin/sh"]) == ["top"])
        NSApp.sendAction(Selector("startupChanged:"), to: w, from: w.shellRadio)
        #expect(!TerminalPreferences(d).runsCommandOnStartup && !w.commandField.isEnabled)
    }

    @Test func exitSizeAndHistoryAreKept() {
        let d = defaults()
        let w = TerminalPreferencesController(defaults: d)
        w.exitPopUp.selectItem(at: ExitBehavior.allCases.firstIndex(of: .close)!)
        NSApp.sendAction(Selector("exitChanged:"), to: w, from: w.exitPopUp)
        w.columnsField.stringValue = "120"
        w.rowsField.stringValue = "1"
        NSApp.sendAction(Selector("sizeChanged:"), to: w, from: w.columnsField)
        w.scrollbackField.stringValue = "500"
        NSApp.sendAction(Selector("scrollbackChanged:"), to: w, from: w.scrollbackField)
        let p = TerminalPreferences(d)
        #expect(p.exitBehavior == .close && p.columns == 120 && p.rows == 4 && p.scrollbackLines == 500)
        #expect(w.rowsField.stringValue == "4", "clamped value shown")
    }

    @Test func aNewShellFollowsThePreferencesAndTheInspectorOpens() {
        let d = defaults()
        var p = TerminalPreferences()
        p.columns = 90; p.rows = 20; p.scrollbackLines = 77; p.exitBehavior = .close
        p.runsCommandOnStartup = true; p.startupCommand = "/bin/sh -c exit"
        p.write(to: d)
        let app = TerminalAppDelegate(defaults: d)
        app.newShell(nil)
        let c = app.controllers[0]
        #expect(c.session.screen.cols == 90 && c.session.screen.rows == 20)
        #expect(c.session.scrollbackLimit == 77 && c.exitBehavior == .close)
        #expect(c.session.command == ["/bin/sh", "-c", "exit"])
        #expect(NSApp.sendAction(Selector("showInfo:"), to: app, from: nil))
        #expect(app.inspector?.inspected === c)
        for _ in 0..<40 where c.session.isRunning { c.session.pump(timeout: 25) }
        #expect(app.controllers.isEmpty, "the window closed with its shell")
    }
}

