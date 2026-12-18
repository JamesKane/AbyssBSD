// SPDX-License-Identifier: BSD-2-Clause
//
// The seam for what the bridge itself implements on the session "bus"
// (PHASE4 S7): a well-known name such as `org.freedesktop.Notifications`
// that an application may call, answered by the desktop, never routed to
// another application (ADR-0005).
//
// To an application the bridge owns the name, so GetNameOwner, NameHasOwner
// and ListNames say so (the owner is the bridge's unique name, `:1.0`, which
// is also the sender of every reply and signal, as a real bus's would be).
// The application can't take the name: RequestName answers "exists".
// Nothing here may wait: a service answers now, or later through `respond`,
// and a call whose connection has gone is simply dropped.

import DBusWire

/// How a service ends a call.
@_spi(Otorongo) public enum ServiceReply: Sendable {
    /// A method return with this body.
    case reply([DBusValue])
    /// An error reply: the error's name, and its text.
    case error(String, String)
}

@_spi(Otorongo) public protocol BusService: AnyObject {
    /// The well-known names this service answers for.
    var names: [[UInt8]] { get }
    /// A call addressed to one of `names`, from the connection `from`.
    /// `respond` ends it, once, now or later, from the bridge's own loop;
    /// it does nothing for a call that wanted no reply or whose connection
    /// has gone. The service answers the standard Peer, Introspectable and
    /// Properties interfaces itself (`StandardInterfaces` helps).
    func handle(_ call: Message, from: ConnectionID, respond: @escaping (ServiceReply) -> Void)
    /// A connection has ended: forget what it held.
    func closed(_ id: ConnectionID)
    /// The object paths the service has objects at (each also covers what is
    /// under it). A call addressed to the bridge's own unique name, which is
    /// what GDBus's proxies send once they have found the owner of a
    /// well-known name (`libnotify` does), goes to the service that has the
    /// call's path. Without any, only calls to its names reach a service.
    var paths: [[UInt8]] { get }
}

extension BusService {
    public func closed(_ id: ConnectionID) {}
    public var paths: [[UInt8]] { [] }
}

/// The answers every object gives alike.
@_spi(Otorongo) public enum StandardInterfaces {
    /// `Ping` and `GetMachineId` of `org.freedesktop.DBus.Peer`, else nil.
    public static func peer(_ call: Message, machineID: [UInt8]) -> ServiceReply? {
        guard call.interface == Array("org.freedesktop.DBus.Peer".utf8) else { return nil }
        switch String(decoding: call.member ?? [], as: UTF8.self) {
        case "Ping": return .reply([])
        case "GetMachineId": return .reply([.string(machineID)])
        default: return nil
        }
    }

    /// An `Introspect` answer with `xml`, else nil.
    public static func introspect(_ call: Message, _ xml: String) -> ServiceReply? {
        guard call.interface == Array("org.freedesktop.DBus.Introspectable".utf8),
              call.member == Array("Introspect".utf8) else { return nil }
        return .reply([.string(Array(xml.utf8))])
    }
}
