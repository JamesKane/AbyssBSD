// SPDX-License-Identifier: BSD-2-Clause
//
// How processes talk to `notifyd` (PHASE4 S4.3), service
// `com.otorongo.notifyd`: one connection, messages one way each, none
// answered. A process says
//
//   watch   {name?}                               tell me of this name; with
//   unwatch {name?}                                none, of every name
//   post    {name, object?, info?, immediately}
//
// and `notifyd` tells every connection that watches the name, the poster's
// among them,
//
//   note    {name, object?, info?, immediately}
//
// `name` and `object` are UTF-8, carried as bytes and refused if they are
// not. `info` is a property list that only the programs at the two ends read.
// Delivery isn't promised: a connection that isn't taking messages misses
// them, and one that posts too fast has its posts dropped.

@_spi(Otorongo)
public enum NotifyWire {
    public static let serviceName = "com.otorongo.notifyd"
    public static let nameBytes = 255
    public static let objectBytes = 1024
    /// The most a notification's property list may be (**Proposed**): a
    /// message is one record.
    public static let infoBytes = 48 * 1024

    public struct Note: Equatable, Sendable {
        public var name: String
        public var object: String?
        public var info: [UInt8]?
        public var immediately: Bool

        public init(name: String, object: String? = nil, info: [UInt8]? = nil, immediately: Bool = false) {
            self.name = name
            self.object = object
            self.info = info
            self.immediately = immediately
        }
    }

    /// Nil when any of it is too long, or the name is empty.
    public static func message(_ op: String, _ note: Note) -> Msg? {
        guard isName(note.name), note.object.map({ $0.utf8.count <= objectBytes }) ?? true,
              (note.info?.count ?? 0) <= infoBytes else { return nil }
        var m = Msg()
        m.set("op", op)
        m.set("name", bytes: Array(note.name.utf8))
        if let object = note.object { m.set("object", bytes: Array(object.utf8)) }
        if let info = note.info { m.set("info", bytes: info) }
        m.set("immediately", note.immediately)
        return m
    }

    /// `watch` or `unwatch` of a name, or of all with nil.
    public static func message(_ op: String, name: String?) -> Msg? {
        var m = Msg()
        m.set("op", op)
        if let name {
            guard isName(name) else { return nil }
            m.set("name", bytes: Array(name.utf8))
        }
        return m
    }

    public static func isName(_ name: String) -> Bool { !name.isEmpty && name.utf8.count <= nameBytes }

    /// The note a `post` or `note` message carries; nil when it isn't one.
    public static func note(_ m: Msg) -> Note? {
        guard let name = text(m, "name", most: nameBytes), !name.isEmpty else { return nil }
        var note = Note(name: name, immediately: m.bool("immediately") ?? false)
        if m.has("object") {
            guard let object = text(m, "object", most: objectBytes) else { return nil }
            note.object = object
        }
        if m.has("info") {
            guard let info = m.bytes("info"), info.count <= infoBytes else { return nil }
            note.info = info
        }
        return note
    }

    /// A field of UTF-8.
    public static func text(_ m: Msg, _ field: String, most: Int) -> String? {
        guard let bytes = m.bytes(field), bytes.count <= most else { return nil }
        let text = String(decoding: bytes, as: UTF8.self)
        return text.utf8.elementsEqual(bytes) ? text : nil
    }
}
