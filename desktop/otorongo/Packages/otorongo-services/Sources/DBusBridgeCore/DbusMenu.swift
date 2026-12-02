// SPDX-License-Identifier: BSD-2-Clause
//
// A Qt application's menus, read as our vocabulary (PHASE4 S7.Q). Adapted
// from ADE's QtMenus (AbyssBSD desktop/de/dbusmenus, 894c55a9^) with SALVAGE
// §3's fixes: every value is read as bytes, every count and depth is
// bounded, and what a hostile peer sends is refused or cut, never trusted.
// Pure: D-Bus values in, a `MenuBarModel` out.
//
// `com.canonical.dbusmenu`, as its published description gives it:
//
//   GetLayout(i parent, i depth, as properties) → (u revision, (ia{sv}av))
//       a node is (id, properties, children), each child a variant holding
//       a node; depth -1 is the whole tree; no property names is all of them
//   GetGroupProperties(ai ids, as names) → a(ia{sv})
//   AboutToShow(i id) → b needUpdate
//   Event(i id, s type, v data, u timestamp)
//   signals LayoutUpdated(u revision, i parent),
//           ItemsPropertiesUpdated(a(ia{sv}) updated, a(ias) removed)
//
// Properties used: label (`_` before a mnemonic, `__` a literal one),
// enabled, visible, type ("separator"), toggle-type ("checkmark"/"radio"),
// toggle-state (0, 1, -1 for mixed), shortcut (aas: a list of chords, each a
// list of key names) and children-display ("submenu").
//
// **Verbs are the menu path, not the item id.** dbusmenu ids are integers the
// application may renumber at will, so a verb made of one would change
// between a script reading the vocabulary and running it; `edit.undo` does
// not. The id is found again, by verb, from the copy at the moment of
// activation.

import DBusWire
@_spi(Otorongo) import OtoIPC

/// One dbusmenu item, with only the properties used.
struct DMNode: Equatable, Sendable {
    enum Toggle: Equatable, Sendable { case none, check, radio }

    var id: Int32
    var label: [UInt8] = []
    var enabled = true
    var visible = true
    var separator = false
    var toggle = Toggle.none
    var toggleState: Int32 = 0
    var shortcut: KeyEquivalent?
    var submenu = false
    var children: [DMNode] = []

    init(id: Int32) { self.id = id }

    /// A submenu that says so and shows nothing yet: dbusmenu's lazy menus,
    /// which fill in after `AboutToShow`.
    var isLazy: Bool { submenu && children.isEmpty }
}

enum DbusMenu {
    // MARK: limits, against a hostile menu

    static let maxDepth = 8
    static let maxNodes = 2000
    static let maxChildren = 512
    static let maxLabelBytes = 256
    /// The longest one component of a verb.
    static let maxSlugBytes = 24
    /// Properties a node's dictionary may carry before the rest is ignored.
    static let maxProperties = 64
    /// The names asked for, so a reply carries only what is used.
    static let wanted = ["label", "enabled", "visible", "type", "toggle-type", "toggle-state",
                         "shortcut", "children-display"]

    // MARK: reading properties

    /// Apply one property, or its absence (nil: the default), to `node`.
    /// Unknown names and values of the wrong type are ignored, as the
    /// specification says of properties it doesn't know.
    static func set(_ name: [UInt8], _ value: DBusValue?, on node: inout DMNode) {
        let v = value.map(unwrap)
        switch String(decoding: name, as: UTF8.self) {
        case "label":
            node.label = []
            if case .string(let s)? = v { node.label = s }
        case "enabled":
            node.enabled = true
            if case .boolean(let b)? = v { node.enabled = b }
        case "visible":
            node.visible = true
            if case .boolean(let b)? = v { node.visible = b }
        case "type":
            node.separator = false
            if case .string(let s)? = v { node.separator = s == Array("separator".utf8) }
        case "toggle-type":
            node.toggle = .none
            if case .string(let s)? = v {
                switch String(decoding: s, as: UTF8.self) {
                case "checkmark": node.toggle = .check
                case "radio": node.toggle = .radio
                default: break
                }
            }
        case "toggle-state":
            node.toggleState = 0
            if case .int32(let n)? = v { node.toggleState = n }
        case "shortcut":
            node.shortcut = v.flatMap(shortcut)
        case "children-display":
            node.submenu = false
            if case .string(let s)? = v { node.submenu = s == Array("submenu".utf8) }
        default:
            break
        }
    }

    private static func unwrap(_ v: DBusValue) -> DBusValue {
        var v = v
        var depth = 0
        while case .variant(let inner) = v, depth < 4 { v = inner; depth += 1 }
        return v
    }

    /// `a{sv}` onto `node`; false when it isn't that shape.
    static func apply(properties value: DBusValue, to node: inout DMNode) -> Bool {
        guard case .array(_, let entries) = value else { return false }
        for entry in entries.prefix(maxProperties) {
            guard case .dictEntry(.string(let key), let v) = entry else { return false }
            set(key, v, on: &node)
        }
        return true
    }

    // MARK: reading a layout

    /// `GetLayout`'s reply: the revision and the tree.
    static func layout(_ body: [DBusValue]) -> (revision: UInt32, root: DMNode)? {
        guard body.count == 2, case .uint32(let revision) = body[0] else { return nil }
        var budget = maxNodes
        guard let root = node(body[1], depth: 0, budget: &budget) else { return nil }
        return (revision, root)
    }

    /// `(ia{sv}av)`, or a variant holding it. Nil when it isn't one;
    /// children past the limits are left out.
    static func node(_ value: DBusValue, depth: Int, budget: inout Int) -> DMNode? {
        guard case .structure(let f) = unwrap(value), f.count == 3, case .int32(let id) = f[0],
              case .array(_, let kids) = f[2] else { return nil }
        var n = DMNode(id: id)
        guard apply(properties: f[1], to: &n) else { return nil }
        budget -= 1
        guard depth < maxDepth else { return n }
        for kid in kids.prefix(maxChildren) {
            guard budget > 0 else { break }
            guard let child = node(kid, depth: depth + 1, budget: &budget) else { return nil }
            n.children.append(child)
        }
        return n
    }

    /// `ItemsPropertiesUpdated`: the items' new properties, and the names
    /// of properties they no longer have.
    struct PropertyChanges {
        var updated: [(id: Int32, properties: DBusValue)] = []
        var removed: [(id: Int32, names: [[UInt8]])] = []
    }

    static func propertyChanges(_ body: [DBusValue]) -> PropertyChanges? {
        guard body.count == 2, case .array(_, let updated) = body[0], case .array(_, let removed) = body[1] else {
            return nil
        }
        var out = PropertyChanges()
        for u in updated.prefix(maxNodes) {
            guard case .structure(let f) = u, f.count == 2, case .int32(let id) = f[0] else { return nil }
            out.updated.append((id, f[1]))
        }
        for r in removed.prefix(maxNodes) {
            guard case .structure(let f) = r, f.count == 2, case .int32(let id) = f[0],
                  case .array(_, let names) = f[1] else { return nil }
            var list: [[UInt8]] = []
            for n in names.prefix(maxProperties) {
                guard case .string(let s) = n else { return nil }
                list.append(s)
            }
            out.removed.append((id, list))
        }
        return out
    }

    /// Whether `changes` changed anything of `root`.
    static func apply(_ changes: PropertyChanges, to root: inout DMNode) -> Bool {
        var changed = false
        func visit(_ n: inout DMNode) {
            let before = n
            for u in changes.updated where u.id == n.id { _ = apply(properties: u.properties, to: &n) }
            for r in changes.removed where r.id == n.id { for name in r.names { set(name, nil, on: &n) } }
            if n != before { changed = true }
            for i in n.children.indices { visit(&n.children[i]) }
        }
        visit(&root)
        return changed
    }

    /// The ids of submenus that say they have children and show none.
    static func lazySubmenus(_ n: DMNode) -> [Int32] {
        var out: [Int32] = []
        for c in n.children where c.visible {
            if c.isLazy { out.append(c.id) }
            out += lazySubmenus(c)
        }
        return out
    }

    // MARK: shortcuts

    /// `[["Control","Shift","Z"]]` as ⌃⇧Z: the first chord only (a
    /// multi-chord shortcut has no Mac spelling). Both `aas` and a list of
    /// one-field structs are read. **Control stays Control**: the
    /// application listens for Ctrl, and drawing it as ⌘ would show a key
    /// that does nothing.
    static func shortcut(_ v: DBusValue) -> KeyEquivalent? {
        guard case .array(_, let chords) = unwrap(v), let first = chords.first else { return nil }
        var chord = first
        if case .structure(let f) = chord, f.count == 1 { chord = f[0] }
        guard case .array(_, let parts) = chord, parts.count <= 8 else { return nil }
        var mods: KeyEquivalent.Modifiers = []
        var key: KeyEquivalent.Key?
        for p in parts {
            guard case .string(let s) = p else { return nil }
            switch String(decoding: s, as: UTF8.self) {
            case "Control", "Ctrl": mods.insert(.control)
            case "Shift": mods.insert(.shift)
            case "Alt": mods.insert(.option)
            case "Super", "Meta": mods.insert(.command)
            case "Backspace": key = .backspace
            case "Delete", "Del": key = .forwardDelete
            case "Up": key = .up
            case "Down": key = .down
            case "Left": key = .left
            case "Right": key = .right
            case "Return", "Enter": key = .enter
            case "Escape", "Esc": key = .escape
            case "Tab": key = .tab
            case "Space": key = .character(" ")
            default:
                guard s.count == 1, s[0] > 0x20, s[0] < 0x7F else { return nil }
                key = .character(Character(Unicode.Scalar(s[0])))
            }
        }
        return key.map { KeyEquivalent($0, mods) }
    }

    // MARK: the model

    struct Built: Equatable {
        var model: MenuBarModel
        /// Which dbusmenu id each verb is, right now.
        var ids: [String: Int32]
        /// The top-level submenus' ids, in the model's order after the
        /// application menu.
        var topLevel: [Int32]
        var enabled: [String: Bool]
    }

    /// The label as a person reads it: `_File` → `File`, `__` → `_`, cut
    /// at `maxLabelBytes` where a character starts. The same rule as GTK's.
    static func title(_ label: [UInt8]) -> String { GtkMenus.title(label) }

    /// A label as one component of a verb: letters (lowercased) and numbers
    /// of any script, runs of anything else one dash, cut where a character
    /// starts. Made from the label's scalars: the label was checked as UTF-8
    /// when it was read.
    static func slug(_ label: [UInt8]) -> String {
        var out = ""
        var dash = false
        for scalar in title(label).unicodeScalars {
            if scalar.properties.isAlphabetic || scalar.properties.numericType != nil {
                out += scalar.properties.lowercaseMapping
                dash = false
            } else if !dash, !out.isEmpty {
                out += "-"
                dash = true
            }
        }
        while out.hasSuffix("-") { out.removeLast() }
        var bytes = Array(out.utf8)
        if bytes.count > maxSlugBytes {
            var end = maxSlugBytes
            while end > 0, bytes[end] & 0xC0 == 0x80 { end -= 1 }
            bytes.removeSubrange(end...)
            out = String(decoding: bytes, as: UTF8.self)
            while out.hasSuffix("-") { out.removeLast() }
        }
        return out.isEmpty ? "item" : out
    }

    /// The application's menus: the application menu first (named for the
    /// application, empty: Qt exports none), then each top-level submenu.
    static func build(appName: String, root: DMNode) -> Built {
        var ids: [String: Int32] = [:]
        var enabled: [String: Bool] = [:]
        var commands = 0

        func items(_ n: DMNode, path: String) -> [MenuItem] {
            var out: [MenuItem] = []
            for c in n.children where c.visible {
                if c.separator {
                    if !out.isEmpty, out.last != .separator { out.append(.separator) }
                    continue
                }
                let here = path + "." + slug(c.label)
                if c.submenu || !c.children.isEmpty {
                    out.append(.submenu(Menu(title(c.label), items(c, path: here))))
                    continue
                }
                guard commands < maxNodes else { break }
                commands += 1
                var verb = here
                var k = 2
                while ids[verb] != nil { verb = "\(here)-\(k)"; k += 1 }
                ids[verb] = c.id
                enabled[verb] = c.enabled
                let t = title(c.label)
                let state: Command.State
                switch c.toggle {
                case .none: state = .off
                case .check, .radio: state = c.toggleState == 0 ? .off : (c.toggleState == 1 ? .on : .mixed)
                }
                out.append(.command(Command(verb, t, key: c.shortcut, summary: t, state: state)))
            }
            while out.last == .separator { out.removeLast() }
            return out
        }

        var menus = [Menu(appName, [])]
        var top: [Int32] = []
        for t in root.children where t.visible && (t.submenu || !t.children.isEmpty) && !t.separator {
            menus.append(Menu(title(t.label), items(t, path: slug(t.label))))
            top.append(t.id)
        }
        return Built(model: MenuBarModel(appName: appName, menus: menus), ids: ids, topLevel: top, enabled: enabled)
    }
}
