// SPDX-License-Identifier: BSD-2-Clause
//
// The application's service over MenuWire (PHASE3 P3.6, SERVICES-IPC-BUNDLES
// §4), which every launched application has, with a main menu or without: it
// takes quit and reopen, and publishes the main menu: the menu bar (SystemUIServer, Phase 4) and scripts (`otomenu`) ask
// the application itself what its menus are, whether each item can be
// chosen now, and to choose one, over a MenuWire service named
// `menus.<bundle id>.<pid>`, checked in with `bootstrapd` (or listening in
// the runtime directory when there is none). Each window tells the
// WindowServer that name through `otorongo-menu-v1`, so the bar knows whom
// to ask when the window comes to the front.
//
// Every item is a command whose verb is its action's selector name, with
// `#2`, `#3`… for further items sharing it. **A verb stays on its item**: a
// bar chooses what it described, however the menus have changed since, and
// the verb of an item that has gone chooses nothing. Validation is the item's
// own (`validateMenuItem(_:)` through the responder chain), asked once for
// each item, and choosing one sends its action through
// `NSApplication.sendAction`, as a click in the menu would. Changes are pushed
// once per turn of the run loop.

@_spi(Otorongo) internal import OtoIPC

@MainActor
final class MenuExport: MenuProvider {
    let app: NSApplication
    private var service: MenuService?
    private var source: (any DispatchSourceRead)?
    /// Watches of the connections still to send a request, by their id.
    private var waiting: [UInt64: any DispatchSourceRead] = [:]
    private let queue = DispatchQueue(label: "org.otorongo.menus")
    private(set) var changePending = false
    /// verb → the item it stands for, rebuilt with the model.
    private var items: [String: NSMenuItem] = [:]
    private var model: MenuBarModel?
    /// The `NSMenu` of each of the vocabulary's menus, in its order.
    private var topMenus: [NSMenu] = []
    private var verbs = VerbBook()

    init(app: NSApplication) { self.app = app }

    /// The name the menus are published under, once they are.
    var address: String? { service?.name }

    /// Publish (when a main menu is first set, or at the end of launching). Nil if no service could
    /// be made; the menus then work through key equivalents only.
    func publish() {
        guard service == nil else { return }
        let bundle = Bundle.main.bundleIdentifier ?? ProcessInfo.processInfo.processName
        let name = MenuWire.serviceName(app: bundle, pid: getpid())
        guard let s = try? MenuService(name: name, provider: self) else { return }
        service = s
        source = watch(s.fd)
    }

    /// Serve the requests on the run loop that runs AppKit's main-actor code.
    /// Not a main-queue source: that loop is not the main queue's once
    /// `dispatchMain()` has run (an async main, a test runner), and a
    /// main-queue block cannot run while main-actor code is busy turning the
    /// loop. The source fires on its own queue, stops until served, and asks
    /// the loop with a zero-delay timer, which wakes a sleeping loop
    /// (`_onNextLoopTurn`). `closing` is a descriptor the source owns.
    private func watch(_ fd: Int32, closing: Bool = false) -> any DispatchSourceRead {
        nonisolated(unsafe) let loop = RunLoop.current   // CFRunLoop takes timers from any thread
        let box = SourceBox(self)
        let src = DispatchSource.makeReadSource(fileDescriptor: fd, queue: queue)
        box.source = src
        src.setEventHandler { @Sendable in
            guard let src = box.source else { return }
            src.suspend()
            unsafe loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { box.export?.serve() }
                box.source?.resume()
            }, forMode: .common)
        }
        if closing { src.setCancelHandler { @Sendable in close(fd) } }
        src.resume()
        return src
    }

    private func serve() {
        guard let service else { return }
        service.serviceReadable()
        // A client whose request has not arrived is watched until it does.
        // The watch has a duplicate of the descriptor: the service may close
        // its own while the watch is still being cancelled.
        let now = service.waitingConnections
        for (id, src) in waiting where !now.contains(where: { $0.id == id }) {
            src.cancel()
            waiting[id] = nil
        }
        for c in now where waiting[c.id] == nil {
            let copy = fcntl(c.fd, F_DUPFD_CLOEXEC, 0)
            if copy >= 0 { waiting[c.id] = watch(copy, closing: true) }
        }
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
        for src in waiting.values { src.cancel() }
        waiting = [:]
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
            // A modal window has the application: the bar's commands wait.
            if app.modalWindow != nil { return .disabled("a dialog is open") }
            // This item only: `NSMenu.update()` would ask every item of its
            // menu again for each command.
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
            if app.modalWindow != nil { return .refused("a dialog is open") }
            guard app.target(forAction: action, to: item.target, from: item) != nil else {
                return .refused("nothing handles \(action)")
            }
            // On a turn of the loop, as `applicationQuit` does: the action
            // may run a modal loop, which a block of the main queue can't
            // (it would never see the queue's work, and this request would
            // wait for the dialog to end).
            _onNextLoopTurn { [app] in
                // Another command's dialog may have come up since.
                guard app.modalWindow == nil else { return }
                _ = app.sendAction(action, to: item.target, from: item)
                // No event of ours ends with it, to validate toolbars by.
                app.updateWindows()
            }
            return .ok(nil)
        }
    }

    nonisolated func applicationQuit() -> CommandResult {
        MainActor.assumeIsolated {
            // Answered first: quitting ends the process.
            _onNextLoopTurn { [app] in app.terminate(nil) }
            return .ok(nil)
        }
    }

    nonisolated func applicationOpen(_ files: [String]) -> CommandResult {
        // In the request, as an action is: the answer is what the delegate
        // said, and a sender that waits for it learns of a refusal. The
        // cost: this is a block of the main queue, so a delegate that runs a
        // modal loop in `application(_:open:)` blocks it (a nested run loop
        // there never sees main-queue work, `_onNextLoopTurn`'s note) and
        // the sender waits out its own timeout. The Finder's doesn't; one
        // that does should put the loop off a turn of its own.
        MainActor.assumeIsolated { app._open(files.map { URL(fileURLWithPath: $0) }) }
    }

    nonisolated func applicationService(_ request: ServiceWire.Request) -> ServiceWire.Result {
        // In the request, as `applicationOpen` is: the sender waits for the
        // provider and takes its pasteboard back.
        MainActor.assumeIsolated { app._provideService(request) }
    }

    nonisolated func applicationReopen() -> CommandResult {
        MainActor.assumeIsolated {
            _onNextLoopTurn { [app] in app._reopen() }
            return .ok(nil)
        }
    }

    // MARK: The Dock tile's menu (`applicationDockMenu(_:)`)

    /// The items of the menu last given to the Dock, by verb. A verb is
    /// `dock.N` in the menu's order and belongs to that request only.
    private var dockItems: [String: NSMenuItem] = [:]
    /// Kept: an item's `menu` is weak, and its validation asks the menu.
    private var dockMenu: NSMenu?

    nonisolated func applicationDockMenu() -> Menu? {
        MainActor.assumeIsolated {
            dockItems = [:]
            dockMenu = app.delegate?.applicationDockMenu(app)
            guard let source = dockMenu, !source.items.isEmpty else { return nil }
            var n = 0
            @MainActor func menu(_ title: String, _ m: NSMenu, depth: Int) -> Menu {
                var out: [MenuItem] = []
                for i in m.items where !i.isHidden {
                    if i.isSeparatorItem { out.append(.separator); continue }
                    if let sub = i.submenu {
                        // Nested no deeper than a Dock menu is drawn.
                        if depth < 3 { out.append(.submenu(menu(i.title, sub, depth: depth + 1))) }
                        continue
                    }
                    let verb = "dock.\(n)"
                    n += 1
                    dockItems[verb] = i
                    out.append(.command(Command(verb, i.title, summary: i.title, state: Self.mark(i.state),
                                                image: i.image.flatMap(Self.picture))))
                }
                return Menu(title, out)
            }
            return menu(source.title, source, depth: 1)
        }
    }

    nonisolated func applicationDockValidate(_ command: Command) -> Enablement {
        MainActor.assumeIsolated {
            guard let item = dockItems[command.verb] else { return .disabled("no such item") }
            if app.modalWindow != nil { return .disabled("a dialog is open") }
            let ok = item.menu?.autoenablesItems == false ? item.isEnabled : item._validated()
            return ok ? .enabled : .disabled("\(item.title) is not available now")
        }
    }

    nonisolated func applicationDockPerform(verb: String) -> CommandResult {
        MainActor.assumeIsolated {
            guard let item = dockItems[verb] else { return .refused("that item is no longer in the menu") }
            guard let action = item.action else { return .refused("\(item.title) does nothing") }
            if app.modalWindow != nil { return .refused("a dialog is open") }
            guard item.isEnabled else { return .refused("\(item.title) is not available now") }
            guard app.target(forAction: action, to: item.target, from: item) != nil else {
                return .refused("nothing handles \(action)")
            }
            // On a turn of the loop, as `menuPerform` does.
            _onNextLoopTurn { [app] in
                guard app.modalWindow == nil else { return }
                _ = app.sendAction(action, to: item.target, from: item)
                app.updateWindows()
            }
            return .ok(nil)
        }
    }

    nonisolated func menu(_ index: Int, willBeShown shown: Bool) {
        MainActor.assumeIsolated {
            _ = currentModel()
            guard index >= 0, index < topMenus.count else { return }
            if shown { topMenus[index]._willShowInBar() } else { topMenus[index]._didClose() }
        }
    }

    // MARK: The vocabulary

    func currentModel() -> MenuBarModel {
        if let m = model { return m }
        items = [:]
        // The items to be exported, in menu order; and every item the main
        // menu holds, hidden ones included, which keep their verbs.
        var exported: [NSMenuItem] = []
        var held: Set<ObjectIdentifier> = []
        func collect(_ m: NSMenu, shown: Bool) {
            for i in m.items {
                held.insert(ObjectIdentifier(i))
                let visible = shown && !i.isHidden
                if let sub = i.submenu { collect(sub, shown: visible) }
                else if visible && !i.isSeparatorItem { exported.append(i) }
            }
        }
        let tops = app.mainMenu?.items ?? []
        for top in tops {
            held.insert(ObjectIdentifier(top))
            if let sub = top.submenu { collect(sub, shown: !top.isHidden) }
        }
        let assigned = verbs.assign(exported, held: held)
        func menu(_ title: String, _ m: NSMenu) -> Menu {
            var out: [MenuItem] = []
            for i in m.items where !i.isHidden {
                if i.isSeparatorItem { out.append(.separator); continue }
                if let sub = i.submenu { out.append(.submenu(menu(i.title, sub))); continue }
                guard let v = assigned[ObjectIdentifier(i)] else { continue }
                items[v] = i
                out.append(.command(Command(v, i.title, key: Self.key(i), summary: i.title,
                                            state: Self.mark(i.state), image: i.image.flatMap(Self.picture))))
            }
            return Menu(title, out)
        }
        var menus: [Menu] = []
        topMenus = []
        for top in tops where !top.isHidden {
            guard let sub = top.submenu else { continue }
            topMenus.append(sub)
            menus.append(menu(sub.title.isEmpty ? top.title : sub.title, sub))
        }
        let name = (Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String)
            ?? ProcessInfo.processInfo.processName
        let m = MenuBarModel(appName: name, menus: menus)
        model = m
        return m
    }

    /// An item's image as the bar draws it: fitted to a menu item's square,
    /// at two pixels a point. (A submenu's own item sends none.)
    static func picture(_ image: NSImage) -> MenuExtraImage? {
        let size = image.size, most = CGFloat(MenuWire.maxImagePoints), scale = 2
        guard size.width > 0, size.height > 0 else { return nil }
        let fit = min(1, most / size.width, most / size.height)
        let points = NSSize(width: size.width * fit, height: size.height * fit)
        let width = max(1, Int((points.width * CGFloat(scale)).rounded()))
        let height = max(1, Int((points.height * CGFloat(scale)).rounded()))
        guard let c = unsafe CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                bytesPerRow: width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue),
              let data = unsafe c.data else { return nil }
        c.clear(CGRect(x: 0, y: 0, width: width, height: height))
        c.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
        let previous = NSGraphicsContext.current
        NSGraphicsContext.current = NSGraphicsContext(cgContext: c, flipped: false)
        image.draw(in: NSRect(origin: .zero, size: points), from: .zero, operation: .sourceOver, fraction: 1)
        NSGraphicsContext.current = previous
        let pixels = unsafe Array(UnsafeBufferPointer(start: data.assumingMemoryBound(to: UInt8.self),
                                               count: width * height * 4))
        return MenuExtraImage(width: width, height: height, scale: scale, pixels: pixels)
    }

    static func mark(_ state: NSControlStateValue) -> Command.State {
        state == .on ? .on : state == .mixed ? .mixed : .off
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

/// Which verb belongs to which item, across rebuilds of the model.
///
/// An item keeps its verb for as long as its action and target stay what they
/// were, and has it again if they come back (an item that toggles between two
/// actions has two verbs). A new item gets a verb no item has had, with one
/// exception, for the application that rebuilds a menu, so that a script's
/// `copy:` goes on meaning Copy. An item that has left the menus passes its
/// verb to a new one only if its action has only ever had that verb, only one
/// item has the action now, and the two cannot be told apart (target, title
/// and tag, and neither stands for a `representedObject`). An action shared by
/// several items, as a list of windows or recent files shares one, never
/// passes a verb on: items there can look alike and mean different things.
@MainActor
private struct VerbBook {
    private struct Entry {
        weak var item: NSMenuItem?
        weak var target: AnyObject?
        let hasTarget: Bool
        let action: String
        var title: String
        var tag: Int
        var standsForObject: Bool

        @MainActor func hasTargetAndAction(of i: NSMenuItem) -> Bool {
            action == VerbBook.base(i) && hasTarget == (i.target != nil) && target === i.target
        }
    }

    private var entries: [String: Entry] = [:]
    private var verbOfItem: [ObjectIdentifier: String] = [:]
    /// How many verbs each action has been given; only ever rises.
    private var issued: [String: Int] = [:]

    static func base(_ item: NSMenuItem) -> String { item.action?.name ?? "item" }

    mutating func assign(_ items: [NSMenuItem], held: Set<ObjectIdentifier>) -> [ObjectIdentifier: String] {
        var out: [ObjectIdentifier: String] = [:]
        var taken: Set<String> = []
        // Items that have their verb already. (The entry is checked to be
        // this item's: an identifier is reused once an object is gone.)
        for i in items {
            let id = ObjectIdentifier(i)
            guard let v = verbOfItem[id], let e = entries[v], e.item === i, e.hasTargetAndAction(of: i) else { continue }
            out[id] = v
            taken.insert(v)
        }
        // Items back to an action and target they had before.
        var former: [ObjectIdentifier: [String]] = [:]
        for (v, e) in entries where !taken.contains(v) {
            if let i = e.item { former[ObjectIdentifier(i), default: []].append(v) }
        }
        for i in items where out[ObjectIdentifier(i)] == nil {
            let id = ObjectIdentifier(i)
            guard let v = former[id]?.first(where: { entries[$0]!.hasTargetAndAction(of: i) }) else { continue }
            out[id] = v
            taken.insert(v)
        }
        // The verbs that may pass to a new item: see above.
        var sharing: [String: Int] = [:]
        for i in items { sharing[VerbBook.base(i), default: 0] += 1 }
        var free: [String: String] = [:]
        for (v, e) in entries where !taken.contains(v) {
            if let old = e.item, held.contains(ObjectIdentifier(old)) { continue }
            if issued[e.action] != 1 || e.standsForObject || e.item?.representedObject != nil
                || (e.hasTarget && e.target == nil) {
                if e.item == nil { entries[v] = nil }   // nothing can take it
                continue
            }
            free[e.action] = v
        }
        for i in items where out[ObjectIdentifier(i)] == nil {
            let base = VerbBook.base(i)
            if sharing[base] == 1, i.representedObject == nil, let v = free[base], let e = entries[v],
               e.title == i.title, e.tag == i.tag, e.hasTargetAndAction(of: i) {
                out[ObjectIdentifier(i)] = v
            } else {
                issued[base, default: 0] += 1
                let n = issued[base]!
                out[ObjectIdentifier(i)] = n == 1 ? base : "\(base)#\(n)"
            }
        }
        var next: [ObjectIdentifier: String] = [:]
        for (id, v) in verbOfItem where held.contains(id) { next[id] = v }   // hidden items keep theirs
        for i in items {
            let id = ObjectIdentifier(i), v = out[id]!
            let base = VerbBook.base(i)
            entries[v] = Entry(item: i, target: i.target, hasTarget: i.target != nil, action: base,
                               title: i.title, tag: i.tag,
                               standsForObject: i.representedObject != nil)
            next[id] = v
        }
        verbOfItem = next
        return out
    }
}
