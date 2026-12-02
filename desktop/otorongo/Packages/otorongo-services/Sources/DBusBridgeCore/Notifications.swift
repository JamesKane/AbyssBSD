// SPDX-License-Identifier: BSD-2-Clause
//
// `org.freedesktop.Notifications` on the application's session "bus"
// (PHASE4 S7.N, FOREIGN-APPS §3), answered by the bridge as a `BusService`.
// Written from the Desktop Notifications Specification 1.2's interface
// (a protocol is an interface, ADR-0002 amendments; no one's code read).
//
// Pure apart from two seams: `send` puts a signal on one application's
// connection, and `display` is the banner, if one is there. The service is
// the only keeper of a notification's life: its owner, its clock, what the
// application hears. The banner is told to show and to close, and says what
// the person did (NotificationWire).
//
// An application sees its own notifications and nobody's else: the ids are
// the service's to give (`replaces_id` is honoured only for the caller's
// own) and the signals go to the owner alone. **A notification outlives the
// connection that sent it**: `notify-send` and `gdbus call` post and exit, and
// their notifications must still show. It is then an orphan: nobody hears its
// signals, it ends by its own clock or by the person, and it is the first
// to go when there is no room (orphans don't count against a connection's
// share). Nothing here waits: with no banner a notification is held (bounded)
// until it expires or a banner comes, and the application is answered the
// same either way.

import DBusWire
@_spi(Otorongo) import OtoIPC

/// The banner, as the service sees it: told, never waited for.
@_spi(Otorongo) public protocol NotificationDisplay: AnyObject {
    func show(_ post: NotificationWire.Post)
    func hide(_ id: UInt32)
}

public struct NotificationLimits: Sendable {
    public var perConnection = 16
    public var total = 64
    /// Hints and action strings looked at in one call; more are an error.
    public var hints = 32
    public var actionStrings = 16
    /// The default time a notification stays, in seconds, when it asks for
    /// the server's choice (-1).
    public var defaultSeconds = 5.0
    public init() {}
}

/// Why a notification closed (the specification's numbers).
@_spi(Otorongo) public enum NotificationCloseReason: UInt32, Sendable {
    case expired = 1, dismissed = 2, closedByCall = 3, undefined = 4
}

@_spi(Otorongo) public final class NotificationService: BusService {
    public static let path = "/org/freedesktop/Notifications"
    public static let interface = "org.freedesktop.Notifications"
    public let names = [Array("org.freedesktop.Notifications".utf8)]
    public var paths: [[UInt8]] { [Array(Self.path.utf8)] }

    private struct Entry {
        var post: NotificationWire.Post
        /// The connection that sent it; nil once that has ended (an orphan).
        var owner: ConnectionID?
        /// When it ends by itself; nil for never.
        var deadline: Double?
        /// The order they came in: the oldest goes first.
        var order: UInt64
    }

    private var entries: [UInt32: Entry] = [:]
    private var lastID: UInt32 = 0
    private var sequence: UInt64 = 0
    private let limits: NotificationLimits
    private let machineID: [UInt8]
    private let now: () -> Double
    private let send: (ConnectionID, Message) -> Void
    private var display: NotificationDisplay?
    public var say: (String) -> Void = { _ in }

    /// `send` puts a message on one connection (a signal for its owner).
    public init(machineID: [UInt8], limits: NotificationLimits = NotificationLimits(),
                now: @escaping () -> Double, send: @escaping (ConnectionID, Message) -> Void) {
        self.machineID = machineID
        self.limits = limits
        self.now = now
        self.send = send
    }

    public var count: Int { entries.count }

    // MARK: the banner

    /// A banner is there: it is told of everything live, oldest first, and
    /// of what comes. One that was there is forgotten.
    public func attach(_ banner: NotificationDisplay) {
        display = banner
        for e in entries.values.sorted(by: { $0.order < $1.order }) { banner.show(e.post) }
    }

    /// The banner has gone: notifications are held, and expire as they were
    /// going to.
    public func detach() { display = nil }

    /// What the person did at the banner.
    public func report(_ r: NotificationWire.Report) {
        switch r {
        case .invoked(let id, let action):
            guard let e = entries[id], e.post.actions.contains(where: { $0.key == action }) else { return }
            emit(e.owner, "ActionInvoked", [.uint32(id), .string(Array(action.utf8))])
            if !e.post.resident { finish(id, .dismissed) }
        case .dismissed(let id):
            guard let e = entries[id] else { return }
            // A click on the banner is the "default" action, where there is one.
            if e.post.actions.contains(where: { $0.key == "default" }) {
                emit(e.owner, "ActionInvoked", [.uint32(id), .string(Array("default".utf8))])
            }
            finish(id, .dismissed)
        }
    }

    // MARK: time

    public var nextDeadline: Double? { entries.values.compactMap(\.deadline).min() }

    /// Those that are over end, in the order they came.
    public func expire() {
        let t = now()
        for e in entries.values.sorted(by: { $0.order < $1.order }) where (e.deadline ?? .infinity) <= t {
            finish(e.post.id, .expired)
        }
    }

    // MARK: BusService

    /// The connection ended: what it posted stays, with no one to tell.
    public func closed(_ id: ConnectionID) {
        for (key, e) in entries where e.owner == id { entries[key]?.owner = nil }
    }

    public func handle(_ call: Message, from: ConnectionID, respond: @escaping (ServiceReply) -> Void) {
        if let r = StandardInterfaces.peer(call, machineID: machineID) { return respond(r) }
        guard call.path == Array(Self.path.utf8) else {
            return respond(.error(Driver.Error.unknownObject, "there is no such object"))
        }
        let iface = String(decoding: call.interface ?? [], as: UTF8.self)
        let member = String(decoding: call.member ?? [], as: UTF8.self)
        switch (iface, member) {
        case ("org.freedesktop.DBus.Introspectable", "Introspect"):
            respond(StandardInterfaces.introspect(call, Self.introspection) ?? .error(Driver.Error.failed, "no"))
        case ("org.freedesktop.DBus.Properties", "GetAll"):
            respond(.reply([.array(.dictEntry(key: .string, value: .variant), [])]))
        case ("org.freedesktop.DBus.Properties", _):
            respond(.error(Driver.Error.unknownProperty, "there are no properties"))
        case (Self.interface, "Notify"):
            respond(notify(call.body, from: from))
        case (Self.interface, "CloseNotification"):
            guard call.body.count == 1, case .uint32(let id) = call.body[0] else {
                return respond(.error(Driver.Error.invalidArgs, "CloseNotification takes u"))
            }
            // What isn't the caller's is not there for it.
            if entries[id]?.owner == from { finish(id, .closedByCall) }
            respond(.reply([]))
        case (Self.interface, "GetCapabilities"):
            respond(.reply([.array(.string, Self.capabilities.map { .string(Array($0.utf8)) })]))
        case (Self.interface, "GetServerInformation"):
            respond(.reply(Self.information.map { .string(Array($0.utf8)) }))
        default:
            respond(.error(Driver.Error.unknownMethod, "no method \(iface).\(member)"))
        }
    }

    // MARK: Notify

    /// Only what the banner shows and does. No `body-markup` (the tags are
    /// dropped), no `persistence` (nothing is kept), no `sound`, no
    /// `action-icons`.
    static let capabilities = ["actions", "body", "icon-static"]
    static let information = ["Otorongo", "Otorongo", "0.1", "1.2"]

    private func notify(_ body: [DBusValue], from owner: ConnectionID) -> ServiceReply {
        guard body.count == 8, case .string(let app) = body[0], case .uint32(let replaces) = body[1],
              case .string(let appIcon) = body[2], case .string(let summary) = body[3],
              case .string(let text) = body[4], case .array(_, let actionItems) = body[5],
              case .array(_, let hintItems) = body[6], case .int32(let timeout) = body[7] else {
            return .error(Driver.Error.invalidArgs, "Notify takes susssasa{sv}i")
        }
        guard actionItems.count <= limits.actionStrings, hintItems.count <= limits.hints else {
            return .error(Driver.Error.limitsExceeded, "too many actions or hints")
        }
        var actions: [NotificationWire.Action] = []
        var at = 0
        while at + 1 < actionItems.count, actions.count < NotificationWire.maxActions {
            guard case .string(let key) = actionItems[at], case .string(let label) = actionItems[at + 1] else {
                return .error(Driver.Error.invalidArgs, "actions are strings")
            }
            let k = NotificationText.plain(key, most: NotificationWire.maxActionKey, oneLine: true)
            if !k.isEmpty {
                actions.append(.init(key: k, label: NotificationText.plain(label, most: NotificationWire.maxActionLabel,
                                                                           oneLine: true)))
            }
            at += 2
        }
        let h = Hints(hintItems)
        var post = NotificationWire.Post(
            id: 0, app: NotificationText.plain(app, most: NotificationWire.maxApp, oneLine: true),
            summary: NotificationText.plain(summary, most: NotificationWire.maxSummary, oneLine: true),
            body: NotificationText.plain(text, most: NotificationWire.maxBody, oneLine: false, markup: true),
            icon: Self.iconName(h.imagePath ?? appIcon), image: h.image, urgency: h.urgency, actions: actions,
            resident: h.resident, category: NotificationText.plain(h.category, most: NotificationWire.maxCategory,
                                                                    oneLine: true),
            desktopEntry: NotificationText.plain(h.entry, most: NotificationWire.maxEntry, oneLine: true))
        // How long: what it asked for, else five seconds; an urgent one that
        // leaves it to us stays until the person says; 0 is never.
        var seconds: Double?
        if timeout > 0 {
            seconds = min(Double(timeout) / 1000, Double(NotificationWire.maxExpire) / 1000)
        } else if timeout < 0, h.urgency != .critical {
            seconds = limits.defaultSeconds
        }
        post.expire = seconds.map { UInt64($0 * 1000) } ?? 0

        // An id: the caller's own, replaced in place, or a new one. The
        // caller doesn't choose; that would let it name another's.
        var order = sequence
        if replaces != 0, let old = entries[replaces], old.owner == owner {
            post.id = replaces
            order = old.order
        } else {
            let mine = entries.values.filter { $0.owner == owner }
            if mine.count >= limits.perConnection, let oldest = mine.min(by: { $0.order < $1.order }) {
                finish(oldest.post.id, .undefined)
            }
            // No room: the oldest orphan goes, else the call is refused.
            if entries.count >= limits.total,
               let orphan = entries.values.filter({ $0.owner == nil }).min(by: { $0.order < $1.order }) {
                finish(orphan.post.id, .undefined)
            }
            guard entries.count < limits.total else {
                return .error(Driver.Error.limitsExceeded, "there are too many notifications")
            }
            post.id = newID()
            sequence += 1
            order = sequence
        }
        entries[post.id] = Entry(post: post, owner: owner, deadline: seconds.map { now() + $0 }, order: order)
        display?.show(post)
        return .reply([.uint32(post.id)])
    }

    private func newID() -> UInt32 {
        repeat {
            lastID = lastID == UInt32.max ? 1 : lastID + 1
        } while entries[lastID] != nil
        return lastID
    }

    /// An icon given as a file URL is the path; the banner decides whether
    /// it will draw one (the bridge reads no file).
    static func iconName(_ bytes: [UInt8]) -> String {
        var b = bytes
        let scheme = Array("file://".utf8)
        if b.starts(with: scheme) { b.removeFirst(scheme.count) }
        return NotificationText.plain(b, most: NotificationWire.maxIcon, oneLine: true)
    }

    // MARK: ending

    private func finish(_ id: UInt32, _ reason: NotificationCloseReason) {
        guard let e = entries.removeValue(forKey: id) else { return }
        display?.hide(id)
        emit(e.owner, "NotificationClosed", [.uint32(id), .uint32(reason.rawValue)])
    }

    private func emit(_ to: ConnectionID?, _ member: String, _ body: [DBusValue]) {
        guard let to else { return }
        send(to, Message(type: .signal, serial: 1, path: Self.path, interface: Self.interface, member: member,
                         body: body))
    }

    // MARK: the hints worth reading

    /// Only these are looked at, and only in the types the specification
    /// gives them; anything else, in any shape, is ignored. A value is read
    /// one variant deep: a variant in a variant is not any hint's type.
    struct Hints {
        var urgency = NotificationWire.Urgency.normal
        var image: NotificationWire.Image?
        var imagePath: [UInt8]?
        var resident = false
        var category: [UInt8] = []
        var entry: [UInt8] = []

        init(_ items: [DBusValue]) {
            var data: NotificationWire.Image?
            var legacy: NotificationWire.Image?
            for item in items {
                guard case .dictEntry(.string(let key), .variant(let value)) = item else { continue }
                switch String(decoding: key, as: UTF8.self) {
                case "urgency":
                    if case .byte(let b) = value, let u = NotificationWire.Urgency(rawValue: b) { urgency = u }
                case "image-data":
                    data = NotificationText.image(value)
                case "image_data", "icon_data":
                    legacy = NotificationText.image(value)
                case "image-path", "image_path":
                    if case .string(let s) = value, !s.isEmpty { imagePath = s }
                case "resident":
                    if case .boolean(let b) = value { resident = b }
                case "category":
                    if case .string(let s) = value { category = s }
                case "desktop-entry":
                    if case .string(let s) = value { entry = s }
                default:
                    break   // transient and the rest: nothing is kept, nothing to tell
                }
            }
            image = data ?? legacy
        }
    }

    // MARK: introspection

    static let introspection = """
    <!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
     "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
    <node>
      <interface name="org.freedesktop.DBus.Peer">
        <method name="Ping"/>
        <method name="GetMachineId"><arg type="s" direction="out"/></method>
      </interface>
      <interface name="org.freedesktop.DBus.Introspectable">
        <method name="Introspect"><arg type="s" direction="out"/></method>
      </interface>
      <interface name="org.freedesktop.Notifications">
        <method name="Notify">
          <arg name="app_name" type="s" direction="in"/>
          <arg name="replaces_id" type="u" direction="in"/>
          <arg name="app_icon" type="s" direction="in"/>
          <arg name="summary" type="s" direction="in"/>
          <arg name="body" type="s" direction="in"/>
          <arg name="actions" type="as" direction="in"/>
          <arg name="hints" type="a{sv}" direction="in"/>
          <arg name="expire_timeout" type="i" direction="in"/>
          <arg name="id" type="u" direction="out"/>
        </method>
        <method name="CloseNotification"><arg name="id" type="u" direction="in"/></method>
        <method name="GetCapabilities"><arg name="capabilities" type="as" direction="out"/></method>
        <method name="GetServerInformation">
          <arg name="name" type="s" direction="out"/>
          <arg name="vendor" type="s" direction="out"/>
          <arg name="version" type="s" direction="out"/>
          <arg name="spec_version" type="s" direction="out"/>
        </method>
        <signal name="NotificationClosed">
          <arg name="id" type="u"/>
          <arg name="reason" type="u"/>
        </signal>
        <signal name="ActionInvoked">
          <arg name="id" type="u"/>
          <arg name="action_key" type="s"/>
        </signal>
      </interface>
    </node>
    """
}
