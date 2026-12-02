// SPDX-License-Identifier: BSD-2-Clause
//
// `org.freedesktop.portal.Desktop` (PHASE4 S7, FOREIGN-APPS §3): the portals
// a foreign application finds on its session "bus", for the few things that
// can be answered honestly here:
//
//   Settings  the look: color-scheme, accent-color, contrast, the fonts.
//   OpenURI   a link, or a plain file, in what opens it; a folder in the
//             Finder.
//
//   FileChooser  OpenFile and SaveFile, answered with Otorongo's own panels
//             (PortalFileChooser.swift, PHASE5 T3).
//
// Screenshot is not here and is not advertised: it needs a capture UI that
// the desktop doesn't have, and an application that finds no such interface
// does without. Inhibit, Notification and the rest are not here either.
//
// A call that starts something answers with a Request object (the path the
// spec names, `…/request/<sender>/<token>`), then says `Response(u, a{sv})`
// on it once, and the object goes. Requests are bounded per connection and
// go with it. Descriptors are never forwarded to the bridge's services
// (DBusServer closes each message's as it reads it), so OpenFile and
// OpenDirectory, which take one, are refused and say so.

import DBusWire

@_spi(Otorongo)
public final class PortalService: BusService {
    public static let name = "org.freedesktop.portal.Desktop"
    static let objectPath = "/org/freedesktop/portal/desktop"
    static let requestPrefix = "/org/freedesktop/portal/desktop/request/"
    static let settingsInterface = "org.freedesktop.portal.Settings"
    static let openURIInterface = "org.freedesktop.portal.OpenURI"
    static let requestInterface = "org.freedesktop.portal.Request"
    /// The interfaces' versions: what an application reads from `version`
    /// decides which of their methods it calls.
    static let settingsVersion: UInt32 = 2
    static let openURIVersion: UInt32 = 4

    public let names = [Array(PortalService.name.utf8)]
    public var paths: [[UInt8]] { [Array(Self.objectPath.utf8)] }
    let backend: PortalBackend
    let limits: PortalLimits
    private let machineID: [UInt8]
    private let send: (Message, ConnectionID) -> Void
    private var settings: PortalSettings
    private var listeners: Set<ConnectionID> = []
    var requests: [String: ConnectionID] = [:]
    private var counter: UInt64 = 0
    private let fileKind: (String) -> PortalFileKind?
    public var say: (String) -> Void = { _ in }

    /// `send` puts a message (a signal, addressed to the connection) on a
    /// connection: `DBusServer.send(_:to:)`.
    init(backend: PortalBackend, machineID: [UInt8], send: @escaping (Message, ConnectionID) -> Void,
         settings: PortalSettings = .aqua, limits: PortalLimits = PortalLimits(),
         fileKind: @escaping (String) -> PortalFileKind? = portalFileKind) {
        self.backend = backend
        self.machineID = machineID
        self.send = send
        self.settings = settings
        self.limits = limits
        self.fileKind = fileKind
    }

    /// The requests open now.
    var requestCount: Int { requests.count }

    // MARK: - Calls

    public func handle(_ call: Message, from id: ConnectionID, respond: @escaping (ServiceReply) -> Void) {
        let c = PortalCall(call)
        guard call.type == .methodCall else { return }
        if c.path == Self.objectPath {
            if let r = PortalStandard.answer(call, c: c, machineID: machineID, introspection: Self.introspection,
                                             properties: Self.properties) {
                return respond(r)
            }
            switch c.interface {
            case Self.settingsInterface: return settingsCall(c, id, respond)
            case Self.openURIInterface: return openURICall(c, id, respond)
            case Self.fileChooserInterface: return fileChooserCall(c, id, respond)
            default: return respond(.error(PortalError.unknownInterface, "no such interface"))
            }
        }
        if c.path.hasPrefix(Self.requestPrefix), let owner = requests[c.path] {
            if let r = PortalStandard.answer(call, c: c, machineID: machineID, introspection: Self.requestIntrospection,
                                             properties: { _ in nil }) {
                return respond(r)
            }
            guard c.interface == Self.requestInterface, c.member == "Close" else {
                return respond(.error(PortalError.unknownMethod, "no such method"))
            }
            // Only the one who asked may end it. The path names the asker,
            // but a path is only text.
            guard owner == id else { return respond(.error(PortalError.unknownObject, "no such request")) }
            requests[c.path] = nil
            return respond(.reply([]))
        }
        respond(.error(PortalError.unknownObject, "no such object"))
    }

    public func closed(_ id: ConnectionID) {
        for (path, owner) in requests where owner == id { requests[path] = nil }
        listeners.remove(id)
        backend.cancel(owner: id)
    }

    // MARK: - Settings

    private func settingsCall(_ c: PortalCall, _ id: ConnectionID, _ respond: @escaping (ServiceReply) -> Void) {
        func namespaceAndKey() -> (String, String)? {
            guard c.body.count == 2, let n = PortalArgs.string(c.body[0], max: PortalSettings.maxPatternBytes),
                  let k = PortalArgs.string(c.body[1], max: PortalSettings.maxPatternBytes) else { return nil }
            return (n, k)
        }
        switch c.member {
        case "ReadAll":
            guard c.body.count == 1,
                  let patterns = PortalArgs.strings(c.body[0], count: limits.maxPatterns, bytes: PortalSettings.maxPatternBytes)
            else { return respond(.error(PortalError.invalidArgs, "ReadAll takes up to \(limits.maxPatterns) namespaces")) }
            listen(id)
            respond(.reply([settings.readAll(patterns)]))
        case "ReadOne", "Read":
            guard let (n, k) = namespaceAndKey() else {
                return respond(.error(PortalError.invalidArgs, "\(c.member) takes a namespace and a key"))
            }
            guard let v = settings.read(n, k) else {
                return respond(.error(PortalError.notFound, "Requested setting not found"))
            }
            listen(id)
            // The deprecated Read wraps the value in a second variant.
            respond(.reply([c.member == "Read" ? .variant(.variant(v)) : .variant(v)]))
        default:
            respond(.error(PortalError.unknownMethod, "no such method"))
        }
    }

    private func listen(_ id: ConnectionID) {
        if listeners.count < limits.maxListeners { listeners.insert(id) }
    }

    /// A setting has changed (the theme was switched): the connections that
    /// have asked about settings hear `SettingChanged`.
    func settingChanged(_ namespace: String, _ key: String, _ value: DBusValue) {
        settings.values[namespace, default: [:]][key] = value
        for id in listeners.sorted() {
            send(Message(type: .signal, serial: 1, path: Self.objectPath, interface: Self.settingsInterface,
                         member: "SettingChanged", destination: ":1.\(id)",
                         body: [.string(Array(namespace.utf8)), .string(Array(key.utf8)), .variant(value)]), id)
        }
    }

    // MARK: - OpenURI

    private func openURICall(_ c: PortalCall, _ id: ConnectionID, _ respond: @escaping (ServiceReply) -> Void) {
        switch c.member {
        case "OpenURI":
            guard c.body.count == 3, PortalArgs.string(c.body[0], max: limits.maxShortBytes) != nil,
                  case .string(let uri) = c.body[1], uri.count <= limits.maxURIBytes,
                  let options = PortalArgs.options(c.body[2], limits) else {
                return respond(.error(PortalError.invalidArgs,
                                      "OpenURI takes a window, a URI of at most \(limits.maxURIBytes) bytes and options"))
            }
            guard let path = newRequest(for: id, options, respond) else { return }
            respond(.reply([.objectPath(Array(path.utf8))]))
            start(path, id, uri)
        case "OpenFile", "OpenDirectory":
            respond(.error(PortalError.notSupported,
                           "the bridge is never sent a descriptor; ask OpenURI with a file: URI"))
        case "SchemeSupported":
            guard c.body.count == 2, let scheme = PortalArgs.string(c.body[0], max: 32),
                  PortalArgs.options(c.body[1], limits) != nil else {
                return respond(.error(PortalError.invalidArgs, "SchemeSupported takes a scheme and options"))
            }
            respond(.reply([.boolean(["http", "https", "mailto", "file"].contains(scheme.lowercased()))]))
        default:
            respond(.error(PortalError.unknownMethod, "no such method"))
        }
    }

    /// The request's object path; or an error is sent and this is nil.
    func newRequest(for id: ConnectionID, _ options: [String: DBusValue],
                            _ respond: (ServiceReply) -> Void) -> String? {
        var token: String
        if let t = options["handle_token"] {
            guard case .string(let b) = t, (1...64).contains(b.count), b.allSatisfy(Self.isTokenByte) else {
                respond(.error(PortalError.invalidArgs, "handle_token is letters, digits and _, up to 64"))
                return nil
            }
            token = String(decoding: b, as: UTF8.self)
        } else {
            counter += 1
            token = "oto\(counter)"
        }
        guard requests.values.filter({ $0 == id }).count < limits.maxRequestsPerConnection else {
            respond(.error(PortalError.limits, "a connection may have \(limits.maxRequestsPerConnection) requests open"))
            return nil
        }
        let path = Self.requestPrefix + "1_\(id)/" + token
        guard requests[path] == nil else {
            respond(.error(PortalError.invalidArgs, "a request with that handle_token is open"))
            return nil
        }
        requests[path] = id
        return path
    }

    private static func isTokenByte(_ b: UInt8) -> Bool {
        (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A) || b == 0x5F
    }

    /// Decide what `uri` is, and do it; the request says `Response` when it
    /// is done.
    private func start(_ path: String, _ id: ConnectionID, _ uri: [UInt8]) {
        let done: (Bool, String) -> Void = { [weak self] ok, why in
            if !ok { self?.say("OpenURI: \(why)") }
            self?.respondToRequest(path, id, ok ? 0 : 2)
        }
        switch PortalURI.classify(uri) {
        case .link(let scheme):
            backend.openLink(String(decoding: uri, as: UTF8.self), scheme: scheme, owner: id, done: done)
        case .file(let file):
            switch fileKind(file) {
            case .file?: backend.openDocument(file, owner: id, done: done)
            case .directory?: backend.reveal([file], owner: id, done: done)
            case .other?, nil: done(false, "\(file) is not a file or folder that exists")
            }
        case .unsupported:
            done(false, "a URI this desktop doesn't open")
        }
    }

    /// `Response` on the request, once; then the object goes. Nothing is
    /// said for one that was closed or whose connection has gone.
    func respondToRequest(_ path: String, _ id: ConnectionID, _ code: UInt32, results: [DBusValue] = []) {
        guard requests[path] == id else { return }
        requests[path] = nil
        send(Message(type: .signal, serial: 1, path: path, interface: Self.requestInterface, member: "Response",
                     destination: ":1.\(id)",
                     body: [.uint32(code), .array(PortalSettings.entryType, results)]), id)
    }

    // MARK: - Introspection

    static func properties(_ interface: String) -> [String: DBusValue]? {
        switch interface {
        case settingsInterface: ["version": .uint32(settingsVersion)]
        case openURIInterface: ["version": .uint32(openURIVersion)]
        case fileChooserInterface: ["version": .uint32(fileChooserVersion)]
        default: nil
        }
    }

    static let peerXML = """
      <interface name="org.freedesktop.DBus.Peer">
        <method name="Ping"/>
        <method name="GetMachineId"><arg type="s" direction="out"/></method>
      </interface>
      <interface name="org.freedesktop.DBus.Introspectable">
        <method name="Introspect"><arg type="s" direction="out"/></method>
      </interface>
    """

    static let introspection = """
    <!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
    <node>
    \(peerXML)
      <interface name="org.freedesktop.DBus.Properties">
        <method name="Get"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
        <method name="GetAll"><arg type="s" direction="in"/><arg type="a{sv}" direction="out"/></method>
        <method name="Set"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/></method>
      </interface>
      <interface name="org.freedesktop.portal.Settings">
        <method name="ReadAll"><arg type="as" name="namespaces" direction="in"/><arg type="a{sa{sv}}" name="value" direction="out"/></method>
        <method name="Read"><arg type="s" name="namespace" direction="in"/><arg type="s" name="key" direction="in"/><arg type="v" name="value" direction="out"/></method>
        <method name="ReadOne"><arg type="s" name="namespace" direction="in"/><arg type="s" name="key" direction="in"/><arg type="v" name="value" direction="out"/></method>
        <signal name="SettingChanged"><arg type="s" name="namespace"/><arg type="s" name="key"/><arg type="v" name="value"/></signal>
        <property name="version" type="u" access="read"><annotation name="org.freedesktop.DBus.Property.EmitsChangedSignal" value="const"/></property>
      </interface>
      <interface name="org.freedesktop.portal.OpenURI">
        <method name="OpenURI"><arg type="s" name="parent_window" direction="in"/><arg type="s" name="uri" direction="in"/><arg type="a{sv}" name="options" direction="in"/><arg type="o" name="handle" direction="out"/></method>
        <method name="OpenFile"><arg type="s" name="parent_window" direction="in"/><arg type="h" name="fd" direction="in"/><arg type="a{sv}" name="options" direction="in"/><arg type="o" name="handle" direction="out"/></method>
        <method name="OpenDirectory"><arg type="s" name="parent_window" direction="in"/><arg type="h" name="fd" direction="in"/><arg type="a{sv}" name="options" direction="in"/><arg type="o" name="handle" direction="out"/></method>
        <method name="SchemeSupported"><arg type="s" name="scheme" direction="in"/><arg type="a{sv}" name="options" direction="in"/><arg type="b" name="supported" direction="out"/></method>
        <property name="version" type="u" access="read"><annotation name="org.freedesktop.DBus.Property.EmitsChangedSignal" value="const"/></property>
      </interface>
      <interface name="org.freedesktop.portal.FileChooser">
        <method name="OpenFile"><arg type="s" name="parent_window" direction="in"/><arg type="s" name="title" direction="in"/><arg type="a{sv}" name="options" direction="in"/><arg type="o" name="handle" direction="out"/></method>
        <method name="SaveFile"><arg type="s" name="parent_window" direction="in"/><arg type="s" name="title" direction="in"/><arg type="a{sv}" name="options" direction="in"/><arg type="o" name="handle" direction="out"/></method>
        <method name="SaveFiles"><arg type="s" name="parent_window" direction="in"/><arg type="s" name="title" direction="in"/><arg type="a{sv}" name="options" direction="in"/><arg type="o" name="handle" direction="out"/></method>
        <property name="version" type="u" access="read"><annotation name="org.freedesktop.DBus.Property.EmitsChangedSignal" value="const"/></property>
      </interface>
    </node>
    """

    static let requestIntrospection = """
    <!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
    <node>
    \(peerXML)
      <interface name="org.freedesktop.portal.Request">
        <method name="Close"/>
        <signal name="Response"><arg type="u" name="response"/><arg type="a{sv}" name="results"/></signal>
      </interface>
    </node>
    """
}

/// The portals on a bridge: what `dbus-bridge` installs.
@_spi(Otorongo)
public enum Portals {
    /// Answer for `org.freedesktop.portal.Desktop` and
    /// `org.freedesktop.FileManager1` on `server`, doing what is asked
    /// through `backend`. False if either name is taken.
    @discardableResult
    public static func install(on server: DBusServer, backend: PortalBackend,
                               say: @escaping (String) -> Void = { _ in }) -> Bool {
        let desktop = PortalService(backend: backend, machineID: server.guid,
                                    send: { [weak server] m, id in server?.send(m, to: id) })
        desktop.say = say
        let files = FileManagerService(backend: backend, machineID: server.guid)
        files.say = say
        return server.register(desktop) && server.register(files)
    }
}
