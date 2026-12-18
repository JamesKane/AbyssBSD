// SPDX-License-Identifier: BSD-2-Clause
//
// What the main menu's export promises a menu bar (PHASE4 S1.4): a verb stays
// on its item, validation asks each item once, and the marks travel. Asked of
// the export directly, with no socket.

import Testing
import Foundation
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

/// Records who was asked and who was told.
@Responder
final class WindowList: NSObject, NSMenuItemValidation {
    var chosen: [String] = []
    var asked = 0
    /// Cocoa's usual place for a checkmark: validation sets it.
    var checked: String?
    @IBAction func bringForward(_ sender: Any?) { chosen.append((sender as? NSMenuItem)?.title ?? "?") }
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        asked += 1
        if let checked {
            menuItem.state = menuItem.title == checked ? .on : .off
            menuItem.title = String(menuItem.title)
        }
        return true
    }
}

/// A toolbar whose one item can be used until a menu command runs.
@Responder
@MainActor
private class Gate: NSObject, NSToolbarDelegate, NSToolbarItemValidation {
    var open = true
    let item = NSToolbarItem(itemIdentifier: NSToolbarItem.Identifier("go"))
    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [item.itemIdentifier] }
    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        item.target = self
        item.action = "go:"
        return item
    }
    func validateToolbarItem(_ item: NSToolbarItem) -> Bool { open }
    @IBAction func go(_ sender: Any?) {}
    @IBAction func shut(_ sender: Any?) { open = false }
}

/// A Window menu listing `titles`, every item with the same action.
@MainActor
private func windowMenu(_ list: WindowList, _ titles: [String]) -> NSMenu {
    let main = NSMenu(title: "Main")
    let menu = NSMenu(title: "Window")
    for t in titles { menu.addItem(withTitle: t, action: "bringForward:", keyEquivalent: "").target = list }
    let top = NSMenuItem(title: "Window", action: nil, keyEquivalent: "")
    top.submenu = menu
    main.addItem(top)
    return main
}

/// A fresh app showing `menu`, published in a runtime directory of its own.
@MainActor
private func exporting(_ menu: NSMenu, _ body: (MenuExport, NSMenu) throws -> Void) throws {
    var template = Array("\(scratchBase)/oto-mx-XXXXXX".utf8CString)
    let dir = try #require(template.withUnsafeMutableBufferPointer { mkdtemp($0.baseAddress!) }.map { String(cString: $0) })
    setenv("OTO_RUNTIME_DIR", dir, 1)
    defer { unsetenv("OTO_RUNTIME_DIR"); try? FileManager.default.removeItem(atPath: dir) }
    _ = freshApp()
    withdrawMenus()
    NSApp.mainMenu = menu
    defer { withdrawMenus() }
    try body(try #require(NSApp._menuExport), try #require(menu.items.first?.submenu))
}

@MainActor
private func verb(_ title: String, _ export: MenuExport) -> String? {
    export.currentModel().commands.first { $0.title == title }?.verb
}

/// Describe or validate, and choose, as the service does for a client.
@MainActor
private func perform(_ verb: String, _ export: MenuExport) -> CommandResult {
    guard let command = export.currentModel().command(verb) else { return .refused("no verb \(verb)") }
    let result = export.menuPerform(command, arguments: [:])
    // The action is done on a turn of the loop: a marker queued after it
    // says when, not a guess at how long.
    var done = false
    _onNextLoopTurn { done = true }
    let deadline = Date(timeIntervalSinceNow: 0.5)
    while !done, Date() < deadline { _ = RunLoop.current.run(mode: .default, before: Date(timeIntervalSinceNow: 0.002)) }
    return result
}

@MainActor @Suite(.serialized) struct MenuExportVerbTests {
    /// The bar is another program: no event of ours follows its command.
    @Test func aCommandFromTheBarValidatesTheToolbars() throws {
        let gate = Gate()
        let main = windowMenu(WindowList(), [])
        let shut = main.items[0].submenu!.addItem(withTitle: "Shut", action: "shut:", keyEquivalent: "")
        shut.target = gate
        try exporting(main) { export, _ in
            let w = window()
            let bar = NSToolbar(identifier: "gated")
            bar.delegate = gate
            w.toolbar = bar
            w.makeKeyAndOrderFront(nil)
            defer { w.close() }
            #expect(gate.item.isEnabled)
            _ = perform(try #require(verb("Shut", export)), export)
            #expect(!gate.item.isEnabled)
        }
    }

    @Test func aVerbStaysOnItsItemWhenTheMenuChanges() throws {
        let list = WindowList()
        try exporting(windowMenu(list, ["Alpha", "Beta", "Gamma"])) { export, menu in
            // The bar describes, then the first window closes.
            let alpha = try #require(verb("Alpha", export)), beta = try #require(verb("Beta", export))
            menu.removeItem(at: 0)
            _ = perform(beta, export)
            #expect(list.chosen == ["Beta"], "chose \(list.chosen)")
            #expect(verb("Beta", export) == beta)
            // The verb of a window that has gone chooses nothing.
            if case .ok = perform(alpha, export) { Issue.record("a dead verb ran \(list.chosen)") }
            #expect(list.chosen == ["Beta"], "chose \(list.chosen)")
            // Nor does a new window inherit it.
            menu.insertItem(withTitle: "Delta", action: "bringForward:", keyEquivalent: "", at: 0).target = list
            #expect(verb("Delta", export) != alpha)
            #expect(verb("Beta", export) == beta)
        }
    }

    /// An application that builds a menu afresh each time keeps the verb of an
    /// action only one item has, so that a script's `selectAll:` goes on
    /// meaning Select All.
    @Test func aRebuiltMenuKeepsTheVerbsOfActionsOfItsOwn() throws {
        let list = WindowList()
        let main = windowMenu(list, [])
        func build(_ menu: NSMenu) {
            menu.removeAllItems()
            for (title, action) in [("Copy", "copy:"), ("Select All", "selectAll:"),
                                    ("Alpha", "bringForward:"), ("Beta", "bringForward:")] as [(String, Selector)] {
                menu.addItem(withTitle: title, action: action, keyEquivalent: "").target = list
            }
        }
        build(main.items[0].submenu!)
        try exporting(main) { export, menu in
            let before = export.currentModel().commands.map(\.verb)
            build(menu)
            let after = export.currentModel().commands.map(\.verb)
            #expect(after.prefix(2) == ["copy:", "selectAll:"])
            #expect(Set(after.suffix(2)).isDisjoint(with: before), "a shared action passes nothing on: \(after)")
        }
    }

    /// An item that stands for an object cannot be compared with another.
    @Test func anItemStandingForAnObjectTakesNoOldVerb() throws {
        let list = WindowList()
        try exporting(windowMenu(list, ["Alpha"])) { export, menu in
            let old = try #require(verb("Alpha", export))
            menu.removeAllItems()
            let a = menu.addItem(withTitle: "Alpha", action: "bringForward:", keyEquivalent: "")
            a.target = list
            a.representedObject = "/another/Alpha"
            let fresh = try #require(verb("Alpha", export))
            #expect(fresh != old)
        }
    }

    /// Two windows with one name, one of which closes as a third opens.
    @Test func aNewcomerThatLooksAlikeDoesNotTakeARetiredVerb() throws {
        let list = WindowList()
        try exporting(windowMenu(list, ["Untitled", "Untitled"])) { export, menu in
            let first = export.currentModel().commands[0].verb
            menu.removeItem(at: 0)
            menu.addItem(withTitle: "Untitled", action: "bringForward:", keyEquivalent: "").target = list
            #expect(!export.currentModel().commands.map(\.verb).contains(first))
            if case .ok = perform(first, export) { Issue.record("a retired verb chose a new item") }
        }
    }

    @Test func anItemThatTogglesBetweenTwoActionsHasTwoVerbs() throws {
        try exporting(windowMenu(WindowList(), ["Alpha"])) { export, menu in
            var seen: Set<String> = []
            for round in 0..<6 {
                menu.items[0].action = round % 2 == 0 ? "showToolbar:" : "hideToolbar:"
                seen.formUnion(export.currentModel().commands.map(\.verb))
            }
            #expect(seen == ["showToolbar:", "hideToolbar:"], "\(seen.sorted())")
        }
    }

    @Test func anItemWhoseActionChangesGetsANewVerb() throws {
        let list = WindowList()
        try exporting(windowMenu(list, ["Alpha"])) { export, menu in
            let old = try #require(verb("Alpha", export))
            menu.items[0].action = "performClose:"
            #expect(verb("Alpha", export) != old)
        }
    }
}

@MainActor @Suite(.serialized) struct MenuExportValidationTests {
    @Test func validatingAsksEachItemOnce() throws {
        let list = WindowList()
        try exporting(windowMenu(list, (1...6).map { "Window \($0)" })) { export, _ in
            let commands = export.currentModel().commands
            list.asked = 0
            for c in commands { #expect(export.menuValidate(c) == .enabled) }
            #expect(list.asked == 6, "validateMenuItem ran \(list.asked) times for 6 commands")
        }
    }

    @Test func checkedAndMixedItemsAreExported() throws {
        let list = WindowList()
        try exporting(windowMenu(list, ["Alpha", "Beta", "Gamma"])) { export, menu in
            menu.items[1].state = .on
            menu.items[2].state = .mixed
            #expect(export.currentModel().commands.map(\.state) == [.off, .on, .mixed])
        }
    }

    /// A validator that sets what is already set changes nothing, or a bar
    /// that validates on every `changed` would never stop.
    @Test func settingWhatIsAlreadySetIsNotAChange() throws {
        let list = WindowList()
        try exporting(windowMenu(list, ["Alpha", "Beta"])) { export, _ in
            list.checked = "Beta"
            for c in export.currentModel().commands { _ = export.menuValidate(c) }
            for _ in 0..<5 { _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.002)) }
            #expect(!export.changePending, "the premise: the first round is over")
            for c in export.currentModel().commands { _ = export.menuValidate(c) }
            #expect(!export.changePending, "a second validation announced a change")
        }
    }
}

/// The export serves from the application's run loop, and never waits there.
@MainActor @Suite(.serialized) struct MenuExportServingTests {
    /// Turn the run loop until `done`, for half a second at most.
    private func turn(until done: () -> Bool) {
        let deadline = Date().addingTimeInterval(0.5)
        while !done(), Date() < deadline {
            _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.002))
        }
    }

    /// A client that has connected and not yet asked: the application goes on,
    /// and answers when the request comes. (Under `bootstrapd` every client
    /// is in this state for a moment.)
    @Test func aRequestThatComesLateIsAnswered() throws {
        try exporting(windowMenu(WindowList(), ["Alpha"])) { export, _ in
            let name = try #require(export.address)
            let client = try Bootstrap.lookUp(name)
            Bootstrap.applyTimeouts(client.raw, seconds: 0.2)
            let start = Date()
            for _ in 0..<10 { _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.002)) }
            #expect(Date().timeIntervalSince(start) < 0.3, "the loop was held")
            var request = Msg(); request.set("method", "describe")
            try IPC.send(request, on: client.raw)
            turn { readable(client.raw, ms: 0) }
            #expect(readable(client.raw, ms: 0), "no reply")
            let reply = try IPC.receive(on: client.raw)
            #expect(try MenuWire.decodeDescribe(reply).model.commands.map(\.title) == ["Alpha"])
        }
    }

    /// What validation sets is in the reply that validated.
    @Test func describeShowsTheMarksValidationSet() throws {
        let list = WindowList()
        try exporting(windowMenu(list, ["Alpha", "Beta"])) { export, _ in
            list.checked = "Beta"
            let client = try Bootstrap.lookUp(try #require(export.address))
            var request = Msg(); request.set("method", "describe")
            try IPC.send(request, on: client.raw)
            turn { readable(client.raw, ms: 0) }
            #expect(readable(client.raw, ms: 0), "no reply")
            let d = try MenuWire.decodeDescribe(IPC.receive(on: client.raw))
            #expect(d.model.commands.map(\.state) == [.off, .on])
        }
    }
}

/// The calls a menu bar makes, which do not wait, against a real export on
/// this same run loop: a call that blocked would never be answered.
@MainActor @Suite(.serialized) struct MenuBarCallTests {
    private func turn(until done: () -> Bool) {
        let deadline = Date().addingTimeInterval(0.5)
        while !done(), Date() < deadline {
            _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.002))
        }
    }

    private func answer<T: Sendable>(_ pending: PendingReply<T>) throws -> T {
        turn { readable(pending.fd, ms: 0) }
        return try #require(pending.result(), "no reply").get()
    }

    @Test func theBarDescribesValidatesSubscribesAndChooses() throws {
        let list = WindowList()
        try exporting(windowMenu(list, ["Alpha", "Beta"])) { export, menu in
            let name = try #require(export.address)
            let d = try answer(MenuClient.beginDescribe(name, timeout: 0.5))
            #expect(d.model.commands.map(\.title) == ["Alpha", "Beta"])
            let subscription = try answer(MenuClient.beginSubscribe(name, timeout: 0.5))
            list.checked = "Alpha"
            let v = try answer(MenuClient.beginValidate(name, timeout: 0.5))
            #expect(v.states[d.model.commands[0].verb] == .on)
            // The mark that validating set is news; so is a new item.
            menu.addItem(withTitle: "Gamma", action: "bringForward:", keyEquivalent: "").target = list
            turn { readable(subscription.fd, ms: 0) }
            #expect(readable(subscription.fd, ms: 0), "no `changed` arrived")
            #expect(try IPC.receive(on: subscription.fd).string("method") == "changed")
            #expect(try answer(MenuClient.beginActivate(name, verb: d.model.commands[1].verb, timeout: 0.5)) == .ok(nil))
            // Answered at once; the action runs on a turn of the loop.
            turn { list.chosen == ["Beta"] }
            #expect(list.chosen == ["Beta"])
        }
    }
}

@MainActor @Suite(.serialized) struct MenuExportModalTests {
    /// An action that runs a dialog is not run inside the service's block of
    /// the main queue: the request is answered, then it runs.
    @Test func anAlertFromTheBarRunsOnALoopTurnAndTheBarWaitsWhileItRuns() throws {
        let alert = NSAlert()
        alert.messageText = "Sure?"
        let list = WindowList()
        let menu = windowMenu(list, ["Ask"])
        let item = menu.items[0].submenu!.items[0]
        var response: NSApplication.ModalResponse?
        let asker = Asker {
            _onNextLoopTurn {
                #expect(NSApp.modalWindow === alert.window)
                // While it runs, the bar's commands are off and refused.
                let model = NSApp._menuExport!.currentModel()
                if let command = model.commands.first {
                    #expect(NSApp._menuExport!.menuValidate(command) != .enabled)
                    if case .ok = NSApp._menuExport!.menuPerform(command, arguments: [:]) { Issue.record("ran behind a dialog") }
                }
                alert.buttons[0].performClick(nil)
            }
            response = alert.runModal()
        }
        item.target = asker
        item.action = Selector("ask:")
        try exporting(menu) { export, _ in
            let command = try #require(export.currentModel().commands.first { $0.title == "Ask" })
            let result = export.menuPerform(command, arguments: [:])
            guard case .ok = result else { Issue.record("\(result)"); return }
            #expect(response == nil, "answered before the dialog ran")
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.005))
            #expect(response == .alertFirstButtonReturn)
        }
    }
}

@Responder
private final class Asker: NSObject {
    let body: () -> Void
    init(_ body: @escaping () -> Void) { self.body = body }
    @IBAction func ask(_ sender: Any?) { body() }
}
