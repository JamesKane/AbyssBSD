// SPDX-License-Identifier: BSD-2-Clause
//
// A fake Qt application: a menu bar exported as com.canonical.dbusmenu at
// `/MenuBar/1`, as QDBusMenuBar does, answering GetLayout, AboutToShow and
// Event over real D-Bus bytes. Single threaded like FakeGtk: the test turns
// the bridge and lets the app answer, in rounds.

import DBusWire
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

/// Something that answers the bridge's calls when the rig turns.
protocol ServesCalls: AnyObject {
    func serve()
}

extension FakeGtk: ServesCalls {}

/// One item of the fake's tree.
struct QtItem {
    var id: Int32
    var properties: [String: DBusValue]
    var children: [Int32] = []
}

final class FakeQt: FakeApp, ServesCalls {
    static let path = "/MenuBar/1"

    var items: [Int32: QtItem] = [:]
    /// Items whose children show only once they have been asked
    /// `AboutToShow` (Qt's lazy menus), and what they show then.
    var lazy: [Int32: [QtItem]] = [:]
    var filled: Set<Int32> = []
    /// What the bridge asked, in order: "GetLayout 0 -1", "AboutToShow 3", "Event 5 clicked".
    var log: [String] = []
    var silent = false
    /// A reply for GetLayout that is not the tree, as a hostile application sends.
    var layoutReply: [DBusValue]?
    /// Say `LayoutUpdated` after every AboutToShow, as a Qt that redraws itself does.
    var announceOnAbout = false
    var revision: UInt32 = 1

    var properties: ForeignMenuWire.Properties {
        ForeignMenuWire.Properties(window: 9, pid: getpid(), appID: "org.kde.kcalc",
                                   uniqueName: String(decoding: unique, as: UTF8.self),
                                   menuBarPath: Self.path, kind: .dbusmenu)
    }

    static func props(_ label: String? = nil, enabled: Bool? = nil, visible: Bool? = nil, type: String? = nil,
                      toggle: String? = nil, state: Int32? = nil, shortcut: [[String]]? = nil,
                      submenu: Bool = false) -> [String: DBusValue] {
        var d: [String: DBusValue] = [:]
        if let label { d["label"] = .string(ascii(label)) }
        if let enabled { d["enabled"] = .boolean(enabled) }
        if let visible { d["visible"] = .boolean(visible) }
        if let type { d["type"] = .string(ascii(type)) }
        if let toggle { d["toggle-type"] = .string(ascii(toggle)) }
        if let state { d["toggle-state"] = .int32(state) }
        if let shortcut {
            d["shortcut"] = .array(.array(.string), shortcut.map { .array(.string, $0.map { .string(ascii($0)) }) })
        }
        if submenu { d["children-display"] = .string(ascii("submenu")) }
        return d
    }

    func add(_ id: Int32, _ properties: [String: DBusValue], children: [Int32] = []) {
        items[id] = QtItem(id: id, properties: properties, children: children)
    }

    /// A small calculator: File (New, separator, Quit), Edit (Undo ⌃Z),
    /// Settings (Science Mode, a check box; a radio pair).
    func calculator() {
        add(0, [:], children: [1, 2, 3])
        add(1, Self.props("_File", submenu: true), children: [11, 12, 13])
        add(11, Self.props("_New"))
        add(12, Self.props(type: "separator"))
        add(13, Self.props("_Quit", shortcut: [["Control", "Q"]]))
        add(2, Self.props("_Edit", submenu: true), children: [21])
        add(21, Self.props("_Undo", enabled: false, shortcut: [["Control", "Z"]]))
        add(3, Self.props("_Settings", submenu: true), children: [31, 32, 33])
        add(31, Self.props("Science Mode", toggle: "checkmark", state: 0))
        add(32, Self.props("Decimal", toggle: "radio", state: 1))
        add(33, Self.props("Hex", toggle: "radio", state: 0))
    }

    static func encode(_ properties: [String: DBusValue]) -> DBusValue {
        .array(.dictEntry(key: .string, value: .variant), properties.keys.sorted().map {
            .dictEntry(key: .string(ascii($0)), value: .variant(properties[$0]!))
        })
    }

    private func node(_ id: Int32) -> DBusValue {
        let item = items[id] ?? QtItem(id: id, properties: [:])
        let shown = lazy[id] == nil || filled.contains(id) ? item.children : []
        return .structure([.int32(id), Self.encode(item.properties), .array(.variant, shown.map { .variant(node($0)) })])
    }

    func serve() {
        receive()
        let calls = inbox.filter { $0.type == .methodCall }
        inbox.removeAll { $0.type == .methodCall }
        guard !silent else { return }
        for m in calls { answer(m) }
    }

    private func answer(_ m: Message) {
        let member = String(decoding: m.member ?? [], as: UTF8.self)
        func ok(_ body: [DBusValue]) {
            guard !m.flags.contains(.noReplyExpected) else { return }
            var r = Message(type: .methodReturn, serial: nextSerial(), replySerial: m.serial, body: body)
            r.destination = m.sender
            send(r)
        }
        guard m.path == ascii(Self.path), m.interface == ascii("com.canonical.dbusmenu") else {
            var e = Message(type: .error, serial: nextSerial(), errorName: "org.freedesktop.DBus.Error.UnknownObject",
                            replySerial: m.serial)
            e.destination = m.sender
            if !m.flags.contains(.noReplyExpected) { send(e) }
            return
        }
        switch member {
        case "GetLayout":
            if case .int32(let parent)? = m.body.first, case .int32(let depth) = m.body[1] {
                log.append("GetLayout \(parent) \(depth)")
            }
            ok(layoutReply ?? [.uint32(revision), node(0)])
        case "AboutToShow":
            guard case .int32(let id)? = m.body.first else { return }
            log.append("AboutToShow \(id)")
            var changed = false
            if let kids = lazy[id], !filled.contains(id) {
                filled.insert(id)
                for k in kids { items[k.id] = k }
                items[id]?.children = kids.map(\.id)
                changed = true
            }
            ok([.boolean(changed)])
            if announceOnAbout { layoutUpdated(parent: id) }
        case "Event":
            if case .int32(let id)? = m.body.first, case .string(let kind) = m.body[1] {
                log.append("Event \(id) \(String(decoding: kind, as: UTF8.self))")
            }
        default:
            var e = Message(type: .error, serial: nextSerial(), errorName: "org.freedesktop.DBus.Error.UnknownMethod",
                            replySerial: m.serial)
            e.destination = m.sender
            if !m.flags.contains(.noReplyExpected) { send(e) }
        }
    }

    func layoutUpdated(parent: Int32 = 0) {
        revision += 1
        send(Message(type: .signal, serial: nextSerial(), path: Self.path, interface: "com.canonical.dbusmenu",
                     member: "LayoutUpdated", body: [.uint32(revision), .int32(parent)]))
    }

    func propertiesUpdated(_ updated: [Int32: [String: DBusValue]], removed: [Int32: [String]] = [:]) {
        for (id, p) in updated { for (k, v) in p { items[id]?.properties[k] = v } }
        for (id, names) in removed { for n in names { items[id]?.properties[n] = nil } }
        let updatedRows = updated.keys.sorted().map { DBusValue.structure([.int32($0), Self.encode(updated[$0]!)]) }
        let removedRows = removed.keys.sorted().map {
            DBusValue.structure([.int32($0), .array(.string, removed[$0]!.map { .string(ascii($0)) })])
        }
        send(Message(type: .signal, serial: nextSerial(), path: Self.path, interface: "com.canonical.dbusmenu",
                     member: "ItemsPropertiesUpdated",
                     body: [.array(.structure([.int32, .array(.dictEntry(key: .string, value: .variant))]), updatedRows),
                            .array(.structure([.int32, .array(.string)]), removedRows)]))
    }
}
