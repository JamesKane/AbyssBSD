// SPDX-License-Identifier: BSD-2-Clause
//
// The main menu published over MenuWire (PHASE3 P3.6, SERVICES-IPC-BUNDLES
// §4): the menu bar (SystemUIServer, Phase 4) and scripts (`otomenu`) ask
// the application itself what its menus are, whether each item can be
// chosen now, and to choose one, over a MenuWire service named
// `menus.<bundle id>.<pid>`, checked in with `bootstrapd` (or listening in
// the runtime directory when there is none). Each window tells the
// WindowServer that name through `otorongo-menu-v1`, so the bar knows whom
// to ask when the window comes to the front.
//
// Every item is a command whose verb is its action's selector name (made
// unique with `#2`, `#3`… when items share an action); validation is the
// item's own (`validateMenuItem(_:)` through the responder chain), and
// choosing one sends its action through `NSApplication.sendAction`, as a
// click in the menu would. Changes are pushed once per turn of the run loop.

@_spi(Otorongo) internal import OtoIPC

@MainActor
final class MenuExport: MenuProvider {
    let app: NSApplication
    private var service: MenuService?
    private var source: (any DispatchSourceRead)?
    private var changePending = false
    /// verb → the item it stands for, rebuilt with the model.
    private var items: [String: NSMenuItem] = [:]
    private var model: MenuBarModel?

    init(app: NSApplication) { self.app = app }

    /// The name the menus are published under, once they are.
    var address: String? { service?.name }

    /// Publish (the first time a main menu is set). Nil if no service could
    /// be made; the menus then work through key equivalents only.
    func publish() {
        guard service == nil else { return }
        let bundle = Bundle.main.bundleIdentifier ?? ProcessInfo.processInfo.processName
        let name = MenuWire.serviceName(app: bundle, pid: getpid())
        guard let s = try? MenuService(name: name, provider: self) else { return }
        service = s
        // The requests are served on the run loop that runs AppKit's
        // main-actor code. Not a main-queue source: that loop is not the
        // main queue's once `dispatchMain()` has run (an async main, a test
        // runner), and a main-queue block cannot run while main-actor code
        // is busy turning the loop. The source fires on its own queue,
        // stops until served, and asks the loop with a zero-delay timer,
        // which wakes a sleeping loop (`_onNextLoopTurn`).
        nonisolated(unsafe) let loop = RunLoop.current   // CFRunLoop takes timers from any thread
        let box = SourceBox(self)
        let src = DispatchSource.makeReadSource(fileDescriptor: s.fd, queue: DispatchQueue(label: "org.otorongo.menus"))
        box.source = src
        src.setEventHandler { @Sendable in
            guard let src = box.source else { return }
            src.suspend()
            loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { box.export?.service?.serviceReadable() }
                box.source?.resume()
            }, forMode: .common)
        }
        src.resume()
        source = src
    }

    /// The source and its export, for the handler on the source's queue.
    private final class SourceBox: @unchecked Sendable {
        weak var export: MenuExport?
        var source: (any DispatchSourceRead)?
        init(_ e: MenuExport) { export = e }
    }

    func withdraw() {
        source?.setEventHandler {}
        source?.cancel()
        source = nil
        service = nil
    }

    /// The main menu changed: rebuild on the next turn of the loop, and
    /// tell subscribers once.
    func menusChanged() {
        model = nil
        guard !changePending else { return }
        changePending = true
        _onNextLoopTurn { [weak self] in
            guard let self else { return }
            self.changePending = false
            self.service?.changed()
        }
    }

    // MARK: MenuProvider (called on the main queue: the service's source)

    nonisolated var menuModel: MenuBarModel {
        MainActor.assumeIsolated { currentModel() }
    }

    nonisolated func menuValidate(_ command: Command) -> Enablement {
        MainActor.assumeIsolated {
            _ = currentModel()
            guard let item = items[command.verb] else { return .disabled("no such item") }
            item.menu?.update()
            let ok = item.menu?.autoenablesItems == false ? item.isEnabled : item._validated()
            return ok ? .enabled : .disabled("\(item.title) is not available now")
        }
    }

    nonisolated func menuPerform(_ command: Command, arguments: [String: String]) -> CommandResult {
        MainActor.assumeIsolated {
            _ = currentModel()
            guard let item = items[command.verb], let action = item.action else {
                return .refused("\(command.title) does nothing")
            }
            return app.sendAction(action, to: item.target, from: item) ? .ok(nil)
                : .refused("nothing handles \(action)")
        }
    }

    // MARK: The vocabulary

    func currentModel() -> MenuBarModel {
        if let m = model { return m }
        items = [:]
        var counts: [String: Int] = [:]
        func verb(_ item: NSMenuItem) -> String {
            let base = item.action?.name ?? "item"
            counts[base, default: 0] += 1
            let n = counts[base]!
            return n == 1 ? base : "\(base)#\(n)"
        }
        func menu(_ title: String, _ m: NSMenu) -> Menu {
            var out: [MenuItem] = []
            for i in m.items where !i.isHidden {
                if i.isSeparatorItem { out.append(.separator); continue }
                if let sub = i.submenu { out.append(.submenu(menu(i.title, sub))); continue }
                let v = verb(i)
                items[v] = i
                out.append(.command(Command(v, i.title, key: Self.key(i), summary: i.title)))
            }
            return Menu(title, out)
        }
        var menus: [Menu] = []
        for top in app.mainMenu?.items ?? [] where !top.isHidden {
            guard let sub = top.submenu else { continue }
            menus.append(menu(sub.title.isEmpty ? top.title : sub.title, sub))
        }
        let name = (Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String)
            ?? ProcessInfo.processInfo.processName
        let m = MenuBarModel(appName: name, menus: menus)
        model = m
        return m
    }

    /// An item's key equivalent as MenuWire spells it.
    static func key(_ item: NSMenuItem) -> KeyEquivalent? {
        guard let press = NSMenuItem.KeyPress(item: item), let scalar = press.key.unicodeScalars.first else { return nil }
        var mods: KeyEquivalent.Modifiers = []
        if press.modifiers.contains(.command) { mods.insert(.command) }
        if press.modifiers.contains(.shift) { mods.insert(.shift) }
        if press.modifiers.contains(.option) { mods.insert(.option) }
        if press.modifiers.contains(.control) { mods.insert(.control) }
        let k: KeyEquivalent.Key
        switch Int(scalar.value) {
        case NSBackspaceCharacter, NSDeleteCharacter: k = .backspace
        case NSDeleteFunctionKey: k = .forwardDelete
        case NSUpArrowFunctionKey: k = .up
        case NSDownArrowFunctionKey: k = .down
        case NSLeftArrowFunctionKey: k = .left
        case NSRightArrowFunctionKey: k = .right
        case NSCarriageReturnCharacter, NSEnterCharacter: k = .enter
        case 0x1B: k = .escape
        case NSTabCharacter: k = .tab
        default:
            guard press.key.count == 1, let c = press.key.first else { return nil }
            k = .character(c)
        }
        return KeyEquivalent(k, mods)
    }
}
