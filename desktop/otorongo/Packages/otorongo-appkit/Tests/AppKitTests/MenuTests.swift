// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
#if canImport(Glibc)
import Glibc
#endif
@_spi(Otorongo) import CoreGraphics
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

/// A target with actions and its own validation, as a document or
/// controller is in Cocoa.
@Responder
final class MenuTarget: NSObject, NSMenuItemValidation {
    var log: [String] = []
    var canPaste = false
    @IBAction func copy(_ sender: Any?) { log.append("copy") }
    @IBAction func paste(_ sender: Any?) { log.append("paste") }
    @IBAction func newDocument(_ sender: Any?) { log.append("new") }
    @IBAction func showAbout(_ sender: Any?) { log.append("about") }
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        menuItem.action == "paste:" ? canPaste : true
    }
}

@MainActor
func menuEvent(_ chars: String, _ flags: NSEvent.ModifierFlags = [], in w: NSWindow) -> NSEvent {
    NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                     windowNumber: w.windowNumber, context: nil, characters: chars,
                     charactersIgnoringModifiers: chars, isARepeat: false, keyCode: 0)!
}

/// Whether `fd` has something to read within `ms` milliseconds.
func readable(_ fd: Int32, ms: Int32) -> Bool {
    var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
    return poll(&p, 1, ms) == 1
}

@MainActor
func keyChar(_ k: Int) -> String { String(UnicodeScalar(UInt32(k))!) }

/// A main menu like a small app's: the application menu, File and Edit.
@MainActor
func sampleMenu(_ t: MenuTarget) -> NSMenu {
    let main = NSMenu(title: "Main")
    let app = NSMenu(title: "Converter")
    app.addItem(withTitle: "About Converter", action: "showAbout:", keyEquivalent: "").target = t
    app.addItem(NSMenuItem.separator())
    app.addItem(withTitle: "Quit Converter", action: "terminate:", keyEquivalent: "q")
    let file = NSMenu(title: "File")
    file.addItem(withTitle: "New", action: "newDocument:", keyEquivalent: "n").target = t
    let edit = NSMenu(title: "Edit")
    edit.addItem(withTitle: "Copy", action: "copy:", keyEquivalent: "c").target = t
    edit.addItem(withTitle: "Paste", action: "paste:", keyEquivalent: "v").target = t
    edit.addItem(withTitle: "Paste Special", action: "paste:", keyEquivalent: "V").target = t
    edit.addItem(withTitle: "Nowhere", action: "nothingHandles:", keyEquivalent: "")
    for (title, sub) in [("Converter", app), ("File", file), ("Edit", edit)] {
        let i = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        i.submenu = sub
        main.addItem(i)
    }
    return main
}

@MainActor @Suite(.serialized) struct MenuTests {
    @Test func assigningItemsKeepsTheLinksAsAddingAndRemovingDo() {
        let menu = NSMenu(title: "Edit")
        let a = NSMenuItem(title: "a", action: nil, keyEquivalent: "")
        let b = NSMenuItem(title: "b", action: nil, keyEquivalent: "")
        let sub = NSMenu(title: "sub")
        b.submenu = sub
        menu.items = [a, b]
        #expect(a.menu === menu && b.menu === menu && sub.supermenu === menu)
        menu.items = [b, a]
        #expect(menu.index(of: b) == 0 && menu.index(of: a) == 1)
        menu.items = [a]
        #expect(b.menu == nil && sub.supermenu == nil && menu.index(of: b) == -1)
        menu.items.append(b)
        #expect(b.menu === menu && sub.supermenu === menu && menu.numberOfItems == 2)
        menu.items = []
        #expect(a.menu == nil && b.menu == nil && sub.supermenu == nil)
    }

    @Test func itemsValidateThroughTheirTargetAndTheResponderChain() {
        _ = freshApp()
        defer { NSApp.mainMenu = nil }
        let t = MenuTarget()
        let m = sampleMenu(t)
        let edit = m.item(withTitle: "Edit")!.submenu!
        edit.update()
        #expect(edit.item(withTitle: "Copy")!.isEnabled)
        #expect(!edit.item(withTitle: "Paste")!.isEnabled, "validateMenuItem said no")
        #expect(!edit.item(withTitle: "Nowhere")!.isEnabled, "nothing along the chain has the action")
        t.canPaste = true
        edit.update()
        #expect(edit.item(withTitle: "Paste")!.isEnabled)

        // A nil target is found along the chain: the app delegate here.
        let delegate = ActingDelegate()
        NSApp.delegate = delegate
        let menu = NSMenu(title: "File")
        let item = menu.addItem(withTitle: "New", action: "newDocument:", keyEquivalent: "n")
        menu.update()
        #expect(item.isEnabled)
        NSApp.delegate = nil
        menu.update()
        #expect(item.isEnabled, "the shared document controller is last on the chain and has New")
        let nowhere = menu.addItem(withTitle: "Nowhere", action: "frobnicate:", keyEquivalent: "")
        menu.update()
        #expect(!nowhere.isEnabled)

        // Without auto-enabling, an item keeps what it was told.
        menu.autoenablesItems = false
        item.isEnabled = true
        menu.update()
        #expect(item.isEnabled)
    }

    @Test func keyEquivalentsMatchAsJaguarDid() {
        _ = freshApp()
        defer { NSApp.mainMenu = nil }
        let t = MenuTarget()
        t.canPaste = true
        NSApp.mainMenu = sampleMenu(t)
        let w = window()
        w.makeKeyAndOrderFront(nil)

        NSApp.sendEvent(menuEvent("n", .command, in: w))
        #expect(t.log == ["new"])
        // Caps Lock changes nothing.
        NSApp.sendEvent(menuEvent("c", [.command, .capsLock], in: w))
        #expect(t.log == ["new", "copy"])
        // ⌘V is Paste; ⇧⌘V (uppercase "V" in the menu) is Paste Special,
        // whether the event says Shift or types an uppercase V.
        NSApp.sendEvent(menuEvent("v", .command, in: w))
        NSApp.sendEvent(menuEvent("v", [.command, .shift], in: w))
        NSApp.sendEvent(menuEvent("V", .command, in: w))
        #expect(t.log == ["new", "copy", "paste", "paste", "paste"])
        let special = NSApp.mainMenu!.item(withTitle: "Edit")!.submenu!.item(withTitle: "Paste Special")!
        #expect(NSMenuItem.KeyPress(item: special)?.modifiers == [.command, .shift])
        // An extra modifier is a different key.
        NSApp.sendEvent(menuEvent("n", [.command, .option], in: w))
        #expect(t.log.count == 5)
        // A disabled item's equivalent does nothing.
        t.canPaste = false
        NSApp.sendEvent(menuEvent("v", .command, in: w))
        #expect(t.log.count == 5)
    }

    @Test func theKeyWindowGetsKeyEquivalentsBeforeTheMainMenu() {
        _ = freshApp()
        defer { NSApp.mainMenu = nil }
        let t = MenuTarget()
        NSApp.mainMenu = sampleMenu(t)
        let w = window()
        let p = Probe("p", NSRect(x: 0, y: 0, width: 50, height: 50))
        p.equivalent = "n"
        w.contentView!.addSubview(p)
        w.makeKeyAndOrderFront(nil)
        NSApp.sendEvent(menuEvent("n", .command, in: w))
        #expect(p.log == ["equivalent p"] && t.log.isEmpty)
    }

    @Test func aContextMenuTracksRowsSubmenusAndKeys() {
        _ = freshApp()
        defer { NSApp.mainMenu = nil }
        OffscreenMenuSurface.opened = []
        let t = MenuTarget()
        let menu = NSMenu(title: "Context")
        menu.addItem(withTitle: "Copy", action: "copy:", keyEquivalent: "c").target = t
        menu.addItem(NSMenuItem.separator())
        menu.addItem(withTitle: "Paste", action: "paste:", keyEquivalent: "v").target = t   // disabled
        let more = NSMenu(title: "More")
        more.addItem(withTitle: "New", action: "newDocument:", keyEquivalent: "").target = t
        let sub = menu.addItem(withTitle: "More", action: nil, keyEquivalent: "")
        sub.submenu = more
        let w = window()
        w.makeKeyAndOrderFront(nil)

        let tracker = try! #require(MenuTracking.begin(menu, in: w, anchor: NSRect(x: 10, y: 10, width: 0, height: 0),
                                                       checked: nil))
        #expect(OffscreenMenuSurface.opened.count == 1)
        // Rows: 4 px, then Copy 19, separator 12, Paste 19, More 19, 4 px.
        #expect(Int(tracker.size.height) == 4 + 19 + 12 + 19 + 19 + 4, "\(tracker.size.height)")
        // Down skips the separator and the disabled Paste.
        tracker.key(NSDownArrowFunctionKey)
        #expect(tracker.highlighted == 0)
        tracker.key(NSDownArrowFunctionKey)
        #expect(tracker.highlighted == 3)
        // → opens the submenu and takes the keys there.
        tracker.key(NSRightArrowFunctionKey)
        #expect(tracker.child != nil && tracker.keyMenu === tracker.child)
        #expect(OffscreenMenuSurface.opened.count == 2)
        // ← closes it again.
        tracker.key(NSLeftArrowFunctionKey)
        #expect(tracker.child == nil && OffscreenMenuSurface.opened[1].isClosed)
        // Hovering the submenu row opens it; the pointer over a separator
        // highlights nothing; release over Copy chooses it and ends.
        tracker.pointerMoved(x: 20, y: 4 + 19 + 12 + 19 + 5)
        #expect(tracker.child != nil)
        tracker.pointerMoved(x: 20, y: 4 + 19 + 5)
        #expect(tracker.highlighted == nil && tracker.child == nil)
        tracker.pointerMoved(x: 20, y: 10)
        tracker.pointerButton(pressed: false)
        #expect(t.log == ["copy"])
        #expect(!tracker.isOpen && OffscreenMenuSurface.opened[0].isClosed && MenuTracking.current == nil)
    }

    @Test func escapeFromASubmenuEndsTheWholeMenu() {
        _ = freshApp()
        let t = MenuTarget()
        let more = NSMenu(title: "More")
        more.addItem(withTitle: "New", action: "newDocument:", keyEquivalent: "").target = t
        let menu = NSMenu(title: "Context")
        menu.addItem(withTitle: "More", action: nil, keyEquivalent: "").submenu = more
        let w = window()
        var ended = false
        let tracker = try! #require(MenuTracking.begin(menu, in: w, anchor: .zero, checked: nil) { item in
            ended = item == nil
        })
        tracker.key(NSDownArrowFunctionKey)
        tracker.key(NSCarriageReturnCharacter)
        #expect(tracker.keyMenu === tracker.child)
        // Keys sent to the app while a menu is open are the menu's.
        NSApp.sendEvent(menuEvent(keyChar(0x1B), in: w))
        #expect(ended && !tracker.isOpen && t.log.isEmpty)
    }

    @Test func theMenuDrawsMeasuredRows() throws {
        _ = freshApp()
        OffscreenMenuSurface.opened = []
        let menu = NSMenu(title: "Context")
        menu.autoenablesItems = false
        menu.addItem(withTitle: "Copy", action: nil, keyEquivalent: "c")
        menu.addItem(withTitle: "Paste", action: nil, keyEquivalent: "v")
        let w = window()
        let tracker = try #require(MenuTracking.begin(menu, in: w, anchor: .zero, checked: nil))
        tracker.key(NSDownArrowFunctionKey)
        let image = try #require(OffscreenMenuSurface.opened.last?.image)
        // OTO_MENU_PNG=<file> keeps the render, to look at.
        if let out = ProcessInfo.processInfo.environment["OTO_MENU_PNG"], let png = image.pngData() {
            FileManager.default.createFile(atPath: out, contents: png)
        }
        #expect(image.height == 4 + 19 + 19 + 4)
        // Row 1 of the highlighted item is the selection blue (#346cbe),
        // row 1 of the paper below is the pinstripe's white or grey.
        let blue = image.pixel(x: 2, y: 4 + 1)
        #expect(blue.b > 0xA0 && blue.r < 0x60)
        let paper = image.pixel(x: 2, y: 4 + 19 + 1)
        #expect(paper.r > 0xE0 && paper.g > 0xE0)
        tracker.clickedOutside()
        #expect(!tracker.isOpen)
    }

    @Test func aPopUpListSelectsWhatIsChosenAndAPullDownKeepsItsTitle() throws {
        _ = freshApp()
        OffscreenMenuSurface.opened = []
        let w = window()
        let popUp = PopUpMenuModel()
        popUp.addItems(withTitles: ["Dollars", "Euros", "Yen"])
        #expect(popUp.indexOfSelectedItem == 0 && popUp.displayedTitle == "Dollars")
        let tracker = try #require(popUp.beginTracking(in: w, buttonFrame: NSRect(x: 20, y: 20, width: 120, height: 22)))
        #expect(tracker.checked === popUp.item(at: 0))
        // Down from the checked item, then Return.
        tracker.key(NSDownArrowFunctionKey)
        tracker.key(NSCarriageReturnCharacter)
        #expect(popUp.titleOfSelectedItem == "Euros" && popUp.indexOfSelectedItem == 1)

        let pull = PopUpMenuModel(pullsDown: true)
        pull.addItems(withTitles: ["Actions", "Open", "Print"])
        #expect(pull.indexOfSelectedItem == -1 && pull.displayedTitle == "Actions")
        var chosen: String?
        let t2 = try #require(pull.beginTracking(in: w, buttonFrame: .zero) { chosen = $0?.title })
        #expect(t2.menu.numberOfItems == 2, "the title item is hidden")
        t2.key(NSDownArrowFunctionKey)
        t2.key(NSCarriageReturnCharacter)
        #expect(chosen == "Open" && pull.displayedTitle == "Actions" && pull.indexOfSelectedItem == -1)

        popUp.removeItem(at: 0)
        #expect(popUp.titleOfSelectedItem == "Euros")
    }

    @Test func aModalContextMenuReturnsWhenChosen() {
        _ = freshApp()
        let t = MenuTarget()
        let menu = NSMenu(title: "Context")
        menu.addItem(withTitle: "Copy", action: "copy:", keyEquivalent: "").target = t
        let w = window()
        w.makeKeyAndOrderFront(nil)
        let v = w.contentView!
        _onNextLoopTurn {
            MenuTracking.current?.key(NSDownArrowFunctionKey)
            MenuTracking.current?.key(NSCarriageReturnCharacter)
        }
        let down = mouse(.rightMouseDown, NSPoint(x: 30, y: 30), in: w)
        NSMenu.popUpContextMenu(menu, with: down, for: v)
        #expect(t.log == ["copy"])
    }

    @Test func theKeyTextIsJaguars() {
        let i = NSMenuItem(title: "Paste Special", action: nil, keyEquivalent: "V")
        i.keyEquivalentModifierMask = [.command, .option]
        #expect(MenuTracker.keyText(i) == "\u{2325}\u{21E7}\u{2318}V")
        let q = NSMenuItem(title: "Quit", action: nil, keyEquivalent: "q")
        #expect(MenuTracker.keyText(q) == "\u{2318}Q")
    }
}

/// The main menu over MenuWire, end to end: a stand-in for the Phase 4 menu
/// bar asks from another thread while the app's run loop serves it.
@MainActor @Suite(.serialized) struct MenuWireExportTests {
    /// Run `body` off the main thread while the run loop turns, until done.
    func asBar<T: Sendable>(_ body: @escaping @Sendable () -> T) -> T {
        nonisolated(unsafe) var result: T?
        let done = DispatchSemaphore(value: 0)
        DispatchQueue.global().async { result = body(); done.signal() }
        let deadline = Date().addingTimeInterval(2)
        while done.wait(timeout: .now()) == .timedOut, Date() < deadline {
            _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.005))
            // The service's source is on the main queue; give it a turn.
            pumpMainQueue()
        }
        return result!
    }

    func pumpMainQueue() {
        let mark = DispatchSemaphore(value: 0)
        DispatchQueue.main.async { mark.signal() }
        _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.001))
        _ = mark.wait(timeout: .now())
    }

    @Test func theMainMenuIsDescribedValidatedActivatedAndPushed() throws {
        // A private runtime directory: the host may set no XDG_RUNTIME_DIR
        // (FreeBSD's jail doesn't), and services fall back to it.
        var template = Array("\(scratchBase)/oto-mw-XXXXXX".utf8CString)
        let dir = try #require(template.withUnsafeMutableBufferPointer { mkdtemp($0.baseAddress!) }.map { String(cString: $0) })
        setenv("OTO_RUNTIME_DIR", dir, 1)
        defer { unsetenv("OTO_RUNTIME_DIR"); try? FileManager.default.removeItem(atPath: dir) }
        _ = freshApp()
        withdrawMenus()     // other suites published elsewhere
        defer { withdrawMenus() }
        let t = MenuTarget()
        NSApp.mainMenu = sampleMenu(t)
        let name = try #require(NSApp._menuAddress)
        #expect(name.hasPrefix("menus.") && name.hasSuffix(".\(getpid())"))

        // A window made now, and one made before, both carry the address.
        let w = window()
        let backend = try #require(w._backend as? OffscreenWindowBackend)
        #expect(backend.menuAddress == name)

        // The model: the three menus, verbs from the actions.
        let export = try #require(NSApp._menuExport)
        let model = export.currentModel()
        #expect(model.menus.map(\.title) == ["Converter", "File", "Edit"])
        let verbs = model.commands.map(\.verb)
        #expect(verbs.contains("newDocument:") && verbs.contains("paste:") && verbs.contains("paste:#2"))
        #expect(model.command("newDocument:")?.key == KeyEquivalent.cmd("n"))
        #expect(model.command("paste:#2")?.key == KeyEquivalent.cmd("v", .shift))

        // Validation and activation through the real socket.
        let validity = asBar { try? MenuClient.validate(name) }
        #expect(validity?["copy:"] == .enabled)
        if case .disabled = validity?["paste:"] {} else { Issue.record("paste should be disabled: \(String(describing: validity?["paste:"]))") }
        let result = asBar { try? MenuClient.activate(name, verb: "newDocument:") }
        #expect(result == .ok(nil))
        #expect(t.log == ["new"])
        let refused = asBar { try? MenuClient.activate(name, verb: "paste:") }
        if case .refused = refused {} else { Issue.record("a disabled command must be refused") }

        // A subscriber hears one `changed` for several edits in one turn.
        let fd: Int32 = asBar {
            guard let s = try? MenuClient.subscribe(name) else { return -1 }
            return s.release()
        }
        #expect(fd >= 0)
        defer { close(fd) }
        let edit = NSApp.mainMenu!.item(withTitle: "Edit")!.submenu!
        edit.item(withTitle: "Copy")!.title = "Copy Value"
        edit.addItem(withTitle: "Clear", action: "copy:", keyEquivalent: "")
        for _ in 0..<5 { _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.002)) }
        var changes = 0
        while readable(fd, ms: 20), let m = try? IPC.receive(on: fd), m.string("method") == "changed" { changes += 1 }
        #expect(changes == 1)
        let described = asBar { try? MenuClient.describe(name) }
        #expect(described?.model.command("copy:")?.title == "Copy Value")
    }
}

@MainActor @Suite(.serialized) struct MenuBarSupportTests {
    /// "Plain", "More ▸" (one item), "Last".
    private func menu() -> NSMenu {
        let m = NSMenu(title: "Bar")
        m.autoenablesItems = false
        m.addItem(withTitle: "Plain", action: nil, keyEquivalent: "")
        let more = m.addItem(withTitle: "More", action: nil, keyEquivalent: "")
        let sub = NSMenu(title: "More")
        sub.autoenablesItems = false
        sub.addItem(withTitle: "Deep", action: nil, keyEquivalent: "")
        more.submenu = sub
        m.addItem(withTitle: "Last", action: nil, keyEquivalent: "")
        return m
    }

    private func open(_ m: NSMenu) throws -> MenuTracker {
        _ = freshApp()
        let w = window()
        w.orderFront(nil)
        return try #require(MenuTracking.begin(m, in: w, anchor: .zero, checked: nil))
    }

    @Test func anArrowWithNowhereToGoIsHandedOn() throws {
        let t = try open(menu())
        defer { t.clickedOutside() }
        var walked: [Int] = []
        #expect(!t.key(NSRightArrowFunctionKey), "nobody to hand it to")
        t.onSideways = { walked.append($0) }
        #expect(t.key(NSLeftArrowFunctionKey) && t.key(NSRightArrowFunctionKey))
        #expect(walked == [-1, 1])
        // On a submenu's row → opens it, and ← there only closes it.
        _ = t.key(NSDownArrowFunctionKey)
        _ = t.key(NSDownArrowFunctionKey)
        #expect(t.key(NSRightArrowFunctionKey) && t.child != nil)
        #expect(t.keyMenu.key(NSRightArrowFunctionKey) && t.child != nil)
        #expect(t.keyMenu.key(NSLeftArrowFunctionKey) && t.child == nil)
        #expect(walked == [-1, 1], "neither went further")
        // A disabled submenu row opens nothing, so → moves on.
        t.menu.items[1].isEnabled = false
        t.itemsChanged()
        #expect(t.key(NSRightArrowFunctionKey) && walked == [-1, 1, 1])
    }

    @Test func aChangeWhileOpenRedrawsAndLetsGoOfADisabledRow() throws {
        let m = menu()
        let t = try open(m)
        defer { t.clickedOutside() }
        _ = t.key(NSDownArrowFunctionKey)
        #expect(t.highlighted == 0)
        let surface = try #require(OffscreenMenuSurface.opened.last)
        func row() -> [UInt8] {
            let image = surface.image!
            return (0..<Int(surface.size.width)).flatMap { x -> [UInt8] in
                let p = image.pixel(x: x, y: 4 + 9)
                return [p.r, p.g, p.b]
            }
        }
        let lit = row()
        m.items[0].isEnabled = false
        t.itemsChanged()
        #expect(t.highlighted == nil && row() != lit)
    }

    @Test func aMixedItemShowsAMarkThatIsNotTheCheck() throws {
        let m = menu()
        let t = try open(m)
        defer { t.clickedOutside() }
        let surface = try #require(OffscreenMenuSurface.opened.last)
        /// The pixels of the mark's column in the first row.
        func marks() -> [UInt8] {
            let image = surface.image!
            return (4..<23).flatMap { y in (6..<18).map { x in image.pixel(x: x, y: y).r } }
        }
        let none = marks()
        m.items[0].state = .mixed
        t.itemsChanged()
        let mixed = marks()
        m.items[0].state = .on
        t.itemsChanged()
        #expect(mixed != none && marks() != none && marks() != mixed)
    }
}
