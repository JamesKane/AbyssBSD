// SPDX-License-Identifier: BSD-2-Clause
//
// One application's menus, as the bar holds them (PHASE4 S2.3): mirrored
// from MenuWire, brought up to date when the application says they changed,
// validated as one opens, and each choice sent back as its verb. One of these
// serves one menu address; when another application comes to the front the
// bar makes another, and this one's late replies are dropped.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC

@MainActor
package final class AppMenus {
    package let address: String
    /// "" until the application has described itself.
    package private(set) var appName = ""
    /// The mirrored menus, the application menu first; none until it has
    /// described itself. A menu is the same object for as long as its rows
    /// are the same, and a new one when they change.
    package private(set) var menus: [NSMenu] = []
    /// Titles, marks, enablement or the menus themselves changed.
    package var onChange: (() -> Void)?

    private let calls: any MenuCalls
    private var subscription: AnyObject?
    private var describing: AnyObject?
    private var validating: AnyObject?
    private var activations: [Int: AnyObject] = [:]
    private var lastActivation = 0
    private var describeInFlight = false
    private var describeAgain = false
    /// Which validation's reply is wanted.
    private var validation = 0
    private var isClosed = false

    package init(address: String, calls: any MenuCalls) {
        self.address = address
        self.calls = calls
    }

    /// Subscribe, then describe: in that order no change goes unheard.
    package func start() {
        subscription = calls.subscribe(address, ready: { [weak self] in self?.describe() },
                                       changed: { [weak self] in self?.describe() })
    }

    /// Stop: nothing more is heard. What was chosen has still been sent.
    package func close() {
        isClosed = true
        onChange = nil
        subscription = nil
        describing = nil
        validating = nil
        activations = [:]
    }

    /// One description at a time; a change heard meanwhile asks once more.
    private func describe() {
        guard !isClosed else { return }
        guard !describeInFlight else { describeAgain = true; return }
        describeInFlight = true
        describing = calls.describe(address) { [weak self] result in
            guard let self, !self.isClosed else { return }
            self.describeInFlight = false
            // After a failure the bar keeps what it had.
            if case .success(let described) = result { self.take(described.model, described.enablement) }
            if self.describeAgain {
                self.describeAgain = false
                self.describe()
            }
        }
    }

    private func take(_ model: MenuBarModel, _ enablement: [String: Enablement]) {
        var old = menus
        menus = model.menus.map { wanted in
            let same = old.firstIndex { $0.title == wanted.title && MenuMirror.matches($0, wanted) }
                ?? old.firstIndex { MenuMirror.matches($0, wanted) }
            guard let same else { return MenuMirror.make(wanted, enablement) }
            let menu = old.remove(at: same)
            MenuMirror.update(menu, to: wanted, enablement)
            return menu
        }
        appName = model.appName
        onChange?()
    }

    /// A menu is opening: it shows what is known at once, and this asks what
    /// can be chosen now.
    package func validate() {
        guard !isClosed else { return }
        // Never described (it didn't answer): ask again.
        guard !menus.isEmpty else { return describe() }
        validation += 1
        let wanted = validation
        validating = calls.validate(address) { [weak self] result in
            guard let self, !self.isClosed, wanted == self.validation,
                  case .success(let said) = result else { return }
            for menu in self.menus { MenuMirror.apply(said.enablement, said.states, to: menu) }
            self.onChange?()
        }
    }

    /// One of these menus is about to be shown, or has been put away: the
    /// application is told, so that it can fill it.
    package func show(_ menu: NSMenu, _ shown: Bool) {
        guard !isClosed, let index = menus.firstIndex(where: { $0 === menu }) ?? shownIndex.removeValue(
            forKey: ObjectIdentifier(menu)) else { return }
        if shown { shownIndex[ObjectIdentifier(menu)] = index }
        lastActivation += 1
        activations[lastActivation] = calls.show(address, menu: index, shown)
    }

    /// Where each menu shown was, for one whose rows have since changed.
    private var shownIndex: [ObjectIdentifier: Int] = [:]

    /// The item of these menus that a ⌘ key runs: the first enabled one with
    /// that equivalent, as AppKit would take it. `modifiers` as the shell
    /// protocol says them.
    package func item(keysym: UInt32, modifiers: UInt32) -> NSMenuItem? {
        guard let key = Self.key(keysym) else { return nil }
        var wanted: NSEvent.ModifierFlags = []
        if modifiers & 1 != 0 { wanted.insert(.shift) }
        if modifiers & 2 != 0 { wanted.insert(.control) }
        if modifiers & 4 != 0 { wanted.insert(.option) }
        if modifiers & 8 != 0 { wanted.insert(.command) }
        func search(_ menu: NSMenu) -> NSMenuItem? {
            for item in menu.items {
                if let sub = item.submenu {
                    if let found = search(sub) { return found }
                    continue
                }
                guard !item.keyEquivalent.isEmpty, item.keyEquivalent.lowercased() == key else { continue }
                var has = item.keyEquivalentModifierMask.intersection([.shift, .control, .option, .command])
                // A capital equivalent says Shift.
                if item.keyEquivalent != item.keyEquivalent.lowercased() { has.insert(.shift) }
                if has == wanted { return item.isEnabled ? item : nil }
            }
            return nil
        }
        return menus.lazy.compactMap(search).first
    }

    /// A keysym as a key equivalent spells it, in lower case.
    static func key(_ keysym: UInt32) -> String? {
        let scalar: Int? = switch keysym {
        case 0x20...0x7E, 0xA0...0xFF: Int(keysym)      // Latin-1 keysyms are their characters
        case 0xFF08: NSBackspaceCharacter
        case 0xFFFF: NSDeleteFunctionKey
        case 0xFF0D, 0xFF8D: 13
        case 0xFF1B: 0x1B
        case 0xFF51: NSLeftArrowFunctionKey
        case 0xFF52: NSUpArrowFunctionKey
        case 0xFF53: NSRightArrowFunctionKey
        case 0xFF54: NSDownArrowFunctionKey
        default: nil
        }
        return scalar.flatMap(UnicodeScalar.init).map { String(Character($0)).lowercased() }
    }

    /// Send the verb of `item`, one of these menus' items, to the
    /// application. False for anything else.
    @discardableResult
    package func choose(_ item: NSMenuItem) -> Bool {
        guard !isClosed, let verb = MenuMirror.verb(of: item), owns(item) else { return false }
        lastActivation += 1
        let n = lastActivation
        activations[n] = calls.activate(address, verb: verb) { [weak self] _ in self?.activations[n] = nil }
        return true
    }

    private func owns(_ item: NSMenuItem) -> Bool {
        var menu = item.menu
        while let up = menu?.supermenu { menu = up }
        return menus.contains { $0 === menu }
    }
}
