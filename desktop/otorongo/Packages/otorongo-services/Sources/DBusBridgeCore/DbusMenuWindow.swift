// SPDX-License-Identifier: BSD-2-Clause
//
// One Qt window's menus, kept as the application last said them and served
// as a `MenuProvider` (PHASE4 S7.Q), the way WindowMenus does GTK's: nothing
// waits. `GetLayout` fills a copy, `LayoutUpdated` and
// `ItemsPropertiesUpdated` keep it current, `validate` and `describe` read
// the copy, and `activate` sends `Event` without waiting. A call that isn't
// answered in time leaves the window's menus empty, never stuck, until the
// application next says something.
//
// Qt fills submenus lazily: a submenu that says it has children and shows
// none is asked `AboutToShow`, and the layout read again once those answers
// are in. That read can make Qt announce a new layout (ADE chased its own
// echo here), so what is read again is compared with what is held and
// nothing is told when it is the same, and the questions are budgeted:
// `maxAboutToShow` for a start, more only when the application itself
// announces a new layout.

import DBusWire
@_spi(Otorongo) import OtoIPC

/// What the bridge keeps per window, whichever kind of menu it is.
protocol ForeignWindowMenus: MenuProvider {
    var properties: ForeignMenuWire.Properties { get }
    var connection: ConnectionID { get }
    var onChange: () -> Void { get set }
    func start()
    func end()
    func heard()
    func signal(_ m: Message)
}

extension WindowMenus: ForeignWindowMenus {}

final class DbusMenuWindow: ForeignWindowMenus {
    let properties: ForeignMenuWire.Properties
    let connection: ConnectionID
    private unowned let server: DBusServer
    var onChange: () -> Void = {}

    /// How long the application has to answer a call.
    static let timeout = 2.0
    static let interface = "com.canonical.dbusmenu"
    static let maxAboutToShow = 128
    static let aboutToShowRefill = 32

    private var root: DMNode?
    private var built: DbusMenu.Built?
    private var loading = false
    private var loadAgain = false
    private var pendingAbout = 0
    private var asked: Set<Int32> = []
    private var budget = DbusMenuWindow.maxAboutToShow
    private(set) var unresponsive = false
    let appName: String
    private let path: String

    init(properties: ForeignMenuWire.Properties, connection: ConnectionID, server: DBusServer) {
        self.properties = properties
        self.connection = connection
        self.server = server
        path = properties.menuBarPath
        let id = Array(properties.appID.utf8)
        let last = id.split(separator: UInt8(ascii: ".")).last.map { String(decoding: $0, as: UTF8.self) }
        appName = last ?? "Application"
    }

    // MARK: - Reading the application

    func start() { load() }

    /// Nothing is held at the application: nothing to let go.
    func end() {}

    private func call(_ member: String, _ body: [DBusValue], _ done: @escaping (CallResult) -> Void) {
        let m = Message(type: .methodCall, serial: 1, path: path, interface: Self.interface, member: member, body: body)
        server.call(m, on: connection, timeout: Self.timeout, done)
    }

    /// Ask for the whole layout, or note that it must be asked again once
    /// the answer in flight is in.
    private func load() {
        guard !loading else { loadAgain = true; return }
        loading = true
        let names = DbusMenu.wanted.map { DBusValue.string(Array($0.utf8)) }
        let made = server.call(Message(type: .methodCall, serial: 1, path: path, interface: Self.interface,
                                       member: "GetLayout",
                                       body: [.int32(0), .int32(-1), .array(.string, names)]),
                               on: connection, timeout: Self.timeout) { [weak self] result in
            self?.loaded(result)
        }
        if !made { loading = false }
    }

    private func loaded(_ result: CallResult) {
        loading = false
        switch result {
        case .reply(let m):
            if let (_, tree) = DbusMenu.layout(m.body) {
                responded()
                if tree != root {
                    root = tree
                    changed()
                }
                askLazySubmenus()
            }
        case .timedOut:
            stopped()
        case .error, .closed:
            break
        }
        if loadAgain {
            loadAgain = false
            load()
        }
    }

    private func askLazySubmenus() {
        guard let root else { return }
        let lazy = DbusMenu.lazySubmenus(root).filter { !asked.contains($0) }
        for id in lazy {
            guard budget > 0 else { break }
            budget -= 1
            asked.insert(id)
            about(id)
        }
        // Forget ids that have gone, so a number the application reuses is asked again.
        asked = asked.filter { id in contains(root, id) }
    }

    private func contains(_ n: DMNode, _ id: Int32) -> Bool {
        n.id == id || n.children.contains { contains($0, id) }
    }

    /// `AboutToShow(id)`, then the layout again once every such answer is in.
    private func about(_ id: Int32) {
        pendingAbout += 1
        call("AboutToShow", [.int32(id)]) { [weak self] _ in
            guard let self else { return }
            pendingAbout -= 1
            if pendingAbout == 0 { load() }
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
    /// call that timed out. One that had stopped answering is asked again.
    func heard() {
        guard unresponsive else { return }
        unresponsive = false
        built = nil
        loadAgain = false
        asked = []
        budget = Self.maxAboutToShow
        load()
    }

    /// A signal from the window's connection.
    func signal(_ m: Message) {
        let at = m.path.map { String(decoding: $0, as: UTF8.self) } ?? ""
        let interface = m.interface.map { String(decoding: $0, as: UTF8.self) } ?? ""
        heard()
        guard at == path, interface == Self.interface else { return }
        switch String(decoding: m.member ?? [], as: UTF8.self) {
        case "LayoutUpdated":
            budget = min(Self.maxAboutToShow, budget + Self.aboutToShowRefill)
            load()
        case "ItemsPropertiesUpdated":
            guard var tree = root, let changes = DbusMenu.propertyChanges(m.body) else { return }
            if DbusMenu.apply(changes, to: &tree) {
                root = tree
                changed()
            }
        default:
            break
        }
    }

    // MARK: - MenuProvider

    private var current: DbusMenu.Built {
        if let built { return built }
        let b: DbusMenu.Built
        if unresponsive || root == nil {
            b = DbusMenu.Built(model: MenuBarModel(appName: appName, menus: [Menu(appName, [])]),
                               ids: [:], topLevel: [], enabled: [:])
        } else {
            b = DbusMenu.build(appName: appName, root: root!)
        }
        built = b
        return b
    }

    var menuModel: MenuBarModel { current.model }

    func menuValidate(_ command: Command) -> Enablement {
        let b = current
        guard b.ids[command.verb] != nil else { return .disabled("not an item of the application's menus") }
        return b.enabled[command.verb] == true ? .enabled : .disabled("the application has disabled it")
    }

    /// Sent, not waited for.
    func menuPerform(_ command: Command, arguments: [String: String]) -> CommandResult {
        guard let id = current.ids[command.verb] else { return .refused("no such item") }
        let m = Message(type: .methodCall, serial: 1, flags: .noReplyExpected, path: path,
                        interface: Self.interface, member: "Event",
                        body: [.int32(id), .string(Array("clicked".utf8)), .variant(.int32(0)), .uint32(0)])
        return server.send(m, to: connection) ? .ok(nil) : .refused("the application has gone")
    }

    /// A menu is about to open: Qt updates what it shows (enabled flags,
    /// recent files) when asked, and says so with a new layout.
    func menu(_ index: Int, willBeShown shown: Bool) {
        guard shown, index >= 1, index - 1 < current.topLevel.count, budget > 0 else { return }
        budget -= 1
        about(current.topLevel[index - 1])
    }
}
