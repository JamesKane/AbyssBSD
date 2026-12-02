// SPDX-License-Identifier: BSD-2-Clause
//
// One GTK window's menus, kept as the application last said them and served
// as a `MenuProvider` (PHASE4 S6.2).
//
// ADE asked the application on every request and waited for it. Here
// nothing waits: `MenuService` answers on the bridge's one loop, so a slow
// application would stall every other one and the menu bar. Instead the
// bridge holds a copy. `Start` fills it and subscribes to `Changed`, which
// keeps it current; `DescribeAll` and the actions' `Changed` keep the
// enabled flags and marks. `describe` and `validate` read the copy, and
// `activate` sends `Activate` without waiting for an answer. A call that
// isn't answered in time leaves the window's menus empty, never stuck,
// until the application next says something.

import DBusWire
@_spi(Otorongo) import OtoIPC

final class WindowMenus: MenuProvider {
    let properties: ForeignMenuWire.Properties
    let connection: ConnectionID
    private unowned let server: DBusServer
    /// The menus changed: tell whoever watches.
    var onChange: () -> Void = {}

    /// How long the application has to answer a call.
    static let timeout = 2.0
    /// The most groups one menu tree may be read as.
    static let maxGroups = 64

    private struct Tree {
        let path: String
        var content: [MenuRef: [GMenuItem]] = [:]
        /// Groups subscribed with `Start`, to `End` when done.
        var held: Set<UInt32> = []
        var asking: Set<UInt32> = []
    }

    private var trees: [Tree]
    private var actions: [String: GAction] = [:]
    /// An answer didn't come in time.
    private(set) var unresponsive = false
    private var built: GtkMenus.Built?

    let appName: String

    init(properties: ForeignMenuWire.Properties, connection: ConnectionID, server: DBusServer) {
        self.properties = properties
        self.connection = connection
        self.server = server
        trees = [Tree(path: properties.menuBarPath), Tree(path: properties.appMenuPath)]
        let id = Array(properties.appID.utf8)
        let last = id.split(separator: UInt8(ascii: ".")).last.map { String(decoding: $0, as: UTF8.self) }
        appName = last ?? "Application"
    }

    // MARK: - Reading the application

    /// Ask for everything: the menus, and both sets of actions.
    func start() {
        for i in trees.indices where !trees[i].path.isEmpty {
            trees[i].asking = []
            ask(i, groups: [0] + trees[i].content.keys.map(\.group).filter { $0 != 0 })
        }
        describe("app", properties.applicationPath)
        describe("win", properties.windowPath)
    }

    /// Let go of the application: `End` what is held. Not answered.
    func end() {
        for tree in trees where !tree.held.isEmpty {
            send(tree.path, "org.gtk.Menus", "End", [groups(tree.held.sorted())])
        }
        for i in trees.indices { trees[i].held = [] }
    }

    private func groups(_ g: [UInt32]) -> DBusValue { .array(.uint32, g.map { .uint32($0) }) }

    private func send(_ path: String, _ interface: String, _ member: String, _ body: [DBusValue]) {
        let m = Message(type: .methodCall, serial: 1, flags: .noReplyExpected, path: path,
                        interface: interface, member: member, body: body)
        server.send(m, to: connection)
    }

    private func ask(_ tree: Int, groups wanted: [UInt32]) {
        var fresh: [UInt32] = []
        for g in Set(wanted).sorted() where !trees[tree].asking.contains(g) {
            guard trees[tree].held.union(trees[tree].asking).count + fresh.count < Self.maxGroups
                    || trees[tree].held.contains(g) else { break }
            fresh.append(g)
        }
        guard !fresh.isEmpty else { return }
        trees[tree].asking.formUnion(fresh)
        let m = Message(type: .methodCall, serial: 1, path: trees[tree].path, interface: "org.gtk.Menus",
                        member: "Start", body: [groups(fresh)])
        let made = server.call(m, on: connection, timeout: Self.timeout) { [weak self] result in
            self?.started(tree, fresh, result)
        }
        if !made { trees[tree].asking.subtract(fresh) }
    }

    private func started(_ tree: Int, _ asked: [UInt32], _ result: CallResult) {
        trees[tree].asking.subtract(asked)
        // Subscribed whether or not the reply came in time: GTK may have
        // counted it, so it is ended with the rest.
        trees[tree].held.formUnion(asked)
        switch result {
        case .reply(let m):
            guard let menus = GtkMenus.startReply(m.body) else { return }
            for (ref, items) in menus where asked.contains(ref.group) {
                trees[tree].content[ref] = Array(items.prefix(GtkMenus.maxItemsPerMenu))
            }
            responded()
            askForMissing(tree)
            changed()
        case .error:
            break   // nothing there: that tree stays empty
        case .timedOut:
            stopped()
        case .closed:
            break
        }
    }

    /// Groups the menus link to that aren't read yet.
    private func askForMissing(_ tree: Int) {
        let have = Set(trees[tree].content.keys.map(\.group))
        var want: Set<UInt32> = []
        for items in trees[tree].content.values {
            for item in items {
                for ref in [item.section, item.submenu].compactMap({ $0 }) where !have.contains(ref.group) {
                    want.insert(ref.group)
                }
            }
        }
        ask(tree, groups: want.sorted())
    }

    private func describe(_ group: String, _ path: String) {
        guard !path.isEmpty else { return }
        let m = Message(type: .methodCall, serial: 1, path: path, interface: "org.gtk.Actions", member: "DescribeAll")
        server.call(m, on: connection, timeout: Self.timeout) { [weak self] result in
            guard let self else { return }
            switch result {
            case .reply(let m):
                guard let all = GtkMenus.describeAll(m.body) else { return }
                actions = actions.filter { !$0.key.hasPrefix(group + ".") }
                for (name, a) in all { actions[group + "." + name] = a }
                responded()
                changed()
            case .timedOut: stopped()
            case .error, .closed: break
            }
        }
    }

    private func changed() {
        built = nil
        onChange()
    }

    private func stopped() {
        guard !unresponsive else { return }
        unresponsive = true
        changed()
    }

    private func responded() {
        guard unresponsive else { return }
        unresponsive = false
        built = nil
    }

    /// The application said something: a signal, or the late answer to a
    /// call that timed out. One that had stopped answering is asked
    /// everything again.
    func heard() {
        guard unresponsive else { return }
        unresponsive = false
        built = nil
        start()
    }

    /// A signal from the window's connection.
    func signal(_ m: Message) {
        let path = m.path.map { String(decoding: $0, as: UTF8.self) } ?? ""
        let interface = m.interface.map { String(decoding: $0, as: UTF8.self) } ?? ""
        heard()
        guard m.member == Array("Changed".utf8) else { return }
        switch interface {
        case "org.gtk.Menus":
            guard let tree = trees.firstIndex(where: { !$0.path.isEmpty && $0.path == path }),
                  let changes = GtkMenus.menuChanges(m.body) else { return }
            var stale: Set<UInt32> = []
            for change in changes where trees[tree].held.contains(change.menu.group) {
                guard var items = trees[tree].content[change.menu],
                      GtkMenus.apply(change, to: &items) else {
                    stale.insert(change.menu.group)
                    continue
                }
                trees[tree].content[change.menu] = items
            }
            // A change that doesn't fit what we have: read that group again.
            if !stale.isEmpty {
                for ref in trees[tree].content.keys where stale.contains(ref.group) { trees[tree].content[ref] = nil }
                ask(tree, groups: stale.sorted())
            }
            askForMissing(tree)
            changed()
        case "org.gtk.Actions":
            let group: String
            if !properties.windowPath.isEmpty && path == properties.windowPath { group = "win" }
            else if !properties.applicationPath.isEmpty && path == properties.applicationPath { group = "app" }
            else { return }
            guard let changes = GtkMenus.actionChanges(m.body) else { return }
            GtkMenus.apply(changes, group: group, to: &actions)
            changed()
        default:
            return
        }
    }

    // MARK: - MenuProvider

    private var current: GtkMenus.Built {
        if let built { return built }
        let b = unresponsive
            ? GtkMenus.Built(model: MenuBarModel(appName: appName, menus: [Menu(appName, [])]), verbs: [:])
            : GtkMenus.build(appName: appName, menubar: trees[0].content, appMenu: trees[1].content, actions: actions)
        built = b
        return b
    }

    var menuModel: MenuBarModel { current.model }

    func menuValidate(_ command: Command) -> Enablement {
        GtkMenus.enablement(command.verb, current, actions: actions,
                            hasWindowPath: !properties.windowPath.isEmpty,
                            hasApplicationPath: !properties.applicationPath.isEmpty)
    }

    /// Sent, not waited for: what the application does with it is its own
    /// affair, and the menu bar is not kept waiting.
    func menuPerform(_ command: Command, arguments: [String: String]) -> CommandResult {
        guard let target = current.verbs[command.verb] else { return .refused("no such action") }
        let path = target.group == "win" ? properties.windowPath : properties.applicationPath
        guard !path.isEmpty else { return .refused("nowhere to send it") }
        let parameter: [DBusValue] = target.target.map { [.variant($0)] } ?? []
        let m = Message(type: .methodCall, serial: 1, flags: .noReplyExpected, path: path,
                        interface: "org.gtk.Actions", member: "Activate",
                        body: [.string(Array(target.name.utf8)), .array(.variant, parameter),
                               .array(.dictEntry(key: .string, value: .variant), [])])
        return server.send(m, to: connection) ? .ok(nil) : .refused("the application has gone")
    }
}
