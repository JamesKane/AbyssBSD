// SPDX-License-Identifier: BSD-2-Clause
//
// A GTK application's menus, read as our vocabulary (PHASE4 S6.2). Adapted
// from ADE's GtkMenus (AbyssBSD desktop/de/dbusmenus, e329b0c2^). Pure: D-Bus
// values in, a `MenuBarModel` out, so every rule is tested without a socket.
//
// The two interfaces, as GLib documents them:
//
//   org.gtk.Menus    Start(au groups) → a(uuaa{sv}): each (group, menu, items)
//                    End(au groups)
//                    signal Changed(a(uuuuaa{sv})): (group, menu, position,
//                                    removed, added items)
//                    An item is a{sv}: "label", "action", "target", "accel",
//                    "hidden-when", and links ":section" and ":submenu", each
//                    a (uu) naming (group, menu).
//   org.gtk.Actions  DescribeAll() → a{s(bgav)}: name → (enabled, parameter
//                                    type, state: none or one)
//                    Activate(s name, av parameter, a{sv} platform data)
//                    signal Changed(as removed, a{sb} enabled,
//                                   a{sv} state, a{s(bgav)} added)
//
// What GTK does not give, said once so nobody hunts for it: a description
// (the summary is the label); argument types (a targeted item carries its
// value, and the bridge passes it; it never asks a script for one); key
// equivalents set with `set_accels_for_action`, which are not in the menu
// model, so only an item with an "accel" attribute shows one.

import DBusWire
@_spi(Otorongo) import OtoIPC

/// A menu of the model: `(group, menu)`.
struct MenuRef: Hashable, Sendable {
    let group: UInt32
    let menu: UInt32
}

/// One GMenu item.
struct GMenuItem: Equatable, Sendable {
    /// Attribute values, out of their variants.
    var attributes: [String: DBusValue] = [:]
    var section: MenuRef?
    var submenu: MenuRef?

    func text(_ key: String) -> [UInt8]? {
        if case .string(let s)? = attributes[key] { return s }
        return nil
    }
}

/// One GAction as `DescribeAll` says it.
struct GAction: Equatable, Sendable {
    var enabled: Bool
    /// The signature of the parameter it takes; empty for none.
    var parameterType: [UInt8]
    var state: DBusValue?
}

/// What a verb runs: an action of the application (`app`) or the window
/// (`win`), and the value a targeted item passes.
struct ActionTarget: Equatable, Sendable {
    let group: String
    let name: String
    let target: DBusValue?
    var key: String { group + "." + name }
}

enum GtkMenus {
    // MARK: limits, against a hostile model

    static let maxDepth = 8
    static let maxCommands = 2000
    static let maxItemsPerMenu = 512
    static let maxLabelBytes = 256
    static let maxActionBytes = 128
    /// A string target longer than this is named by number in its verb.
    static let maxTargetBytes = 128

    // MARK: reading replies and signals

    /// `aa{sv}`: the items of one menu. Nil when it isn't that shape.
    static func items(_ value: DBusValue) -> [GMenuItem]? {
        guard case .array(_, let rows) = value else { return nil }
        var out: [GMenuItem] = []
        for row in rows {
            guard case .array(_, let entries) = row else { return nil }
            var item = GMenuItem()
            for entry in entries {
                guard case .dictEntry(.string(let k), .variant(let v)) = entry else { return nil }
                let key = String(decoding: k, as: UTF8.self)
                switch key {
                case ":section": item.section = link(v)
                case ":submenu": item.submenu = link(v)
                default: item.attributes[key] = v
                }
            }
            out.append(item)
        }
        return out
    }

    private static func link(_ v: DBusValue) -> MenuRef? {
        guard case .structure(let f) = v, f.count == 2,
              case .uint32(let g) = f[0], case .uint32(let m) = f[1] else { return nil }
        return MenuRef(group: g, menu: m)
    }

    /// `Start`'s reply.
    static func startReply(_ body: [DBusValue]) -> [(MenuRef, [GMenuItem])]? {
        guard body.count == 1, case .array(_, let rows) = body[0] else { return nil }
        var out: [(MenuRef, [GMenuItem])] = []
        for row in rows {
            guard case .structure(let f) = row, f.count == 3, case .uint32(let g) = f[0],
                  case .uint32(let m) = f[1], let items = items(f[2]) else { return nil }
            out.append((MenuRef(group: g, menu: m), items))
        }
        return out
    }

    struct MenuChange: Equatable {
        let menu: MenuRef
        let position: Int
        let removed: Int
        let added: [GMenuItem]
    }

    /// `org.gtk.Menus.Changed`.
    static func menuChanges(_ body: [DBusValue]) -> [MenuChange]? {
        guard body.count == 1, case .array(_, let rows) = body[0] else { return nil }
        var out: [MenuChange] = []
        for row in rows {
            guard case .structure(let f) = row, f.count == 5, case .uint32(let g) = f[0],
                  case .uint32(let m) = f[1], case .uint32(let position) = f[2],
                  case .uint32(let removed) = f[3], let added = items(f[4]) else { return nil }
            out.append(MenuChange(menu: MenuRef(group: g, menu: m), position: Int(position),
                                  removed: Int(removed), added: added))
        }
        return out
    }

    /// Applies `change` to `items`; false when it doesn't fit them, which
    /// means the copy is stale and must be read again.
    static func apply(_ change: MenuChange, to items: inout [GMenuItem]) -> Bool {
        guard change.position <= items.count, change.removed <= items.count - change.position,
              items.count - change.removed + change.added.count <= maxItemsPerMenu else { return false }
        items.replaceSubrange(change.position..<change.position + change.removed, with: change.added)
        return true
    }

    private static func action(_ value: DBusValue) -> GAction? {
        guard case .structure(let f) = value, f.count == 3, case .boolean(let enabled) = f[0],
              case .signature(let type) = f[1], case .array(_, let states) = f[2], states.count <= 1 else { return nil }
        var state: DBusValue?
        if case .variant(let s)? = states.first { state = s }
        return GAction(enabled: enabled, parameterType: type, state: state)
    }

    /// `DescribeAll`'s reply: name → action.
    static func describeAll(_ body: [DBusValue]) -> [String: GAction]? {
        guard body.count == 1, case .array(_, let rows) = body[0] else { return nil }
        var out: [String: GAction] = [:]
        for row in rows {
            guard case .dictEntry(.string(let name), let v) = row, let a = action(v) else { return nil }
            out[String(decoding: name, as: UTF8.self)] = a
        }
        return out
    }

    struct ActionChanges: Equatable {
        var removed: [String] = []
        var enabled: [String: Bool] = [:]
        var state: [String: DBusValue] = [:]
        var added: [String: GAction] = [:]
    }

    /// `org.gtk.Actions.Changed`.
    static func actionChanges(_ body: [DBusValue]) -> ActionChanges? {
        guard body.count == 4, case .array(_, let removed) = body[0], case .array(_, let enabled) = body[1],
              case .array(_, let states) = body[2], case .array(_, let added) = body[3] else { return nil }
        var out = ActionChanges()
        for r in removed {
            guard case .string(let n) = r else { return nil }
            out.removed.append(String(decoding: n, as: UTF8.self))
        }
        for e in enabled {
            guard case .dictEntry(.string(let n), .boolean(let b)) = e else { return nil }
            out.enabled[String(decoding: n, as: UTF8.self)] = b
        }
        for s in states {
            guard case .dictEntry(.string(let n), .variant(let v)) = s else { return nil }
            out.state[String(decoding: n, as: UTF8.self)] = v
        }
        for a in added {
            guard case .dictEntry(.string(let n), let v) = a, let action = action(v) else { return nil }
            out.added[String(decoding: n, as: UTF8.self)] = action
        }
        return out
    }

    /// Applies `changes` to the actions of `group` (`app` or `win`), which
    /// `actions` holds under `group.name`.
    static func apply(_ changes: ActionChanges, group: String, to actions: inout [String: GAction]) {
        for n in changes.removed { actions[group + "." + n] = nil }
        for (n, a) in changes.added { actions[group + "." + n] = a }
        for (n, b) in changes.enabled { actions[group + "." + n]?.enabled = b }
        for (n, s) in changes.state { actions[group + "." + n]?.state = s }
    }

    // MARK: text

    /// A GTK label as a person reads it: `_File` → `File`, `__` → `_`. On
    /// bytes; at most `maxLabelBytes` of them, cut where a character starts.
    static func title(_ label: [UInt8]) -> String {
        var out: [UInt8] = []
        var underscore = false
        for b in label {
            if b == UInt8(ascii: "_") && !underscore {
                underscore = true
                continue
            }
            underscore = false
            out.append(b)
        }
        if out.count > maxLabelBytes {
            var end = maxLabelBytes
            while end > 0, out[end] & 0xC0 == 0x80 { end -= 1 }
            out.removeSubrange(end...)
        }
        return String(decoding: out, as: UTF8.self)
    }

    private static let keyNames: [(String, KeyEquivalent.Key)] = [
        ("backspace", .backspace), ("delete", .forwardDelete), ("up", .up), ("down", .down),
        ("left", .left), ("right", .right), ("return", .enter), ("escape", .escape), ("tab", .tab),
        ("plus", .character("+")), ("minus", .character("-")), ("equal", .character("=")),
        ("comma", .character(",")), ("period", .character(".")), ("slash", .character("/")),
        ("question", .character("?")), ("space", .character(" ")),
    ]

    /// A GTK accelerator (`<Primary>q`, `<Control><Shift>n`) as a key
    /// equivalent, or nil for one we can't spell. `<Primary>` is ⌘: it is
    /// GTK's word for the platform's command key. Read as bytes.
    static func accel(_ s: [UInt8]) -> KeyEquivalent? {
        var mods: KeyEquivalent.Modifiers = []
        var rest = s[...]
        while rest.first == UInt8(ascii: "<") {
            guard let close = rest.firstIndex(of: UInt8(ascii: ">")) else { return nil }
            let name = lower(rest[rest.index(after: rest.startIndex)..<close])
            switch name {
            case "primary", "meta", "super": mods.insert(.command)
            case "control", "ctrl", "ctl": mods.insert(.control)
            case "shift", "shft": mods.insert(.shift)
            case "alt", "mod1": mods.insert(.option)
            default: return nil
            }
            rest = rest[rest.index(after: close)...]
        }
        let name = lower(rest)
        if let named = keyNames.first(where: { $0.0 == name }) { return KeyEquivalent(named.1, mods) }
        guard rest.count == 1, let c = rest.first, c > 0x20, c < 0x7F else { return nil }
        return KeyEquivalent(.character(Character(Unicode.Scalar(c))), mods)
    }

    private static func lower(_ bytes: ArraySlice<UInt8>) -> String {
        String(decoding: bytes.map { $0 >= 0x41 && $0 <= 0x5A ? $0 + 0x20 : $0 }, as: UTF8.self)
    }

    // MARK: the model

    struct Built {
        var model: MenuBarModel
        /// What each command's verb runs.
        var verbs: [String: ActionTarget]
    }

    /// The application's menus: the app menu first (named for the
    /// application, empty when it exported none), then the menubar's
    /// top-level submenus. `actions` decides marks and what is hidden.
    static func build(appName: String, menubar: [MenuRef: [GMenuItem]], appMenu: [MenuRef: [GMenuItem]],
                      actions: [String: GAction]) -> Built {
        var builder = Builder(actions: actions)
        let root = MenuRef(group: 0, menu: 0)
        var menus = [Menu(appName, builder.items(root, in: appMenu, depth: 0))]
        for case .submenu(let m) in builder.items(root, in: menubar, depth: 0) { menus.append(m) }
        return Built(model: MenuBarModel(appName: appName, menus: menus), verbs: builder.verbs)
    }

    private struct Builder {
        let actions: [String: GAction]
        var verbs: [String: ActionTarget] = [:]
        var commands = 0
        /// How many verbs each targeted action has had, for those whose
        /// target isn't a string.
        var ordinals: [String: Int] = [:]

        init(actions: [String: GAction]) { self.actions = actions }

        /// The menu `ref`, flattened: sections inline between separators,
        /// submenus as submenus, items as commands.
        mutating func items(_ ref: MenuRef, in tree: [MenuRef: [GMenuItem]], depth: Int) -> [MenuItem] {
            guard depth < GtkMenus.maxDepth, let source = tree[ref] else { return [] }
            var out: [MenuItem] = []
            for item in source.prefix(GtkMenus.maxItemsPerMenu) {
                guard commands < GtkMenus.maxCommands else { break }
                if let section = item.section {
                    let inner = items(section, in: tree, depth: depth + 1)
                    guard !inner.isEmpty else { continue }
                    if !out.isEmpty, out.last != .separator { out.append(.separator) }
                    out += inner
                    out.append(.separator)
                } else if let sub = item.submenu {
                    let title = GtkMenus.title(item.text("label") ?? [])
                    out.append(.submenu(Menu(title, items(sub, in: tree, depth: depth + 1))))
                } else if let command = command(item) {
                    out.append(.command(command))
                }
            }
            while out.first == .separator { out.removeFirst() }
            while out.last == .separator { out.removeLast() }
            return out
        }

        mutating func command(_ item: GMenuItem) -> Command? {
            // A GAction's name is short; a long one is hostile, and a verb
            // made of it would swell `describe` past what MenuWire carries.
            guard let actionBytes = item.text("action"), actionBytes.count <= GtkMenus.maxActionBytes else {
                return nil
            }
            let action = String(decoding: actionBytes, as: UTF8.self)
            let known = actions[action]
            switch item.text("hidden-when").map({ String(decoding: $0, as: UTF8.self) }) {
            case "action-missing"? where known == nil: return nil
            case "action-disabled"? where known?.enabled != true: return nil
            default: break
            }
            commands += 1
            let target = item.attributes["target"]
            var verb = action
            if let target {
                if case .string(let s) = target, s.count <= GtkMenus.maxTargetBytes {
                    verb += "::" + String(decoding: s, as: UTF8.self)
                } else {
                    ordinals[action, default: 0] += 1
                    verb += "#\(ordinals[action]!)"
                }
            }
            if let dot = actionBytes.firstIndex(of: UInt8(ascii: ".")) {
                let group = String(decoding: actionBytes[..<dot], as: UTF8.self)
                let name = String(decoding: actionBytes[(dot + 1)...], as: UTF8.self)
                if group == "app" || group == "win", !name.isEmpty {
                    verbs[verb] = ActionTarget(group: group, name: name, target: target)
                }
            }
            let title = GtkMenus.title(item.text("label") ?? actionBytes)
            return Command(verb, title, key: item.text("accel").flatMap(GtkMenus.accel),
                           summary: title, state: state(known, target))
        }

        /// A boolean state with no target is a check box; a target is a
        /// radio item, on when the state is its value.
        func state(_ action: GAction?, _ target: DBusValue?) -> Command.State {
            guard let state = action?.state else { return .off }
            if let target { return state == target ? .on : .off }
            if case .boolean(true) = state { return .on }
            return .off
        }
    }

    /// Whether the command `verb` can run, given the actions.
    static func enablement(_ verb: String, _ built: Built, actions: [String: GAction],
                           hasWindowPath: Bool, hasApplicationPath: Bool) -> Enablement {
        guard let target = built.verbs[verb] else {
            return .disabled("not an action of the application or its window")
        }
        if target.group == "win" && !hasWindowPath { return .disabled("the window exports no actions") }
        if target.group == "app" && !hasApplicationPath { return .disabled("the application exports no actions") }
        guard let action = actions[target.key] else { return .disabled("the application has no action \(target.key)") }
        guard action.enabled else { return .disabled("the application has disabled it") }
        // The parameter the action takes must be the one the item carries.
        let carried: [UInt8] = target.target.flatMap { try? $0.signature() } ?? []
        guard carried == action.parameterType else {
            return .disabled("the menu item doesn't carry what the action takes")
        }
        return .enabled
    }
}
