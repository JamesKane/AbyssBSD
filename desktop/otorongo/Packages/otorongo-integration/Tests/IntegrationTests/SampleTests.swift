// SPDX-License-Identifier: BSD-2-Clause
//
// The Currency Converter sample (PHASE3 P3.9) under the real WindowServer:
// typing and Return convert (exit criterion 2), ⌘A ⌘C ⌘V work in its
// fields, and a stand-in for the Phase 4 menu bar finds its menus through
// otorongo-menu-v1's address and describes, validates and activates them
// over MenuWire (exit criterion 6).

import Testing
import Foundation
@_spi(Otorongo) import OtoIPC
#if canImport(Glibc)
import Glibc
#endif

extension Sessions {
@Suite(.serialized) struct SampleTests {
    let ox = Session.windowOrigin.x, oy = Session.windowOrigin.y
    /// The rate field's centre: the window's content is 380 × 190 under a
    /// 23-point title bar; the field spans x 210–360 and, top-down, y 28–50.
    var rateField: (x: Int, y: Int) { (ox + 285, oy + 23 + 39) }

    private func session(privileged: Bool = false) throws -> Session? {
        let missing = Binaries.missing.map { [$0] } ?? []
            + (Binaries.currencyConverter == nil ? ["CurrencyConverter (build otorongo-samples)"] : [])
            + (privileged && Binaries.shellWatch == nil ? ["oto-shellwatch"] : [])
        if !missing.isEmpty {
            print("SampleTests skipped: \(missing.joined(separator: "; "))")
            return nil
        }
        return try Session(Binaries.windowServer!, Binaries.currencyConverter!, privileged: privileged)
    }

    /// Once the WindowServer says the app's window is mapped and focused,
    /// click the rate field so it starts editing. (A fixed pause here was
    /// shorter than the app's start-up in the FreeBSD jail, about 0.25 s
    /// to its first frame: the click hit the bare desktop and the keys
    /// went to no surface.)
    private func focusRate(_ s: Session) throws {
        try s.waitForAppWindow()
        try s.pointer(["m \(rateField.x) \(rateField.y)", "p", "r"])
    }

    @Test func typingAndReturnConvert() throws {
        guard let s = try session(privileged: true) else { return }
        try s.watchShell()
        try focusRate(s)
        try s.type("1.5")
        try s.keys([15])             // Tab to the dollars field
        try s.type("10")
        try s.keys([28])             // Return: the default button
        let line = s.line("converted ")
        #expect(line == "converted 15.00", "app said: \(s.appLines)")
    }

    @Test func commandKeysCutCopyAndPasteInTheFields() throws {
        guard let s = try session(privileged: true) else { return }
        try s.watchShell()
        try focusRate(s)
        try s.type("2")
        try s.keys([30], modifiers: 64)      // ⌘A
        try s.keys([46], modifiers: 64)      // ⌘C
        try s.keys([15])                     // Tab to the dollars field
        try s.keys([47], modifiers: 64)      // ⌘V: "2"
        try s.keys([28])                     // Return: 2 × 2
        let line = s.line("converted ")
        #expect(line == "converted 4.00", "app said: \(s.appLines)")
    }

    /// ⌘H, handled in the app, hides it for the WindowServer too: it gives
    /// up the front, the menu bar still lists it, and Show All brings it back.
    @Test func hideLeavesTheFrontAndShowAllBringsItBack() throws {
        guard let s = try session(privileged: true) else { return }
        try s.watchShell()
        try s.waitForAppWindow()
        let focused = try #require(s.watcherLine("focused ", within: 10))
        try s.keys([35], modifiers: 64)      // ⌘H
        let gone = s.watcherLine("focused ", within: 10) { $0.hasPrefix("focused 0") }
        #expect(gone?.hasPrefix("focused 0") == true, "still in front: \(s.watcherLines)")
        s.tellWatcher("list")
        #expect(s.watcherLine("list ", within: 10) == "list 1 1 1", "watcher said: \(s.watcherLines)")
        s.tellWatcher("showall")
        let back = s.watcherLine("focused ", within: 10) { $0 == focused }
        #expect(back == focused, "not back: \(s.watcherLines)")
        // It heard that it is shown: ⌘H, which does nothing while the app
        // takes itself for hidden, hides it again.
        try s.keys([35], modifiers: 64)
        let again = s.watcherLine("focused ", within: 10) { $0.hasPrefix("focused 0") }
        #expect(again?.hasPrefix("focused 0") == true, "not again: \(s.watcherLines)")
    }

    @Test func aStandInMenuBarFindsDescribesValidatesAndActivatesTheMenus() throws {
        guard let s = try session(privileged: true) else { return }
        try s.watchShell()
        #expect(s.watcherLine("bound") != nil, "watcher said: \(s.watcherLines)")
        try focusRate(s)

        // The address arrives with focus, through otorongo-menu-v1.
        let focused = try #require(s.watcherLine("focused ", within: 10), "watcher said: \(s.watcherLines)")
        let address = String(focused.split(separator: " ").last ?? "")
        #expect(address.hasPrefix("menus.") && address.hasSuffix(".\(s.appPID)"), "address \(address)")

        // No bootstrapd here: MenuWire falls back to the session's runtime
        // directory, where the app's service listens.
        setenv("OTO_RUNTIME_DIR", s.dir + "/otorongo", 1)
        defer { unsetenv("OTO_RUNTIME_DIR") }

        let described = try MenuClient.describe(address)
        #expect(described.model.menus.map(\.title) == ["CurrencyConverter", "Edit", "Window"])
        let edit = try #require(described.model.menus.first { $0.title == "Edit" })
        #expect(edit.commands.map(\.title) == ["Cut", "Copy", "Paste", "Select All"])

        // An empty field: nothing to copy, nothing to select.
        var enabled = try MenuClient.validate(address)
        #expect(enabled["copy:"] != .enabled && enabled["selectAll:"] != .enabled, "\(enabled)")

        try s.type("3")
        #expect(Session.wait(0.5) { (try? MenuClient.validate(address))?["selectAll:"] == .enabled })
        enabled = try MenuClient.validate(address)
        #expect(enabled["copy:"] != .enabled, "a caret, no selection: \(enabled)")

        // Select All from the "menu bar", then Copy is enabled.
        #expect(try MenuClient.activate(address, verb: "selectAll:") == .ok(nil))
        #expect(Session.wait(0.5) { (try? MenuClient.validate(address))?["copy:"] == .enabled })

        // Quit from the "menu bar" ends the app.
        _ = try? MenuClient.activate(address, verb: "terminate:")
        #expect(Session.wait(0.8) { s.appExited }, "the app is still running")
    }
}
}
