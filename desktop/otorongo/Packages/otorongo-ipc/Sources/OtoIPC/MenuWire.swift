// SPDX-License-Identifier: BSD-2-Clause
//
// MenuWire: an application's vocabulary on the control plane (PHASE3 P3.7,
// SERVICES-IPC-BUNDLES §4). Imported from ADE's MenuWire (AbyssBSD
// desktop/de/menuwire/Wire.swift, 381a0bc4), relicensed BSD-2-Clause by the
// owner. Changes: names go through `bootstrapd` (Bootstrap.swift); the D-Bus
// `target` is gone; key names and slugs are read as bytes; packing throws.
//
// Four methods (`method` in, `ok` + `error` out):
//
//   describe   → the whole vocabulary: menus, and per command its verb, title,
//                keys, arguments, a sentence of description and whether it can
//                run now.
//   validate   → enablement only, for every command: what a menu asks as it
//                opens.
//   activate   → run one verb with typed arguments, and get a result back:
//                `ok` with an optional value, or `refused` with a reason.
//   subscribe  → keep the connection; `changed` is pushed down it when the
//                vocabulary changes.
//
// `Msg` is flat and a menu is a tree, so a subtree travels as a packed `Msg`
// in a `.bytes` field and a list as a `Msg` whose fields are "0", "1", ….

@_spi(Otorongo)
public enum MenuWire {
    /// The name an application's menus are published under:
    /// `menus.<app>.<pid>`, a per-process name (Bootstrap.swift). `app` is a
    /// bundle identifier or a name; it is lower-cased and every byte outside
    /// [a-z0-9.-] becomes "-".
    public static func serviceName(app: String, pid: Int32) -> String {
        "menus.\(slug(app)).\(pid)"
    }

    public static let servicePrefix = "menus."

    static func slug(_ app: String) -> String {
        var out: [UInt8] = []
        for c in app.utf8 {
            switch c {
            case 0x41...0x5A: out.append(c + 0x20)
            case 0x61...0x7A, 0x30...0x39, 0x2E, 0x2D: out.append(c)
            default: out.append(0x2D)
            }
        }
        while out.first == 0x2E { out.removeFirst() }
        while out.last == 0x2E { out.removeLast() }
        return out.isEmpty ? "app" : String(decoding: out, as: UTF8.self)
    }

    // MARK: lists and nesting

    static func packList(_ items: [Msg]) throws(IPCError) -> [UInt8] {
        var m = Msg()
        for (i, item) in items.enumerated() { m.set(String(i), bytes: try item.pack()) }
        return try m.pack()
    }

    static func unpackList(_ bytes: [UInt8]?) throws(IPCError) -> [Msg] {
        guard let bytes else { return [] }
        let m = try Msg.unpack(bytes)
        var out: [Msg] = []
        var i = 0
        while let b = m.bytes(String(i)) {
            out.append(try Msg.unpack(b))
            i += 1
        }
        return out
    }

    // MARK: key equivalents

    static func encode(_ k: KeyEquivalent) -> Msg {
        var m = Msg()
        m.set("mods", UInt64(k.modifiers.rawValue))
        m.set("key", keyName(k.key))
        m.set("display", k.display)   // for a reader that will not parse keys
        return m
    }

    static func decodeKey(_ m: Msg) throws(IPCError) -> KeyEquivalent {
        guard let name = m.string("key"), let key = key(named: name) else {
            throw .malformed("key equivalent with no key")
        }
        return KeyEquivalent(key, .init(rawValue: UInt8(truncatingIfNeeded: m.uint64("mods") ?? 0)))
    }

    static func keyName(_ k: KeyEquivalent.Key) -> String {
        switch k {
        case .character(let c): return "char:" + String(c)
        case .backspace:        return "backspace"
        case .forwardDelete:    return "forward-delete"
        case .up:               return "up"
        case .down:             return "down"
        case .left:             return "left"
        case .right:            return "right"
        case .enter:            return "enter"
        case .escape:           return "escape"
        case .tab:              return "tab"
        }
    }

    /// A key from its wire name, read as bytes: `char:` and exactly one
    /// character, or one of the named keys.
    static func key(named s: String) -> KeyEquivalent.Key? {
        let b = Array(s.utf8), tag = Array("char:".utf8)
        if b.starts(with: tag) {
            let rest = String(decoding: b.dropFirst(tag.count), as: UTF8.self)
            return rest.count == 1 ? .character(rest.first!) : nil
        }
        switch s {
        case "backspace":      return .backspace
        case "forward-delete": return .forwardDelete
        case "up":             return .up
        case "down":           return .down
        case "left":           return .left
        case "right":          return .right
        case "enter":          return .enter
        case "escape":         return .escape
        case "tab":            return .tab
        default:               return nil
        }
    }

    // MARK: commands and menus

    static func encode(_ c: Command, enablement: Enablement?) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("kind", "command")
        m.set("verb", c.verb)
        m.set("title", c.title)
        m.set("summary", c.summary)
        if c.writes { m.set("writes", true) }
        if let k = c.key { m.set("key", bytes: try encode(k).pack()) }
        if !c.alternateKeys.isEmpty {
            m.set("alternates", bytes: try packList(c.alternateKeys.map(encode)))
        }
        if !c.arguments.isEmpty {
            m.set("arguments", bytes: try packList(c.arguments.map { a in
                var am = Msg()
                am.set("name", a.name)
                am.set("type", a.type.rawValue)
                am.set("summary", a.summary)
                return am
            }))
        }
        if let e = enablement { set(e, into: &m) }
        return m
    }

    static func set(_ e: Enablement, into m: inout Msg) {
        switch e {
        case .enabled:
            m.set("enabled", true)
        case .disabled(let why):
            m.set("enabled", false)
            m.set("reason", why)
        }
    }

    static func enablement(_ m: Msg) -> Enablement? {
        guard let on = m.bool("enabled") else { return nil }
        return on ? .enabled : .disabled(m.string("reason") ?? "")
    }

    static func decodeCommand(_ m: Msg) throws(IPCError) -> Command {
        guard let verb = m.string("verb"), let title = m.string("title") else {
            throw .malformed("command with no verb or title")
        }
        var key: KeyEquivalent?
        if let b = m.bytes("key") { key = try decodeKey(Msg.unpack(b)) }
        var alternates: [KeyEquivalent] = []
        for km in try unpackList(m.bytes("alternates")) { alternates.append(try decodeKey(km)) }
        var arguments: [Argument] = []
        for am in try unpackList(m.bytes("arguments")) {
            guard let name = am.string("name"),
                  let type = am.string("type").flatMap(ArgumentType.init(rawValue:)) else {
                throw .malformed("argument with no name or type")
            }
            arguments.append(Argument(name, type, am.string("summary") ?? ""))
        }
        return Command(verb, title, key: key, alternateKeys: alternates,
                       arguments: arguments, summary: m.string("summary") ?? "",
                       writes: m.bool("writes") ?? false)
    }

    static func encode(_ menu: Menu, enablement: (Command) -> Enablement?) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("title", menu.title)
        var items: [Msg] = []
        for item in menu.items {
            switch item {
            case .command(let c):
                items.append(try encode(c, enablement: enablement(c)))
            case .separator:
                var s = Msg(); s.set("kind", "separator"); items.append(s)
            case .submenu(let sub):
                var s = try encode(sub, enablement: enablement)
                s.set("kind", "submenu")
                items.append(s)
            }
        }
        m.set("items", bytes: try packList(items))
        return m
    }

    /// A menu, and the enablement that travelled with each of its commands.
    static func decodeMenu(_ m: Msg, into states: inout [String: Enablement]) throws(IPCError) -> Menu {
        var items: [MenuItem] = []
        for im in try unpackList(m.bytes("items")) {
            switch im.string("kind") {
            case "command":
                let c = try decodeCommand(im)
                if let e = enablement(im) { states[c.verb] = e }
                items.append(.command(c))
            case "separator":
                items.append(.separator)
            case "submenu":
                items.append(.submenu(try decodeMenu(im, into: &states)))
            default:
                throw .malformed("menu item of unknown kind")
            }
        }
        return Menu(m.string("title") ?? "", items)
    }

    // MARK: the four replies

    /// `describe`'s reply: the model, with each command's enablement.
    public static func describeReply(_ model: MenuBarModel,
                                     enablement: (Command) -> Enablement) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("ok", true)
        m.set("app", model.appName)
        var menus: [Msg] = []
        for menu in model.menus { menus.append(try encode(menu, enablement: enablement)) }
        m.set("menus", bytes: try packList(menus))
        return m
    }

    public static func decodeDescribe(_ m: Msg) throws(MenuWireError)
        -> (model: MenuBarModel, enablement: [String: Enablement]) {
        try checkOK(m)
        var states: [String: Enablement] = [:]
        do throws(IPCError) {
            var menus: [Menu] = []
            for mm in try unpackList(m.bytes("menus")) { menus.append(try decodeMenu(mm, into: &states)) }
            return (MenuBarModel(appName: m.string("app") ?? "", menus: menus), states)
        } catch {
            throw .ipc(error)
        }
    }

    public static func validateReply(_ model: MenuBarModel,
                                     enablement: (Command) -> Enablement) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("ok", true)
        m.set("commands", bytes: try packList(model.commands.map { c in
            var cm = Msg()
            cm.set("verb", c.verb)
            set(enablement(c), into: &cm)
            return cm
        }))
        return m
    }

    public static func decodeValidate(_ m: Msg) throws(MenuWireError) -> [String: Enablement] {
        try checkOK(m)
        var out: [String: Enablement] = [:]
        do throws(IPCError) {
            for cm in try unpackList(m.bytes("commands")) {
                if let v = cm.string("verb"), let e = enablement(cm) { out[v] = e }
            }
        } catch {
            throw .ipc(error)
        }
        return out
    }

    public static func activateRequest(verb: String, arguments: [String: String]) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("method", "activate")
        m.set("verb", verb)
        if !arguments.isEmpty {
            var a = Msg()
            for (k, v) in arguments.sorted(by: { $0.key < $1.key }) { a.set(k, v) }
            m.set("arguments", bytes: try a.pack())
        }
        return m
    }

    /// The arguments an `activate` carried, as name → text. Every argument
    /// travels as a string and is checked against its declared type by the
    /// service (`MenuService.check`).
    public static func arguments(of request: Msg) throws(IPCError) -> [String: String] {
        guard let b = request.bytes("arguments") else { return [:] }
        var out: [String: String] = [:]
        for (name, value) in try Msg.unpack(b).fields {
            guard case .string(let s) = value else {
                throw .malformed("argument \(name) is not text")
            }
            out[name] = s
        }
        return out
    }

    public static func resultReply(_ r: CommandResult) -> Msg {
        var m = Msg()
        switch r {
        case .ok(let value):
            m.set("ok", true)
            m.set("result", "ok")
            if let value { m.set("value", value) }
        case .refused(let why):
            m.set("ok", false)
            m.set("result", "refused")
            m.set("error", why)
        }
        return m
    }

    public static func decodeResult(_ m: Msg) throws(MenuWireError) -> CommandResult {
        switch m.string("result") {
        case "ok":      return .ok(m.string("value"))
        case "refused": return .refused(m.string("error") ?? "")
        default:
            // Not a result at all: the service could not run the method.
            throw .service(m.string("error") ?? "no result")
        }
    }

    public static func errorReply(_ why: String) -> Msg {
        var m = Msg()
        m.set("ok", false)
        m.set("error", why)
        return m
    }

    static func checkOK(_ m: Msg) throws(MenuWireError) {
        guard m.bool("ok") == true else {
            throw .service(m.string("error") ?? "the service said no")
        }
    }
}

@_spi(Otorongo)
public enum MenuWireError: Error, Equatable, CustomStringConvertible {
    case service(String)
    case noSuchApplication(String)
    case ambiguous(String, [String])
    case ipc(IPCError)

    public var description: String {
        switch self {
        case .service(let why): return why
        case .noSuchApplication(let name): return "no application called \(name) is publishing menus"
        case .ambiguous(let name, let all):
            return "\(name) matches \(all.count) services: \(all.joined(separator: ", "))"
        case .ipc(let e): return "\(e)"
        }
    }
}
