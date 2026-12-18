// SPDX-License-Identifier: BSD-2-Clause
//
// `org.freedesktop.DBus`, as the bridge answers it on each connection.
// Adapted from ADE's BridgeRouter (AbyssBSD desktop/de/dbusbridge,
// e329b0c2^), cut down to one kind of peer: here every connection is an
// application, the bridge is the only other party, and there is no routing
// at all (ADR-0005).
//
// What an application sees: it is greeted, it owns every name it asks for
// (two copies of an application each think they are the only one, the price
// FOREIGN-APPS §3 states), it can see its own names, the driver's and the
// bridge's, and nothing else. Nothing is started by name. Pure: no sockets,
// so the tests read every answer.

import DBusWire

/// What the driver keeps about one connection.
struct DriverPeer {
    let unique: [UInt8]
    var greeted = false
    /// Names it asked for, in order.
    var names: [[UInt8]] = []
    /// AddMatch rules, word for word, so that RemoveMatch can find them.
    /// None is acted on: the bridge sends an application no signal but the
    /// driver's own, which go to it by name.
    var rules: [[UInt8]] = []
    let uid: UInt32
    let pid: Int32?

    /// Whether `name` is this connection's.
    func owns(_ name: [UInt8]) -> Bool { name == unique || names.contains(name) }
}

enum Driver {
    static let name = Array("org.freedesktop.DBus".utf8)
    static let path = "/org/freedesktop/DBus"
    static let interface = "org.freedesktop.DBus"

    static let maxNames = 32
    static let maxRules = 256
    static let maxRuleBytes = 1024

    /// The standard error names.
    enum Error {
        static let serviceUnknown = "org.freedesktop.DBus.Error.ServiceUnknown"
        static let nameHasNoOwner = "org.freedesktop.DBus.Error.NameHasNoOwner"
        static let invalidArgs = "org.freedesktop.DBus.Error.InvalidArgs"
        static let unknownMethod = "org.freedesktop.DBus.Error.UnknownMethod"
        static let unknownObject = "org.freedesktop.DBus.Error.UnknownObject"
        static let unknownProperty = "org.freedesktop.DBus.Error.UnknownProperty"
        static let accessDenied = "org.freedesktop.DBus.Error.AccessDenied"
        static let limitsExceeded = "org.freedesktop.DBus.Error.LimitsExceeded"
        static let matchRuleInvalid = "org.freedesktop.DBus.Error.MatchRuleInvalid"
        static let matchRuleNotFound = "org.freedesktop.DBus.Error.MatchRuleNotFound"
        static let failed = "org.freedesktop.DBus.Error.Failed"
    }

    /// The answer to a call addressed to the driver: replies and signals for
    /// the caller, serials still to be given (the connection numbers what it
    /// sends). `bridge` is the bridge's own unique name, which an
    /// application may ask about because the bridge calls it.
    static func answer(_ call: Message, peer: inout DriverPeer, bridge: [UInt8], guid: [UInt8],
                       bridgeUID: UInt32, bridgePID: Int32,
                       services: [[UInt8]] = []) -> [Message] {
        guard call.type == .methodCall else { return [] }
        let quiet = call.flags.contains(.noReplyExpected)
        var signals: [Message] = []
        func ok(_ body: [DBusValue] = []) -> [Message] {
            (quiet ? [] : [reply(to: call, peer, body)]) + signals
        }
        func fail(_ name: String, _ text: String) -> [Message] {
            quiet ? [] : [error(to: call, peer, name, text)]
        }
        func text(_ i: Int) -> [UInt8]? {
            guard i < call.body.count, case .string(let s) = call.body[i] else { return nil }
            return s
        }
        let iface = call.interface ?? Array(Self.interface.utf8)
        let member = String(decoding: call.member ?? [], as: UTF8.self)

        switch (String(decoding: iface, as: UTF8.self), member) {
        case (Self.interface, "Hello"):
            guard !peer.greeted else { return fail(Error.failed, "Hello twice") }
            peer.greeted = true
            signals.append(signal("NameAcquired", to: peer, [.string(peer.unique)]))
            return ok([.string(peer.unique)])
        case (Self.interface, "RequestName"):
            guard let name = text(0), DBusText.isValidBusName(name), name.first != UInt8(ascii: ":"),
                  name != Driver.name else {
                return fail(Error.invalidArgs, "not a name that can be owned")
            }
            if services.contains(name) { return ok([.uint32(3)]) }      // exists: the desktop's
            if peer.names.contains(name) { return ok([.uint32(4)]) }   // already the owner
            guard peer.names.count < maxNames else {
                return fail(Error.limitsExceeded, "a connection may own \(maxNames) names here")
            }
            peer.names.append(name)
            signals.append(signal("NameAcquired", to: peer, [.string(name)]))
            return ok([.uint32(1)])                                    // the primary owner
        case (Self.interface, "ReleaseName"):
            guard let name = text(0), DBusText.isValidBusName(name) else {
                return fail(Error.invalidArgs, "not a name")
            }
            guard let i = peer.names.firstIndex(of: name) else { return ok([.uint32(2)]) }   // no such name
            peer.names.remove(at: i)
            signals.append(signal("NameLost", to: peer, [.string(name)]))
            return ok([.uint32(1)])
        case (Self.interface, "GetNameOwner"):
            guard let name = text(0) else { return fail(Error.invalidArgs, "no name") }
            guard let owner = owner(of: name, peer, bridge, services) else {
                return fail(Error.nameHasNoOwner, "\(String(decoding: name, as: UTF8.self)) has no owner here")
            }
            return ok([.string(owner)])
        case (Self.interface, "NameHasOwner"):
            guard let name = text(0) else { return fail(Error.invalidArgs, "no name") }
            return ok([.boolean(owner(of: name, peer, bridge, services) != nil)])
        case (Self.interface, "ListNames"):
            let names = [Driver.name, bridge, peer.unique] + services + peer.names
            return ok([.array(.string, names.map { .string($0) })])
        case (Self.interface, "ListActivatableNames"):
            return ok([.array(.string, ([Driver.name] + services).map { .string($0) })])
        case (Self.interface, "StartServiceByName"):
            return fail(Error.serviceUnknown, "the bridge starts nothing by name")
        case (Self.interface, "UpdateActivationEnvironment"):
            return fail(Error.accessDenied, "the bridge starts nothing, so has no environment")
        case (Self.interface, "AddMatch"):
            guard let rule = text(0), rule.count <= maxRuleBytes else {
                return fail(Error.matchRuleInvalid, "not a rule the bridge takes")
            }
            guard peer.rules.count < maxRules else {
                return fail(Error.limitsExceeded, "a connection may have \(maxRules) rules here")
            }
            peer.rules.append(rule)
            return ok()
        case (Self.interface, "RemoveMatch"):
            guard let rule = text(0), let i = peer.rules.firstIndex(of: rule) else {
                return fail(Error.matchRuleNotFound, "no such rule")
            }
            peer.rules.remove(at: i)
            return ok()
        case (Self.interface, "GetId"):
            return ok([.string(guid)])
        case (Self.interface, "GetConnectionUnixUser"), (Self.interface, "GetConnectionUnixProcessID"),
             (Self.interface, "GetConnectionCredentials"):
            // About itself, or about the bridge, which calls it.
            guard let name = text(0), owner(of: name, peer, bridge, services) != nil, name != Driver.name else {
                return fail(Error.nameHasNoOwner, "no connection you may ask about")
            }
            let (uid, pid) = owner(of: name, peer, bridge, services) == bridge ? (bridgeUID, Optional(bridgePID)) : (peer.uid, peer.pid)
            switch member {
            case "GetConnectionUnixUser": return ok([.uint32(uid)])
            case "GetConnectionUnixProcessID":
                guard let pid else { return fail(Error.failed, "the system did not say") }
                return ok([.uint32(UInt32(bitPattern: pid))])
            default:
                var entries: [DBusValue] = [.dictEntry(key: .string(Array("UnixUserID".utf8)), value: .variant(.uint32(uid)))]
                if let pid {
                    entries.append(.dictEntry(key: .string(Array("ProcessID".utf8)),
                                              value: .variant(.uint32(UInt32(bitPattern: pid)))))
                }
                return ok([.array(.dictEntry(key: .string, value: .variant), entries)])
            }
        case ("org.freedesktop.DBus.Monitoring", "BecomeMonitor"):
            return fail(Error.accessDenied, "nobody watches anybody through the bridge")
        case ("org.freedesktop.DBus.Peer", "Ping"):
            return ok()
        case ("org.freedesktop.DBus.Peer", "GetMachineId"):
            return ok([.string(guid)])
        case ("org.freedesktop.DBus.Introspectable", "Introspect"):
            return ok([.string(Array(introspection.utf8))])
        case ("org.freedesktop.DBus.Properties", "GetAll"):
            return ok([.array(.dictEntry(key: .string, value: .variant), [])])
        case ("org.freedesktop.DBus.Properties", _):
            return fail(Error.unknownProperty, "the bridge publishes no properties")
        default:
            return fail(Error.unknownMethod, "the bridge does not answer \(String(decoding: iface, as: UTF8.self)).\(member)")
        }
    }

    /// Who owns `name`, as this connection may know: itself, the bridge, or
    /// the driver. Every other connection is invisible.
    static func owner(of name: [UInt8], _ peer: DriverPeer, _ bridge: [UInt8], _ services: [[UInt8]] = []) -> [UInt8]? {
        if name == Driver.name { return Driver.name }
        if name == bridge || services.contains(name) { return bridge }
        return peer.owns(name) ? peer.unique : nil
    }

    // MARK: the driver's own messages (serial 1 until the connection numbers them)

    static func reply(to call: Message, _ peer: DriverPeer, _ body: [DBusValue]) -> Message {
        var m = Message(type: .methodReturn, serial: 1, replySerial: call.serial, body: body)
        m.sender = Driver.name
        m.destination = peer.unique
        return m
    }

    static func error(to call: Message, _ peer: DriverPeer, _ name: String, _ text: String) -> Message {
        var m = Message(type: .error, serial: 1, errorName: name, replySerial: call.serial,
                        body: [.string(Array(text.utf8))])
        m.sender = Driver.name
        m.destination = peer.unique
        return m
    }

    static func signal(_ member: String, to peer: DriverPeer, _ body: [DBusValue]) -> Message {
        var m = Message(type: .signal, serial: 1, path: path, interface: interface, member: member, body: body)
        m.sender = Driver.name
        m.destination = peer.unique
        return m
    }

    static let introspection = """
    <!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
     "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
    <node>
      <interface name="org.freedesktop.DBus">
        <method name="Hello"><arg direction="out" type="s"/></method>
        <method name="RequestName"><arg direction="in" type="s"/><arg direction="in" type="u"/><arg direction="out" type="u"/></method>
        <method name="ReleaseName"><arg direction="in" type="s"/><arg direction="out" type="u"/></method>
        <method name="GetNameOwner"><arg direction="in" type="s"/><arg direction="out" type="s"/></method>
        <method name="NameHasOwner"><arg direction="in" type="s"/><arg direction="out" type="b"/></method>
        <method name="ListNames"><arg direction="out" type="as"/></method>
        <method name="AddMatch"><arg direction="in" type="s"/></method>
        <method name="RemoveMatch"><arg direction="in" type="s"/></method>
        <method name="GetId"><arg direction="out" type="s"/></method>
        <signal name="NameOwnerChanged"><arg type="s"/><arg type="s"/><arg type="s"/></signal>
        <signal name="NameLost"><arg type="s"/></signal>
        <signal name="NameAcquired"><arg type="s"/></signal>
      </interface>
      <interface name="org.freedesktop.DBus.Peer">
        <method name="Ping"/>
        <method name="GetMachineId"><arg direction="out" type="s"/></method>
      </interface>
    </node>
    """
}
