// SPDX-License-Identifier: BSD-2-Clause
//
// `com.canonical.AppMenu.Registrar` (PHASE4 S7.Q): the name a Qt application
// looks for. Qt exports its menu bar as `com.canonical.dbusmenu` only if
// somebody owns this name on the session bus when it starts; without it Qt
// draws the menu bar in the window. Owning it is what tells Qt "a global menu
// is available". The bridge owns it through the BusService seam, so to Qt it
// is on the bus and never a bus (ADR-0005).
//
//   RegisterWindow(u windowId, o menuObjectPath)
//   UnregisterWindow(u windowId)
//   GetMenuForWindow(u windowId) → (s service, o path)
//
// The window id is an X11 idea. On Wayland Qt still says one, but it is
// the application's own number: two processes may use the same, and the
// compositor knows no such number. So a registration is kept per connection,
// answered to that connection alone, and **never mapped to a window by
// the id**. Where the address reaches the WindowServer is
// `org_kde_kwin_appmenu` (Protocols/org-kde-appmenu.xml), by surface, which is
// exact. Mapping a registration to a window by the caller's process (for Qt
// without KDE's platform plugin, which never says a surface) needs the
// WindowServer to tell the bridge which menu-less windows each process has;
// that message isn't built (docs/phase4-s7-qt.md), and the registrations are
// kept for it.

import DBusWire

@_spi(Otorongo)
public final class AppMenuRegistrar: BusService {
    public static let name = "com.canonical.AppMenu.Registrar"
    static let interface = "com.canonical.AppMenu.Registrar"
    static let objectPath = "/com/canonical/AppMenu/Registrar"

    public static let maxPerConnection = 64
    public static let maxTotal = 1024

    public let names = [Array(AppMenuRegistrar.name.utf8)]
    public var paths: [[UInt8]] { [Array(Self.objectPath.utf8)] }

    /// What a registration says: a window id of the application's, and the
    /// object path of its dbusmenu on the registering connection.
    public struct Registration: Equatable, Sendable {
        public let connection: ConnectionID
        public let windowID: UInt32
        public let path: [UInt8]
    }

    public private(set) var registrations: [Registration] = []
    /// Who is told when a registration is made or ends: a window's menus
    /// may be known by it.
    public var onChange: () -> Void = {}
    public var say: (String) -> Void = { _ in }
    private let uniqueName: (ConnectionID) -> [UInt8]?
    private let machineID: [UInt8]

    /// `uniqueName` says what a connection is called (`DBusServer.uniqueName(of:)`).
    public init(uniqueName: @escaping (ConnectionID) -> [UInt8]?, machineID: [UInt8] = Array("0".utf8)) {
        self.uniqueName = uniqueName
        self.machineID = machineID
    }

    public func registrations(of id: ConnectionID) -> [Registration] {
        registrations.filter { $0.connection == id }
    }

    public func closed(_ id: ConnectionID) {
        let before = registrations.count
        registrations.removeAll { $0.connection == id }
        if registrations.count != before { onChange() }
    }

    public func handle(_ call: Message, from: ConnectionID, respond: @escaping (ServiceReply) -> Void) {
        if let r = StandardInterfaces.peer(call, machineID: machineID) ?? StandardInterfaces.introspect(call, Self.introspection) {
            return respond(r)
        }
        guard call.interface == Array(Self.interface.utf8) else {
            return respond(.error("org.freedesktop.DBus.Error.UnknownInterface", "no such interface"))
        }
        switch String(decoding: call.member ?? [], as: UTF8.self) {
        case "RegisterWindow":
            guard call.body.count == 2, case .uint32(let window) = call.body[0],
                  case .objectPath(let path) = call.body[1] else {
                return respond(.error("org.freedesktop.DBus.Error.InvalidArgs", "RegisterWindow takes (u, o)"))
            }
            let mine = registrations(of: from)
            if !mine.contains(where: { $0.windowID == window }) {
                guard mine.count < Self.maxPerConnection, registrations.count < Self.maxTotal else {
                    return respond(.error("org.freedesktop.DBus.Error.LimitsExceeded", "too many windows registered"))
                }
            }
            registrations.removeAll { $0.connection == from && $0.windowID == window }
            registrations.append(Registration(connection: from, windowID: window, path: path))
            say("registrar: window \(window) of \(String(decoding: uniqueName(from) ?? [], as: UTF8.self)) at \(String(decoding: path, as: UTF8.self))")
            onChange()
            respond(.reply([]))
        case "UnregisterWindow":
            guard call.body.count == 1, case .uint32(let window) = call.body[0] else {
                return respond(.error("org.freedesktop.DBus.Error.InvalidArgs", "UnregisterWindow takes (u)"))
            }
            let before = registrations.count
            registrations.removeAll { $0.connection == from && $0.windowID == window }
            if registrations.count != before { onChange() }
            respond(.reply([]))
        case "GetMenuForWindow":
            guard call.body.count == 1, case .uint32(let window) = call.body[0] else {
                return respond(.error("org.freedesktop.DBus.Error.InvalidArgs", "GetMenuForWindow takes (u)"))
            }
            // Only the caller's own windows: ids are not unique across processes.
            guard let r = registrations.first(where: { $0.connection == from && $0.windowID == window }),
                  let service = uniqueName(from) else {
                return respond(.error("com.canonical.AppMenu.Registrar.Error.NoMenu", "no menu registered for that window"))
            }
            respond(.reply([.string(service), .objectPath(r.path)]))
        default:
            respond(.error("org.freedesktop.DBus.Error.UnknownMethod", "no such method"))
        }
    }

    static let introspection = """
    <!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" \
    "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
    <node>
      <interface name="com.canonical.AppMenu.Registrar">
        <method name="RegisterWindow">
          <arg type="u" name="windowId" direction="in"/>
          <arg type="o" name="menuObjectPath" direction="in"/>
        </method>
        <method name="UnregisterWindow">
          <arg type="u" name="windowId" direction="in"/>
        </method>
        <method name="GetMenuForWindow">
          <arg type="u" name="windowId" direction="in"/>
          <arg type="s" name="service" direction="out"/>
          <arg type="o" name="menuObjectPath" direction="out"/>
        </method>
      </interface>
    </node>
    """
}
