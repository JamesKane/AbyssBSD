// SPDX-License-Identifier: BSD-2-Clause
//
// How `dbus-bridge` and the notification banner talk (PHASE4 S7.N). The
// bridge is where applications call org.freedesktop.Notifications; the
// banner is the shell process that draws what they say. One connection,
// made by the banner to the bridge's own service (`ForeignMenuWire.serviceName`)
// so that the bridge never has to look anything up or wait for anyone. One
// way each, none answered:
//
//   banner → bridge   hello {role}            I am the banner; send me what is live
//                     invoked {id, action}    the person pressed an action's button
//                     dismissed {id}          the person clicked the banner away
//   bridge → banner   post {id, app, summary, body, icon, image?, urgency,
//                           actions, expire, resident, category, entry}
//                                             show this; one with an id already
//                                             shown replaces it where it stands
//                     close {id}              take this one away (it expired, the
//                                             application closed it, or it is done)
//
// The bridge keeps every notification's life (its clock, its owner, the
// signals the application hears); the banner only shows and reports what the
// person did. Text is UTF-8 bytes, refused if it is not. One record each
// way (IPC.maxRecord bounds it).

@_spi(Otorongo)
public enum NotificationWire {
    /// The banner's own service name (its grant from `loginwindow`; the
    /// bridge does not look it up).
    public static let serviceName = "com.otorongo.notifications"

    public static let maxApp = 64
    public static let maxSummary = 256
    public static let maxBody = 1024
    /// An icon name or a path.
    public static let maxIcon = 256
    public static let maxActions = 4
    public static let maxActionKey = 64
    public static let maxActionLabel = 64
    public static let maxCategory = 64
    public static let maxEntry = 128
    /// The largest image, in pixels a side (64 × 64 × 4 bytes is 16 KiB).
    public static let maxImageSide = 64
    /// The longest a notification may be asked to stay, in milliseconds.
    public static let maxExpire: UInt64 = 10 * 60 * 1000

    public enum Urgency: UInt8, Sendable {
        case low = 0, normal = 1, critical = 2
    }

    public struct Action: Equatable, Sendable {
        public var key: String
        public var label: String
        public init(key: String, label: String) { self.key = key; self.label = label }
    }

    /// Premultiplied BGRA (32-bit little-endian ARGB), rows from the top
    /// with no padding.
    public struct Image: Equatable, Sendable {
        public var width: Int
        public var height: Int
        public var pixels: [UInt8]
        public init(width: Int, height: Int, pixels: [UInt8]) {
            self.width = width; self.height = height; self.pixels = pixels
        }
    }

    public struct Post: Equatable, Sendable {
        public var id: UInt32
        public var app: String
        public var summary: String
        public var body: String
        /// An icon's name (resolved by the banner) or an absolute path.
        public var icon: String
        public var image: Image?
        public var urgency: Urgency
        public var actions: [Action]
        /// How long it stays, in milliseconds; 0 for until it is dismissed.
        /// The bridge keeps the clock; this tells the banner what to show.
        public var expire: UInt64
        public var resident: Bool
        public var category: String
        public var desktopEntry: String

        public init(id: UInt32, app: String = "", summary: String, body: String = "", icon: String = "",
                    image: Image? = nil, urgency: Urgency = .normal, actions: [Action] = [], expire: UInt64 = 0,
                    resident: Bool = false, category: String = "", desktopEntry: String = "") {
            self.id = id; self.app = app; self.summary = summary; self.body = body; self.icon = icon
            self.image = image; self.urgency = urgency; self.actions = actions; self.expire = expire
            self.resident = resident; self.category = category; self.desktopEntry = desktopEntry
        }
    }

    // MARK: banner → bridge

    public static func hello() -> Msg {
        var m = Msg()
        m.set("op", "hello")
        m.set("role", "banner")
        return m
    }

    public static func isHello(_ m: Msg) -> Bool {
        m.string("op") == "hello" && m.string("role") == "banner"
    }

    public static func invoked(id: UInt32, action: String) -> Msg? {
        guard action.utf8.count <= maxActionKey else { return nil }
        var m = Msg()
        m.set("op", "invoked")
        m.set("id", UInt64(id))
        m.set("action", bytes: Array(action.utf8))
        return m
    }

    public static func dismissed(id: UInt32) -> Msg {
        var m = Msg()
        m.set("op", "dismissed")
        m.set("id", UInt64(id))
        return m
    }

    /// What a banner says besides hello.
    public enum Report: Equatable, Sendable {
        case invoked(id: UInt32, action: String)
        case dismissed(id: UInt32)
    }

    /// Nil when the message isn't a report.
    public static func report(_ m: Msg) -> Report? {
        guard let raw = m.uint64("id"), raw != 0, let id = UInt32(exactly: raw) else { return nil }
        switch m.string("op") {
        case "invoked":
            guard let action = NotifyWire.text(m, "action", most: maxActionKey) else { return nil }
            return .invoked(id: id, action: action)
        case "dismissed":
            return .dismissed(id: id)
        default:
            return nil
        }
    }

    // MARK: bridge → banner

    /// Nil when any of it is over its limit.
    public static func message(post p: Post) -> Msg? {
        guard p.id != 0, p.app.utf8.count <= maxApp, p.summary.utf8.count <= maxSummary,
              p.body.utf8.count <= maxBody, p.icon.utf8.count <= maxIcon, p.category.utf8.count <= maxCategory,
              p.desktopEntry.utf8.count <= maxEntry, p.actions.count <= maxActions,
              p.actions.allSatisfy({ $0.key.utf8.count <= maxActionKey && $0.label.utf8.count <= maxActionLabel }),
              p.expire <= maxExpire else { return nil }
        var m = Msg()
        m.set("op", "post")
        m.set("id", UInt64(p.id))
        m.set("app", bytes: Array(p.app.utf8))
        m.set("summary", bytes: Array(p.summary.utf8))
        m.set("body", bytes: Array(p.body.utf8))
        m.set("icon", bytes: Array(p.icon.utf8))
        m.set("urgency", UInt64(p.urgency.rawValue))
        m.set("actions", bytes: packActions(p.actions))
        m.set("expire", p.expire)
        m.set("resident", p.resident)
        m.set("category", bytes: Array(p.category.utf8))
        m.set("entry", bytes: Array(p.desktopEntry.utf8))
        if let i = p.image {
            guard let packed = pack(i) else { return nil }
            m.set("image", bytes: packed)
        }
        return m
    }

    public static func message(close id: UInt32) -> Msg {
        var m = Msg()
        m.set("op", "close")
        m.set("id", UInt64(id))
        return m
    }

    /// The id a `close` names.
    public static func closed(_ m: Msg) -> UInt32? {
        guard m.string("op") == "close", let raw = m.uint64("id"), raw != 0 else { return nil }
        return UInt32(exactly: raw)
    }

    /// What a `post` carries; nil when it isn't one, or anything is over
    /// its limit, not UTF-8, or malformed.
    public static func post(_ m: Msg) -> Post? {
        guard m.string("op") == "post", let raw = m.uint64("id"), raw != 0, let id = UInt32(exactly: raw),
              let app = NotifyWire.text(m, "app", most: maxApp),
              let summary = NotifyWire.text(m, "summary", most: maxSummary),
              let body = NotifyWire.text(m, "body", most: maxBody),
              let icon = NotifyWire.text(m, "icon", most: maxIcon),
              let category = NotifyWire.text(m, "category", most: maxCategory),
              let entry = NotifyWire.text(m, "entry", most: maxEntry),
              let urgencyRaw = m.uint64("urgency"), urgencyRaw <= 2, let urgency = Urgency(rawValue: UInt8(urgencyRaw)),
              let expire = m.uint64("expire"), expire <= maxExpire,
              let resident = m.bool("resident"),
              let packedActions = m.bytes("actions"), let actions = unpackActions(packedActions) else { return nil }
        var image: Image?
        if m.has("image") {
            guard let packed = m.bytes("image"), let i = unpackImage(packed) else { return nil }
            image = i
        }
        return Post(id: id, app: app, summary: summary, body: body, icon: icon, image: image, urgency: urgency,
                    actions: actions, expire: expire, resident: resident, category: category, desktopEntry: entry)
    }

    // MARK: packing

    /// Per action: a 16-bit big-endian length and the key, the same for
    /// the label.
    static func packActions(_ actions: [Action]) -> [UInt8] {
        var out: [UInt8] = []
        for a in actions {
            for s in [a.key, a.label] {
                let b = Array(s.utf8)
                out += [UInt8(b.count >> 8), UInt8(b.count & 0xFF)] + b
            }
        }
        return out
    }

    static func unpackActions(_ bytes: [UInt8]) -> [Action]? {
        var i = 0
        func take(most: Int) -> String? {
            guard i + 2 <= bytes.count else { return nil }
            let n = Int(bytes[i]) << 8 | Int(bytes[i + 1])
            guard n <= most, i + 2 + n <= bytes.count else { return nil }
            let slice = Array(bytes[(i + 2)..<(i + 2 + n)])
            i += 2 + n
            let s = String(decoding: slice, as: UTF8.self)
            return s.utf8.elementsEqual(slice) ? s : nil
        }
        var out: [Action] = []
        while i < bytes.count {
            guard out.count < maxActions, let key = take(most: maxActionKey),
                  let label = take(most: maxActionLabel) else { return nil }
            out.append(Action(key: key, label: label))
        }
        return out
    }

    static func pack(_ image: Image) -> [UInt8]? {
        guard (1...maxImageSide).contains(image.width), (1...maxImageSide).contains(image.height),
              image.pixels.count == image.width * image.height * 4 else { return nil }
        var m = Msg()
        m.set("width", UInt64(image.width))
        m.set("height", UInt64(image.height))
        m.set("pixels", bytes: image.pixels)
        return try? m.pack()
    }

    static func unpackImage(_ bytes: [UInt8]) -> Image? {
        guard let m = try? Msg.unpack(bytes), let w = m.uint64("width"), let h = m.uint64("height"),
              let pixels = m.bytes("pixels"), (1...UInt64(maxImageSide)).contains(w),
              (1...UInt64(maxImageSide)).contains(h), UInt64(pixels.count) == w * h * 4 else { return nil }
        return Image(width: Int(w), height: Int(h), pixels: pixels)
    }
}
