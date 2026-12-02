// SPDX-License-Identifier: BSD-2-Clause
//
// Qt menus through the bridge (PHASE4 S7.Q): the translation alone, with
// hostile input; then a fake Qt application exporting com.canonical.dbusmenu
// over real D-Bus bytes, read into a MenuProvider and driven back; and the
// Registrar that tells Qt a global menu exists.

import Testing
import DBusWire
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

struct DbusMenuTranslationTests {
    private func node(_ id: Int32, _ props: [String: DBusValue] = [:], _ kids: [DBusValue] = []) -> DBusValue {
        .structure([.int32(id), FakeQt.encode(props), .array(.variant, kids.map { .variant($0) })])
    }

    @Test func labelsLoseTheirMnemonics() {
        #expect(DbusMenu.title(ascii("_File")) == "File")
        #expect(DbusMenu.title(ascii("Save _As…")) == "Save As…")
        #expect(DbusMenu.title(ascii("snake__case")) == "snake_case")
        let long = DbusMenu.title(ascii("a" + String(repeating: "é", count: 300)))
        #expect(long.utf8.count == GtkMenus.maxLabelBytes - 1)
        #expect(!long.contains("\u{FFFD}"))
    }

    @Test func verbsAreSlugsOfTheMenuPath() {
        #expect(DbusMenu.slug(ascii("_Show History…")) == "show-history")
        #expect(DbusMenu.slug(ascii("")) == "item")
        #expect(DbusMenu.slug(ascii("---")) == "item")
        #expect(DbusMenu.slug(ascii("Ünï")) == "ünï", "letters of other scripts are kept")
        let cut = DbusMenu.slug(ascii(String(repeating: "é", count: 40)))
        #expect(cut.utf8.count <= DbusMenu.maxSlugBytes && !cut.contains("\u{FFFD}"))
    }

    @Test func shortcutsKeepControlAsControl() {
        func s(_ chords: [[String]]) -> KeyEquivalent? {
            DbusMenu.shortcut(.array(.array(.string), chords.map { .array(.string, $0.map { .string(ascii($0)) }) }))
        }
        #expect(s([["Control", "Z"]]) == KeyEquivalent(.character("z"), .control))
        #expect(s([["Control", "Shift", "Z"]]) == KeyEquivalent(.character("z"), [.control, .shift]))
        #expect(s([["Alt", "Left"]]) == KeyEquivalent(.left, .option))
        #expect(s([["Del"]]) == KeyEquivalent(.forwardDelete, []))
        #expect(s([["Control", "Q"], ["Control", "W"]]) == KeyEquivalent(.character("q"), .control), "the first chord")
        #expect(s([["Control", "F5"]]) == nil, "no Mac spelling")
        #expect(s([]) == nil)
        #expect(DbusMenu.shortcut(.string(ascii("x"))) == nil)
        // a(as) as a list of one-field structs is read too.
        #expect(DbusMenu.shortcut(.array(.structure([.array(.string)]),
                                         [.structure([.array(.string, [.string(ascii("Control")), .string(ascii("N"))])])]))
                == KeyEquivalent(.character("n"), .control))
    }

    @Test func aLayoutBecomesAMenuBar() throws {
        let qt = try FakeQt(try makeServer(Clock()))
        qt.calculator()
        let tree = try #require(DbusMenu.layout([.uint32(1), try qtNode(qt, 0)]))
        let built = DbusMenu.build(appName: "kcalc", root: tree.root)
        #expect(built.model.menus.map(\.title) == ["kcalc", "File", "Edit", "Settings"])
        let file = built.model.menus[1].items
        #expect(file.count == 3 && file[1] == .separator)
        let verbs = built.model.commands.map(\.verb)
        #expect(verbs == ["file.new", "file.quit", "edit.undo", "settings.science-mode", "settings.decimal", "settings.hex"])
        #expect(built.ids["file.quit"] == 13)
        #expect(built.model.command("file.quit")?.key == KeyEquivalent(.character("q"), .control))
        #expect(built.enabled["edit.undo"] == false && built.enabled["file.new"] == true)
        #expect(built.model.menus[3].commands.map(\.state) == [.off, .on, .off])
        #expect(built.topLevel == [1, 2, 3])
    }

    @Test func hiddenItemsAreLeftOutAndSeparatorsDoNotPile() {
        var root = DMNode(id: 0)
        var m = DMNode(id: 1); m.label = ascii("M"); m.submenu = true
        func cmd(_ id: Int32, _ label: String, visible: Bool = true) -> DMNode {
            var n = DMNode(id: id); n.label = ascii(label); n.visible = visible; return n
        }
        func sep(_ id: Int32) -> DMNode { var n = DMNode(id: id); n.separator = true; return n }
        m.children = [sep(2), cmd(3, "A"), sep(4), sep(5), cmd(6, "Hidden", visible: false), sep(7), cmd(8, "B"), sep(9)]
        root.children = [m]
        let built = DbusMenu.build(appName: "x", root: root)
        #expect(built.model.menus[1].items.count == 3, "A, a separator, B: the leading and trailing go, the rest merge")
        #expect(built.model.menus[1].commands.map(\.title) == ["A", "B"])
    }

    @Test func twoItemsOfOneNameGetTwoVerbs() {
        var root = DMNode(id: 0)
        var m = DMNode(id: 1); m.label = ascii("M"); m.submenu = true
        for id: Int32 in [2, 3] { var n = DMNode(id: id); n.label = ascii("Same"); m.children.append(n) }
        root.children = [m]
        let built = DbusMenu.build(appName: "x", root: root)
        #expect(built.ids == ["m.same": 2, "m.same-2": 3])
    }

    @Test func lazySubmenusAreFoundWhereTheyShowNothing() {
        var root = DMNode(id: 0)
        var m = DMNode(id: 1); m.submenu = true
        var lazy = DMNode(id: 2); lazy.submenu = true
        var shown = DMNode(id: 3); shown.submenu = true; shown.children = [DMNode(id: 4)]
        var hidden = DMNode(id: 5); hidden.submenu = true; hidden.visible = false
        m.children = [lazy, shown, hidden]
        root.children = [m]
        #expect(DbusMenu.lazySubmenus(root) == [2])
    }

    @Test func propertyChangesApplyAndRemoveAndSayWhetherAnythingChanged() throws {
        var root = DMNode(id: 0)
        var m = DMNode(id: 1); m.label = ascii("M"); m.submenu = true
        var a = DMNode(id: 2); a.label = ascii("A"); a.enabled = false
        m.children = [a]
        root.children = [m]
        let upd = try #require(DbusMenu.propertyChanges([
            .array(.structure([.int32, .array(.dictEntry(key: .string, value: .variant))]),
                   [.structure([.int32(2), FakeQt.encode(FakeQt.props("B", enabled: true))])]),
            .array(.structure([.int32, .array(.string)]), []),
        ]))
        #expect(DbusMenu.apply(upd, to: &root))
        #expect(root.children[0].children[0].enabled && root.children[0].children[0].label == ascii("B"))
        #expect(!DbusMenu.apply(upd, to: &root), "the same again changes nothing")
        let gone = try #require(DbusMenu.propertyChanges([
            .array(.structure([.int32, .array(.dictEntry(key: .string, value: .variant))]), []),
            .array(.structure([.int32, .array(.string)]), [.structure([.int32(2), .array(.string, [.string(ascii("label"))])])]),
        ]))
        #expect(DbusMenu.apply(gone, to: &root))
        #expect(root.children[0].children[0].label.isEmpty)
        #expect(DbusMenu.propertyChanges([.string(ascii("x"))]) == nil)
        #expect(DbusMenu.propertyChanges([.array(.string, []), .array(.string, [])]) != nil)
    }

    // MARK: hostile input

    @Test func malformedLayoutsAreRefusedNotTrusted() {
        #expect(DbusMenu.layout([]) == nil)
        #expect(DbusMenu.layout([.uint32(1)]) == nil)
        #expect(DbusMenu.layout([.string(ascii("x")), node(0)]) == nil)
        #expect(DbusMenu.layout([.uint32(1), .string(ascii("x"))]) == nil)
        #expect(DbusMenu.layout([.uint32(1), .structure([.int32(0), .string(ascii("x")), .array(.variant, [])])]) == nil)
        #expect(DbusMenu.layout([.uint32(1), .structure([.string(ascii("0")), FakeQt.encode([:]), .array(.variant, [])])]) == nil)
        // A child that isn't a node refuses the whole reply.
        #expect(DbusMenu.layout([.uint32(1), node(0, [:], [.string(ascii("x"))])]) == nil)
        // Properties of the wrong type are ignored, as unknown ones are.
        let odd: [String: DBusValue] = ["label": .int32(3), "enabled": .string(ascii("yes")), "weird": .uint32(1)]
        let tree = DbusMenu.layout([.uint32(1), node(0, odd)])
        #expect(tree?.root.label == [] && tree?.root.enabled == true)
    }

    @Test func aTreeAsDeepAsAllowedIsCutNotFollowed() throws {
        var v = node(1)
        for id in 2...40 { v = node(Int32(id), [:], [v]) }
        let tree = try #require(DbusMenu.layout([.uint32(1), v]))
        var depth = 0
        var n = tree.root
        while let c = n.children.first { depth += 1; n = c }
        #expect(depth == DbusMenu.maxDepth)
    }

    @Test func aTreeWithTooManyItemsIsCut() throws {
        let wide = (0..<DbusMenu.maxChildren + 100).map { node(Int32($0 + 1)) }
        let tree = try #require(DbusMenu.layout([.uint32(1), node(0, [:], wide)]))
        #expect(tree.root.children.count == DbusMenu.maxChildren)
        var rows: [DBusValue] = []
        for g in 0..<10 { rows.append(node(Int32(1000 + g), [:], (0..<500).map { node(Int32(g * 500 + $0 + 5000)) })) }
        let big = try #require(DbusMenu.layout([.uint32(1), node(0, [:], rows)]))
        func count(_ n: DMNode) -> Int { 1 + n.children.reduce(0) { $0 + count($1) } }
        #expect(count(big.root) <= DbusMenu.maxNodes)
        let built = DbusMenu.build(appName: "x", root: big.root)
        #expect(built.model.commands.count <= DbusMenu.maxNodes)
    }

    @Test func aLabelFullOfControlBytesIsKeptAsText() {
        var root = DMNode(id: 0)
        var m = DMNode(id: 1); m.submenu = true; m.label = [0x01, 0x1B, 0x7F, UInt8(ascii: "a")]
        root.children = [m]
        let built = DbusMenu.build(appName: "x", root: root)
        #expect(built.model.menus.count == 2 && built.model.menus[1].title.utf8.count == 4)
    }

    private func qtNode(_ qt: FakeQt, _ id: Int32) throws -> DBusValue {
        func make(_ id: Int32) -> DBusValue {
            let item = qt.items[id]!
            return .structure([.int32(id), FakeQt.encode(item.properties),
                               .array(.variant, item.children.map { .variant(make($0)) })])
        }
        return make(id)
    }
}

/// A rig with a fake Qt application that has said Hello.
private struct QtRig {
    let rig: Rig
    let qt: FakeQt

    init() throws {
        rig = try Rig()
        qt = try FakeQt(rig.server)
        qt.connect { rig.settle() }
        qt.calculator()
    }

    func set(_ p: ForeignMenuWire.Properties? = nil) throws {
        rig.bridge.handle(try #require(ForeignMenuWire.message(set: p ?? qt.properties)))
        rig.settle(qt)
    }

    var provider: MenuProvider? { rig.recorder.published[qt.properties.address] }
    var layouts: Int { qt.log.filter { $0.hasPrefix("GetLayout") }.count }
}

struct QtBridgeTests {
    @Test func aWindowsMenusAreReadAndServed() throws {
        let r = try QtRig()
        try r.set()
        let p = try #require(r.provider)
        let model = p.menuModel
        #expect(model.appName == "kcalc")
        #expect(model.menus.map(\.title) == ["kcalc", "File", "Edit", "Settings"])
        #expect(r.qt.log.first == "GetLayout 0 -1")
        #expect(p.menuValidate(try #require(model.command("file.new"))) == .enabled)
        #expect(!p.menuValidate(try #require(model.command("edit.undo"))).isEnabled)
        #expect(p.menuValidate(Command("nonsense", "x", summary: "x")) != .enabled)
    }

    @Test func choosingAnItemSendsItsEventByTheIdItHasNow() throws {
        let r = try QtRig()
        try r.set()
        let p = try #require(r.provider)
        #expect(p.menuPerform(try #require(p.menuModel.command("settings.science-mode")), arguments: [:]) == .ok(nil))
        #expect(p.menuPerform(Command("nope", "x", summary: "x"), arguments: [:]) == .refused("no such item"))
        r.rig.settle(r.qt)
        #expect(r.qt.log.last == "Event 31 clicked")
    }

    @Test func aLayoutChangeIsFollowedAndAnIdenticalOneIsNotNews() throws {
        let r = try QtRig()
        try r.set()
        let name = r.qt.properties.address
        let before = r.rig.recorder.changes[name] ?? 0
        r.qt.layoutUpdated()
        r.rig.settle(r.qt)
        #expect(r.rig.recorder.changes[name] ?? 0 == before, "the same layout again changes nothing")
        r.qt.add(14, FakeQt.props("_Close"))
        r.qt.items[1]?.children.append(14)
        r.qt.layoutUpdated()
        r.rig.settle(r.qt)
        #expect((r.rig.recorder.changes[name] ?? 0) == before + 1)
        #expect(try #require(r.provider).menuModel.command("file.close") != nil)
    }

    @Test func propertyUpdatesAreFollowed() throws {
        let r = try QtRig()
        try r.set()
        let p = try #require(r.provider)
        r.qt.propertiesUpdated([21: ["enabled": .boolean(true)], 31: ["toggle-state": .int32(1)]])
        r.rig.settle(r.qt)
        #expect(p.menuValidate(try #require(p.menuModel.command("edit.undo"))) == .enabled)
        #expect(p.menuModel.command("settings.science-mode")?.state == .on)
        #expect(r.layouts == 1, "no layout was read again for that")
        r.qt.propertiesUpdated([:], removed: [13: ["shortcut"]])
        r.qt.items[13]?.properties["shortcut"] = nil
        r.rig.settle(r.qt)
        #expect(p.menuModel.command("file.quit")?.key == nil)
    }

    @Test func lazySubmenusAreAskedOnceAndReadWithoutAnEchoLoop() throws {
        let r = try QtRig()
        r.qt.add(4, FakeQt.props("_Constants", submenu: true))
        r.qt.items[0]?.children.append(4)
        r.qt.lazy[4] = [QtItem(id: 41, properties: FakeQt.props("Pi")), QtItem(id: 42, properties: FakeQt.props("e"))]
        r.qt.announceOnAbout = true
        try r.set()
        #expect(r.qt.log.filter { $0 == "AboutToShow 4" }.count == 1)
        let model = try #require(r.provider).menuModel
        #expect(model.menus.map(\.title) == ["kcalc", "File", "Edit", "Settings", "Constants"])
        #expect(model.menus[4].commands.map(\.title) == ["Pi", "e"])
        r.rig.settle(r.qt)
        r.rig.settle(r.qt)
        #expect(r.layouts <= 3, "read, read again after the answers and the announcement: then quiet (\(r.layouts))")
        #expect(r.qt.log.filter { $0.hasPrefix("AboutToShow") }.count == 1)
    }

    @Test func aNumberThatKeepsChangingIsNotChasedForever() throws {
        let r = try QtRig()
        // Every ask makes a new lazy submenu with a new id, and says so.
        r.qt.add(4, FakeQt.props("_More", submenu: true))
        r.qt.items[0]?.children.append(4)
        r.qt.lazy[4] = []
        try r.set()
        for round in 0..<50 {
            let id = Int32(100 + round)
            r.qt.add(id, FakeQt.props("m\(round)", submenu: true))
            r.qt.items[0]?.children.append(id)
            r.qt.lazy[id] = []
            r.qt.layoutUpdated()
            r.rig.settle(r.qt)
        }
        #expect(r.qt.log.filter { $0.hasPrefix("AboutToShow") }.count <= DbusMenuWindow.maxAboutToShow)
    }

    @Test func openingAMenuAsksTheApplicationToUpdateIt() throws {
        let r = try QtRig()
        try r.set()
        let p = try #require(r.provider)
        p.menu(2, willBeShown: true)
        p.menu(0, willBeShown: true)
        p.menu(9, willBeShown: true)
        p.menu(3, willBeShown: false)
        r.rig.settle(r.qt)
        #expect(r.qt.log.filter { $0.hasPrefix("AboutToShow") } == ["AboutToShow 2"], "Edit only")
    }

    @Test func clearingTheWindowWithdrawsItAndTheApplicationIsNotAskedToLetGo() throws {
        let r = try QtRig()
        try r.set()
        r.rig.bridge.handle(ForeignMenuWire.message(clear: 9))
        r.rig.settle(r.qt)
        #expect(r.rig.recorder.withdrawn == [r.qt.properties.address])
        #expect(r.provider == nil && r.rig.bridge.windowCount == 0)
    }

    @Test func whenTheApplicationGoesItsMenusGo() throws {
        let r = try QtRig()
        try r.set()
        r.qt.hangUp()
        r.rig.settleUntilHungUp { r.rig.bridge.windowCount == 0 }
        #expect(r.rig.recorder.withdrawn == [r.qt.properties.address])
    }

    @Test func anApplicationThatStopsAnsweringHasEmptyMenusNotStuckOnes() throws {
        let r = try QtRig()
        r.qt.silent = true
        try r.set()
        let p = try #require(r.provider)
        #expect(p.menuModel.menus.count == 1)
        r.rig.clock.now += DbusMenuWindow.timeout + 0.1
        r.rig.settle(r.qt)
        #expect(p.menuModel.menus.map(\.items.isEmpty) == [true])
        r.qt.silent = false
        r.qt.layoutUpdated()
        r.rig.settle(r.qt)
        #expect(p.menuModel.menus.map(\.title) == ["kcalc", "File", "Edit", "Settings"])
    }

    @Test func hostileRepliesLeaveMenusEmptyAndTheBridgeAlive() throws {
        let r = try QtRig()
        r.qt.layoutReply = [.string(ascii("garbage"))]
        try r.set()
        let p = try #require(r.provider)
        #expect(p.menuModel.menus.map(\.items.isEmpty) == [true])
        r.qt.layoutReply = [.uint32(1), .structure([.int32(0), .int32(1), .int32(2)])]
        r.qt.layoutUpdated()
        r.rig.settle(r.qt)
        #expect(p.menuModel.menus.count == 1)
        r.qt.layoutReply = nil
        r.qt.layoutUpdated()
        r.rig.settle(r.qt)
        #expect(p.menuModel.menus.count == 4, "and it recovers")
    }

    @Test func aSignalOfAnotherObjectOrInterfaceIsIgnored() throws {
        let r = try QtRig()
        try r.set()
        let before = r.layouts
        r.qt.send(Message(type: .signal, serial: r.qt.nextSerial(), path: "/Other", interface: "com.canonical.dbusmenu",
                          member: "LayoutUpdated", body: [.uint32(2), .int32(0)]))
        r.qt.send(Message(type: .signal, serial: r.qt.nextSerial(), path: FakeQt.path, interface: "org.example.Other",
                          member: "LayoutUpdated", body: [.uint32(2), .int32(0)]))
        r.qt.send(Message(type: .signal, serial: r.qt.nextSerial(), path: FakeQt.path, interface: "com.canonical.dbusmenu",
                          member: "ItemsPropertiesUpdated", body: [.string(ascii("junk"))]))
        r.rig.settle(r.qt)
        #expect(r.layouts == before)
    }

    @Test func aWindowIsServedOnlyFromItsOwnProcesssConnection() throws {
        let r = try QtRig()
        var p = r.qt.properties
        p.pid = getpid() &+ 1
        try r.set(p)
        #expect(r.rig.recorder.published.isEmpty)
        #expect(r.qt.log.isEmpty, "the other process's connection is never asked")
    }

    @Test func aWindowWaitsForItsConnectionsHello() throws {
        let rig = try Rig()
        let qt = try FakeQt(rig.server)
        qt.calculator()
        var p = qt.properties
        p.uniqueName = ":1.1"
        rig.bridge.handle(try #require(ForeignMenuWire.message(set: p)))
        rig.settle(qt)
        #expect(rig.recorder.published.isEmpty)
        qt.connect { rig.settle(qt) }
        rig.settle(qt)
        #expect(rig.recorder.published[p.address] != nil)
    }

    @Test func aGtkWindowAndAQtWindowAreServedAlike() throws {
        let rig = try Rig()
        let gtk = try FakeGtk(rig.server)
        gtk.connect { rig.settle() }
        gtk.groups = [0: [(0, [FakeGtk.item("_File", submenu: (1, 0))])], 1: [(0, [FakeGtk.item("_New", action: "app.new")])]]
        gtk.appActions = ["new": GAction(enabled: true, parameterType: [], state: nil)]
        let qt = try FakeQt(rig.server)
        qt.connect { rig.settle() }
        qt.calculator()
        rig.bridge.handle(try #require(ForeignMenuWire.message(set: gtk.properties)))
        rig.bridge.handle(try #require(ForeignMenuWire.message(set: qt.properties)))
        rig.settle(gtk, qt)
        #expect(rig.bridge.windowCount == 2)
        #expect(rig.recorder.published[gtk.properties.address]?.menuModel.menus.map(\.title) == ["Editor", "File"])
        #expect(rig.recorder.published[qt.properties.address]?.menuModel.menus.count == 4)
    }

    @Test func throughARealMenuServiceAndBack() throws {
        let r = try QtRig()
        try r.set()
        let service = MenuService(hosting: r.qt.properties.address, provider: try #require(r.provider))
        let (mine, theirs) = try IPC.socketPair()
        defer { close(mine) }
        var request = Msg()
        request.set("method", "describe")
        try IPC.send(request, on: mine)
        service.serve(connection: theirs)
        var reply = try IPC.receive(on: mine)
        reply.closeFDs()
        let (model, enablement) = try MenuWire.decodeDescribe(reply)
        #expect(model.menus.map(\.title) == ["kcalc", "File", "Edit", "Settings"])
        #expect(enablement["edit.undo"]?.isEnabled == false && enablement["file.new"] == .enabled)

        let (mine2, theirs2) = try IPC.socketPair()
        defer { close(mine2) }
        try IPC.send(try MenuWire.activateRequest(verb: "file.quit", arguments: [:]), on: mine2)
        service.serve(connection: theirs2)
        var result = try IPC.receive(on: mine2)
        result.closeFDs()
        #expect(try MenuWire.decodeResult(result) == .ok(nil))
        r.rig.settle(r.qt)
        #expect(r.qt.log.last == "Event 13 clicked")
    }
}

struct RegistrarTests {
    private let target = "com.canonical.AppMenu.Registrar"

    private func call(_ a: FakeApp, _ member: String, _ body: [DBusValue], interface: String? = nil) -> UInt32 {
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: "/com/canonical/AppMenu/Registrar",
                       interface: interface ?? target, member: member, destination: target, body: body))
        return s
    }

    private func make() throws -> (Rig, AppMenuRegistrar) {
        let rig = try Rig()
        let registrar = AppMenuRegistrar(uniqueName: { [server = rig.server] in server.uniqueName(of: $0) })
        #expect(rig.server.register(registrar))
        return (rig, registrar)
    }

    @Test func theApplicationSeesTheNameSoQtBelievesAGlobalMenuExists() throws {
        let (rig, _) = try make()
        let a = try rig.app()
        let has = a.callDriver("NameHasOwner", [.string(ascii(target))])
        rig.settle()
        #expect(a.reply(to: has)?.body == [.boolean(true)])
    }

    @Test func registeringUnregisteringAndAskingBack() throws {
        let (rig, registrar) = try make()
        let a = try rig.app()
        let reg = call(a, "RegisterWindow", [.uint32(5), .objectPath(ascii("/MenuBar/1"))])
        rig.settle()
        #expect(a.reply(to: reg)?.type == .methodReturn)
        #expect(registrar.registrations.map(\.windowID) == [5])
        let get = call(a, "GetMenuForWindow", [.uint32(5)])
        let missing = call(a, "GetMenuForWindow", [.uint32(6)])
        rig.settle()
        #expect(a.reply(to: get)?.body == [.string(a.unique), .objectPath(ascii("/MenuBar/1"))])
        #expect(a.reply(to: missing)?.errorName == ascii("com.canonical.AppMenu.Registrar.Error.NoMenu"))
        // The same id again replaces; it doesn't pile up.
        _ = call(a, "RegisterWindow", [.uint32(5), .objectPath(ascii("/MenuBar/2"))])
        rig.settle()
        #expect(registrar.registrations.count == 1 && registrar.registrations[0].path == ascii("/MenuBar/2"))
        let un = call(a, "UnregisterWindow", [.uint32(5)])
        rig.settle()
        #expect(a.reply(to: un)?.type == .methodReturn && registrar.registrations.isEmpty)
    }

    @Test func aWindowIdIsOnlyAnAnswerToTheConnectionThatRegisteredIt() throws {
        let (rig, registrar) = try make()
        let a = try rig.app()
        let b = try rig.app()
        _ = call(a, "RegisterWindow", [.uint32(1), .objectPath(ascii("/MenuBar/1"))])
        rig.settle()
        let get = call(b, "GetMenuForWindow", [.uint32(1)])
        _ = call(b, "UnregisterWindow", [.uint32(1)])
        rig.settle()
        #expect(b.reply(to: get)?.errorName == ascii("com.canonical.AppMenu.Registrar.Error.NoMenu"))
        #expect(registrar.registrations.count == 1, "another connection can't unregister it")
        a.hangUp()
        rig.settleUntilHungUp { registrar.registrations.isEmpty }
        #expect(registrar.registrations.isEmpty, "a connection's registrations end with it")
    }

    @Test func registrationsAreBounded() throws {
        let (rig, registrar) = try make()
        let a = try rig.app()
        var last: UInt32 = 0
        for n in 0..<(AppMenuRegistrar.maxPerConnection + 5) {
            last = call(a, "RegisterWindow", [.uint32(UInt32(n)), .objectPath(ascii("/MenuBar/\(n)"))])
        }
        rig.settle()
        #expect(registrar.registrations.count == AppMenuRegistrar.maxPerConnection)
        #expect(a.reply(to: last)?.errorName == ascii("org.freedesktop.DBus.Error.LimitsExceeded"))
    }

    @Test func badCallsAreAnsweredWithErrors() throws {
        let (rig, registrar) = try make()
        let a = try rig.app()
        let args = call(a, "RegisterWindow", [.string(ascii("x"))])
        let none = call(a, "RegisterWindow", [])
        let method = call(a, "Nope", [])
        let iface = call(a, "RegisterWindow", [.uint32(1), .objectPath(ascii("/x"))], interface: "org.example.Other")
        let ping = call(a, "Ping", [], interface: "org.freedesktop.DBus.Peer")
        let intro = call(a, "Introspect", [], interface: "org.freedesktop.DBus.Introspectable")
        rig.settle()
        #expect(a.reply(to: args)?.errorName == ascii("org.freedesktop.DBus.Error.InvalidArgs"))
        #expect(a.reply(to: none)?.errorName == ascii("org.freedesktop.DBus.Error.InvalidArgs"))
        #expect(a.reply(to: method)?.errorName == ascii("org.freedesktop.DBus.Error.UnknownMethod"))
        #expect(a.reply(to: iface)?.errorName == ascii("org.freedesktop.DBus.Error.UnknownInterface"))
        #expect(a.reply(to: ping)?.type == .methodReturn)
        if case .string(let xml)? = a.reply(to: intro)?.body.first {
            #expect(String(decoding: xml, as: UTF8.self).contains("GetMenuForWindow"))
        } else { Issue.record("no introspection") }
        #expect(registrar.registrations.isEmpty)
    }
}
