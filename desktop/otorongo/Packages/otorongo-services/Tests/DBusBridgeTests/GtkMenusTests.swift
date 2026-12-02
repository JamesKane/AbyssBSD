// SPDX-License-Identifier: BSD-2-Clause
//
// GTK menus through the bridge (PHASE4 S6.2): the translation alone, then a
// fake GTK application exporting org.gtk.Menus and org.gtk.Actions over real
// D-Bus bytes, read into a MenuService's model and driven back.

import Testing
import DBusWire
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

struct GtkTranslationTests {
    @Test func labelsLoseTheirMnemonics() {
        #expect(GtkMenus.title(ascii("_File")) == "File")
        #expect(GtkMenus.title(ascii("Save _As…")) == "Save As…")
        #expect(GtkMenus.title(ascii("snake__case")) == "snake_case")
        #expect(GtkMenus.title(ascii("_")) == "")
        let long = GtkMenus.title(ascii("a" + String(repeating: "é", count: 300)))
        #expect(long.utf8.count == GtkMenus.maxLabelBytes - 1, "cut short, where a character starts")
        #expect(!long.contains("\u{FFFD}"))
    }

    @Test func acceleratorsAreReadAsBytes() {
        #expect(GtkMenus.accel(ascii("<Primary>q")) == .cmd("q"))
        #expect(GtkMenus.accel(ascii("<Primary><Shift>n")) == .cmd("n", .shift))
        #expect(GtkMenus.accel(ascii("<Control>plus")) == KeyEquivalent(.character("+"), .control))
        #expect(GtkMenus.accel(ascii("<Alt>Left")) == KeyEquivalent(.left, .option))
        #expect(GtkMenus.accel(ascii("<Hyper>q")) == nil)
        #expect(GtkMenus.accel(ascii("<Primary")) == nil)
        #expect(GtkMenus.accel(ascii("<Primary>F13")) == nil)
    }

    private func items(_ list: [[String: DBusValue]]) -> [GMenuItem] {
        GtkMenus.items(FakeGtk.encode(list)) ?? []
    }

    @Test func sectionsAreSeparatedAndSubmenusNest() {
        let root = MenuRef(group: 0, menu: 0)
        let tree: [MenuRef: [GMenuItem]] = [
            root: items([FakeGtk.item("_File", submenu: (1, 0))]),
            MenuRef(group: 1, menu: 0): items([FakeGtk.item("", section: (1, 1)), FakeGtk.item("", section: (1, 2)),
                                               FakeGtk.item("Recent", submenu: (2, 0))]),
            MenuRef(group: 1, menu: 1): items([FakeGtk.item("_New", action: "win.new", accel: "<Primary>n")]),
            MenuRef(group: 1, menu: 2): items([FakeGtk.item("_Quit", action: "app.quit")]),
            MenuRef(group: 2, menu: 0): items([FakeGtk.item("a.txt", action: "app.open", target: .string(ascii("/a.txt")))]),
        ]
        let built = GtkMenus.build(appName: "Editor", menubar: tree, appMenu: [:], actions: [:])
        #expect(built.model.menus.map(\.title) == ["Editor", "File"])
        let file = built.model.menus[1].items
        #expect(file.count == 5)
        #expect(file[1] == .separator && file[3] == .separator)
        if case .command(let new) = file[0] { #expect(new.title == "New" && new.key == .cmd("n")) }
        if case .submenu(let recent) = file[4] {
            #expect(recent.commands.map(\.verb) == ["app.open::/a.txt"])
        } else { Issue.record("Recent is a submenu") }
        #expect(built.verbs["app.open::/a.txt"] == ActionTarget(group: "app", name: "open", target: .string(ascii("/a.txt"))))
    }

    @Test func aModelThatLinksToItselfStops() {
        let root = MenuRef(group: 0, menu: 0)
        let tree: [MenuRef: [GMenuItem]] = [root: items([FakeGtk.item("Loop", submenu: (0, 0))])]
        let built = GtkMenus.build(appName: "X", menubar: tree, appMenu: [:], actions: [:])
        var depth = 0
        var menu = built.model.menus.dropFirst().first
        while let m = menu, case .submenu(let inner)? = m.items.first { depth += 1; menu = inner }
        #expect(depth < GtkMenus.maxDepth)
    }

    @Test func marksAndHidingComeFromTheActions() {
        let root = MenuRef(group: 0, menu: 0)
        let tree: [MenuRef: [GMenuItem]] = [
            root: items([FakeGtk.item("View", submenu: (0, 1))]),
            MenuRef(group: 0, menu: 1): items([
                FakeGtk.item("Wrap", action: "win.wrap"),
                FakeGtk.item("Left", action: "win.align", target: .string(ascii("left"))),
                FakeGtk.item("Right", action: "win.align", target: .string(ascii("right"))),
                FakeGtk.item("Gone", action: "win.gone", hiddenWhen: "action-missing"),
                FakeGtk.item("Off", action: "win.off", hiddenWhen: "action-disabled"),
            ]),
        ]
        let actions: [String: GAction] = [
            "win.wrap": GAction(enabled: true, parameterType: [], state: .boolean(true)),
            "win.align": GAction(enabled: true, parameterType: ascii("s"), state: .string(ascii("right"))),
            "win.off": GAction(enabled: false, parameterType: [], state: nil),
        ]
        let built = GtkMenus.build(appName: "X", menubar: tree, appMenu: [:], actions: actions)
        let view = built.model.menus[1].commands
        #expect(view.map(\.title) == ["Wrap", "Left", "Right"])
        #expect(view.map(\.state) == [.on, .off, .on])
        let e = { (verb: String) in
            GtkMenus.enablement(verb, built, actions: actions, hasWindowPath: true, hasApplicationPath: true)
        }
        #expect(e("win.wrap") == .enabled)
        #expect(e("win.align::left") == .enabled)
        #expect(!GtkMenus.enablement("win.wrap", built, actions: actions, hasWindowPath: false,
                                     hasApplicationPath: true).isEnabled, "win.* only through the window")
    }

    @Test func verbsAreShortWhateverTheModelSays() {
        let root = MenuRef(group: 0, menu: 0)
        let long = String(repeating: "x", count: 4000)
        let tree: [MenuRef: [GMenuItem]] = [
            root: items([FakeGtk.item("M", submenu: (0, 1))]),
            MenuRef(group: 0, menu: 1): items([
                FakeGtk.item("Long", action: "app." + long),
                FakeGtk.item("Far", action: "app.open", target: .string(ascii(long))),
            ]),
        ]
        let built = GtkMenus.build(appName: "X", menubar: tree, appMenu: [:], actions: [:])
        #expect(built.model.commands.map(\.verb) == ["app.open#1"])
        #expect(built.verbs["app.open#1"]?.target == .string(ascii(long)), "the target itself is kept")
    }

    @Test func aChangeThatDoesNotFitIsRefused() {
        var list = items([FakeGtk.item("a"), FakeGtk.item("b")])
        let menu = MenuRef(group: 0, menu: 0)
        #expect(GtkMenus.apply(.init(menu: menu, position: 1, removed: 1, added: items([FakeGtk.item("c")])), to: &list))
        #expect(list.map { $0.text("label") } == [ascii("a"), ascii("c")])
        #expect(!GtkMenus.apply(.init(menu: menu, position: 2, removed: 1, added: []), to: &list))
        #expect(!GtkMenus.apply(.init(menu: menu, position: 3, removed: 0, added: []), to: &list))
    }

    @Test func malformedRepliesAreRefusedNotTrusted() {
        #expect(GtkMenus.startReply([]) == nil)
        #expect(GtkMenus.startReply([.string(ascii("x"))]) == nil)
        #expect(GtkMenus.describeAll([.array(.string, [.string(ascii("x"))])]) == nil)
        #expect(GtkMenus.actionChanges([.array(.string, [])]) == nil)
    }
}

/// A rig with a fake GTK application that has said Hello.
private struct GtkRig {
    let rig: Rig
    let gtk: FakeGtk

    init(silent: Bool = false) throws {
        rig = try Rig()
        gtk = try FakeGtk(rig.server)
        gtk.connect { rig.settle() }
        gtk.groups = [
            0: [(0, [FakeGtk.item("_File", submenu: (1, 0)), FakeGtk.item("_View", submenu: (2, 0))])],
            1: [(0, [FakeGtk.item("_New Window", action: "app.new-window", accel: "<Primary>n"),
                     FakeGtk.item("_Close", action: "win.close", accel: "<Primary>w")])],
            2: [(0, [FakeGtk.item("_Wrap Lines", action: "win.wrap"),
                     FakeGtk.item("", section: (2, 1))]),
                (1, [FakeGtk.item("_Left", action: "win.align", target: .string(ascii("left"))),
                     FakeGtk.item("_Right", action: "win.align", target: .string(ascii("right")))])],
        ]
        gtk.appActions = ["new-window": GAction(enabled: true, parameterType: [], state: nil)]
        gtk.winActions = ["close": GAction(enabled: true, parameterType: [], state: nil),
                          "wrap": GAction(enabled: true, parameterType: [], state: .boolean(false)),
                          "align": GAction(enabled: true, parameterType: ascii("s"), state: .string(ascii("left")))]
        gtk.silent = silent
    }

    func set(_ p: ForeignMenuWire.Properties? = nil) throws {
        rig.bridge.handle(try #require(ForeignMenuWire.message(set: p ?? gtk.properties)))
        rig.settle(gtk)
    }

    var provider: MenuProvider? { rig.recorder.published[gtk.properties.address] }
}

struct GtkBridgeTests {
    @Test func aWindowsMenusAreReadAndServed() throws {
        let r = try GtkRig()
        try r.set()
        let p = try #require(r.provider)
        let model = p.menuModel
        #expect(model.appName == "Editor")
        #expect(model.menus.map(\.title) == ["Editor", "File", "View"])
        #expect(model.menus[1].commands.map(\.title) == ["New Window", "Close"])
        #expect(model.menus[1].commands.map(\.key) == [.cmd("n"), .cmd("w")])
        #expect(model.menus[2].items.count == 4, "Wrap, a separator, Left, Right")
        #expect(model.menus[2].commands.map(\.state) == [.off, .on, .off])
        #expect(r.gtk.log.filter { $0.hasPrefix("Start") } == ["Start [0]", "Start [1, 2]"])
        for c in model.commands { #expect(p.menuValidate(c) == .enabled, "\(c.verb)") }
    }

    @Test func choosingAnItemActivatesItsActionWhereItLives() throws {
        let r = try GtkRig()
        try r.set()
        let p = try #require(r.provider)
        let model = p.menuModel
        #expect(p.menuPerform(try #require(model.command("win.close")), arguments: [:]) == .ok(nil))
        #expect(p.menuPerform(try #require(model.command("app.new-window")), arguments: [:]) == .ok(nil))
        #expect(p.menuPerform(try #require(model.command("win.align::right")), arguments: [:]) == .ok(nil))
        r.rig.settle(r.gtk)
        #expect(r.gtk.activations.map(\.path) == [FakeGtk.windowPath, FakeGtk.appPath, FakeGtk.windowPath])
        #expect(r.gtk.activations.map(\.name) == ["close", "new-window", "align"])
        #expect(r.gtk.activations[2].parameter == [.variant(.string(ascii("right")))])
        #expect(r.gtk.activations[0].parameter == [])
    }

    @Test func changesArePushedAndFollowed() throws {
        let r = try GtkRig()
        try r.set()
        let p = try #require(r.provider)
        let before = r.rig.recorder.changes[r.gtk.properties.address] ?? 0
        r.gtk.menuChanged(group: 1, menu: 0, position: 1, removed: 1,
                          added: [FakeGtk.item("Close _Tab", action: "win.close")])
        r.gtk.windowActionsChanged(enabled: ["close": false])
        r.rig.settle(r.gtk)
        #expect((r.rig.recorder.changes[r.gtk.properties.address] ?? 0) >= before + 2)
        let close = try #require(p.menuModel.command("win.close"))
        #expect(close.title == "Close Tab")
        #expect(!p.menuValidate(close).isEnabled)
    }

    @Test func aChangeLinkingANewGroupReadsIt() throws {
        let r = try GtkRig()
        try r.set()
        r.gtk.groups[3] = [(0, [FakeGtk.item("Recent 1", action: "app.new-window")])]
        r.gtk.menuChanged(group: 1, menu: 0, position: 2, removed: 0, added: [FakeGtk.item("Recent", submenu: (3, 0))])
        r.rig.settle(r.gtk)
        #expect(r.gtk.log.contains("Start [3]"))
        let file = try #require(r.provider).menuModel.menus[1]
        if case .submenu(let recent)? = file.items.last {
            #expect(recent.commands.map(\.title) == ["Recent 1"])
        } else { Issue.record("Recent is read") }
    }

    @Test func clearingTheWindowEndsWhatWasStartedAndWithdrawsIt() throws {
        let r = try GtkRig()
        try r.set()
        r.rig.bridge.handle(ForeignMenuWire.message(clear: 7))
        r.rig.settle(r.gtk)
        #expect(r.gtk.log.last == "End [0, 1, 2]")
        #expect(r.rig.recorder.withdrawn == [r.gtk.properties.address])
        #expect(r.provider == nil && r.rig.bridge.windowCount == 0)
    }

    @Test func whenTheApplicationGoesItsMenusGo() throws {
        let r = try GtkRig()
        try r.set()
        r.gtk.hangUp()
        r.rig.settleUntilHungUp { r.rig.bridge.windowCount == 0 }
        #expect(r.rig.recorder.withdrawn == [r.gtk.properties.address])
        #expect(r.rig.bridge.windowCount == 0)
    }

    @Test func anApplicationThatStopsAnsweringHasEmptyMenusNotStuckOnes() throws {
        let r = try GtkRig(silent: true)
        try r.set()
        let p = try #require(r.provider)
        #expect(p.menuModel.menus.count == 1, "nothing yet, and nothing waits")
        r.rig.clock.now += WindowMenus.timeout + 0.1
        r.rig.settle(r.gtk)
        #expect(p.menuModel.menus.map(\.items.isEmpty) == [true])
        // It speaks again: everything is asked for again.
        r.gtk.silent = false
        r.gtk.windowActionsChanged(enabled: [:])
        r.rig.settle(r.gtk)
        #expect(p.menuModel.menus.map(\.title) == ["Editor", "File", "View"])
    }

    /// Busy past the timeout as it starts, then answering: the late answers
    /// are the application speaking, and it is asked everything again.
    @Test func anApplicationThatAnswersLateIsAskedAgain() throws {
        let r = try GtkRig()
        r.gtk.holding = true
        try r.set()
        let p = try #require(r.provider)
        r.rig.clock.now += WindowMenus.timeout + 0.1
        r.rig.settle(r.gtk)
        #expect(p.menuModel.menus.map(\.items.isEmpty) == [true])
        r.gtk.holding = false
        r.gtk.answerHeld()
        r.rig.settle(r.gtk)
        #expect(p.menuModel.menus.map(\.title) == ["Editor", "File", "View"])
    }

    @Test func aWindowWaitsForItsConnectionsHello() throws {
        let rig = try Rig()
        let gtk = try FakeGtk(rig.server)
        // The WindowServer is first: the name ":1.1" isn't anyone's yet.
        var p = gtk.properties
        p.uniqueName = ":1.1"
        rig.bridge.handle(try #require(ForeignMenuWire.message(set: p)))
        rig.settle(gtk)
        #expect(rig.recorder.published.isEmpty)
        gtk.groups = [0: [(0, [FakeGtk.item("_File", submenu: (1, 0))])], 1: [(0, [])]]
        gtk.connect { rig.settle(gtk) }
        rig.settle(gtk)
        #expect(rig.recorder.published[p.address] != nil)
    }

    @Test func aWindowIsServedOnlyFromItsOwnProcesssConnection() throws {
        let r = try GtkRig()
        var p = r.gtk.properties
        p.pid = getpid() &+ 1
        try r.set(p)
        #expect(r.rig.recorder.published.isEmpty)
        #expect(r.gtk.log.isEmpty, "the other process's connection is never asked")
    }

    @Test func throughARealMenuServiceAndBack() throws {
        let r = try GtkRig()
        try r.set()
        let service = MenuService(hosting: r.gtk.properties.address, provider: try #require(r.provider))
        let (mine, theirs) = try IPC.socketPair()
        defer { close(mine) }
        var request = Msg()
        request.set("method", "describe")
        try IPC.send(request, on: mine)
        service.serve(connection: theirs)
        var reply = try IPC.receive(on: mine)
        reply.closeFDs()
        let (model, enablement) = try MenuWire.decodeDescribe(reply)
        #expect(model.menus.map(\.title) == ["Editor", "File", "View"])
        #expect(enablement["win.close"] == .enabled)

        let (mine2, theirs2) = try IPC.socketPair()
        defer { close(mine2) }
        try IPC.send(try MenuWire.activateRequest(verb: "win.wrap", arguments: [:]), on: mine2)
        service.serve(connection: theirs2)
        var result = try IPC.receive(on: mine2)
        result.closeFDs()
        #expect(try MenuWire.decodeResult(result) == .ok(nil))
        r.rig.settle(r.gtk)
        #expect(r.gtk.activations.map(\.name) == ["wrap"])
    }
}
