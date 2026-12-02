// SPDX-License-Identifier: BSD-2-Clause
//
// What the portals share (PHASE4 S7): the limits on what an application may
// send, reading arguments as bytes, URIs, and the answers every object
// gives alike. Pure: nothing here touches a socket.

import DBusWire

#if canImport(Glibc)
import Glibc
#endif

/// The limits on what the portals accept. All of it is dropped with the
/// connection that held it.
@_spi(Otorongo)
public struct PortalLimits: Sendable {
    /// Requests one connection may have open at once.
    public var maxRequestsPerConnection = 16
    /// A URI, as FileManager1 and OpenURI take it.
    public var maxURIBytes = 4096
    /// A window identifier (`parent_window`) and a startup id.
    public var maxShortBytes = 256
    /// Entries in an options dictionary, and the longest key and string value.
    public var maxOptions = 32
    public var maxKeyBytes = 64
    public var maxValueBytes = 4096
    /// URIs in one FileManager1 call.
    public var maxItems = 32
    /// Namespaces named in one ReadAll.
    public var maxPatterns = 16
    /// Connections that hear `SettingChanged`.
    public var maxListeners = 64
    public init() {}
}

enum PortalError {
    static let invalidArgs = "org.freedesktop.DBus.Error.InvalidArgs"
    static let unknownMethod = "org.freedesktop.DBus.Error.UnknownMethod"
    static let unknownObject = "org.freedesktop.DBus.Error.UnknownObject"
    static let unknownInterface = "org.freedesktop.DBus.Error.UnknownInterface"
    static let unknownProperty = "org.freedesktop.DBus.Error.UnknownProperty"
    static let propertyReadOnly = "org.freedesktop.DBus.Error.PropertyReadOnly"
    static let limits = "org.freedesktop.DBus.Error.LimitsExceeded"
    static let notSupported = "org.freedesktop.DBus.Error.NotSupported"
    static let fileNotFound = "org.freedesktop.DBus.Error.FileNotFound"
    static let notFound = "org.freedesktop.portal.Error.NotFound"
    static let failed = "org.freedesktop.portal.Error.Failed"
}

/// A call's addressing and arguments, as bytes.
struct PortalCall {
    let path: String
    let interface: String
    let member: String
    let body: [DBusValue]

    init(_ m: Message) {
        path = String(decoding: m.path ?? [], as: UTF8.self)
        interface = String(decoding: m.interface ?? [], as: UTF8.self)
        member = String(decoding: m.member ?? [], as: UTF8.self)
        body = m.body
    }
}

enum PortalArgs {
    static func string(_ v: DBusValue?, max: Int) -> String? {
        guard case .string(let b)? = v, b.count <= max else { return nil }
        return String(decoding: b, as: UTF8.self)
    }

    /// `a{sv}`, bounded: keys and the values that are strings are limited,
    /// and anything else a value holds is kept as it is.
    static func options(_ v: DBusValue?, _ limits: PortalLimits) -> [String: DBusValue]? {
        guard case .array(PortalSettings.entryType, let entries)? = v, entries.count <= limits.maxOptions else { return nil }
        var out: [String: DBusValue] = [:]
        for e in entries {
            guard case .dictEntry(.string(let k), .variant(let value)) = e, k.count <= limits.maxKeyBytes else { return nil }
            if case .string(let s) = value, s.count > limits.maxValueBytes { return nil }
            out[String(decoding: k, as: UTF8.self)] = value
        }
        return out
    }

    /// `as`, bounded.
    static func strings(_ v: DBusValue?, count: Int, bytes: Int) -> [String]? {
        guard case .array(.string, let items)? = v, items.count <= count else { return nil }
        var out: [String] = []
        for i in items {
            guard case .string(let b) = i, b.count <= bytes else { return nil }
            out.append(String(decoding: b, as: UTF8.self))
        }
        return out
    }
}

/// A URI, taken apart as bytes.
enum PortalURI {
    /// What it is, as far as a portal acts on it.
    enum Kind: Equatable {
        /// `http`, `https` or `mailto`.
        case link(scheme: String)
        /// `file:` with a path on this machine.
        case file(path: String)
        /// Anything else.
        case unsupported
    }

    /// RFC 3986's scheme, lower-cased: nil when `uri` has none, or any byte
    /// that a URI may not hold (controls, space, DEL, non-ASCII).
    static func scheme(_ uri: [UInt8]) -> String? {
        guard !uri.isEmpty, uri.allSatisfy({ $0 > 0x20 && $0 < 0x7F }) else { return nil }
        guard let colon = uri.firstIndex(of: UInt8(ascii: ":")), colon > 0 else { return nil }
        let s = uri[..<colon]
        guard isLetter(s.first!), s.allSatisfy({ isLetter($0) || isDigit($0) || $0 == 0x2B || $0 == 0x2D || $0 == 0x2E }) else {
            return nil
        }
        return String(decoding: s.map { $0 | (isLetter($0) ? 0x20 : 0) }, as: UTF8.self)
    }

    static func classify(_ uri: [UInt8]) -> Kind {
        guard let scheme = scheme(uri) else { return .unsupported }
        switch scheme {
        case "http", "https":
            // Something after `//`: a link with no host opens nothing.
            let rest = uri.dropFirst(scheme.utf8.count + 1)
            return rest.starts(with: [0x2F, 0x2F]) && rest.count > 2 ? .link(scheme: scheme) : .unsupported
        case "mailto":
            return uri.count > "mailto:".utf8.count ? .link(scheme: scheme) : .unsupported
        case "file":
            return localPath(uri).map { .file(path: $0) } ?? .unsupported
        default:
            return .unsupported
        }
    }

    /// The path a `file:` URI names on this machine: its host empty or
    /// `localhost`, its path absolute, percent-decoded to UTF-8 with no NUL
    /// and no `.` or `..` part; a query or fragment is left off.
    static func localPath(_ uri: [UInt8]) -> String? {
        let prefix = Array("file://".utf8)
        guard uri.count > prefix.count, Array(uri.prefix(prefix.count)).lowercased() == prefix else { return nil }
        var rest = uri.dropFirst(prefix.count)
        if let cut = rest.firstIndex(where: { $0 == UInt8(ascii: "?") || $0 == UInt8(ascii: "#") }) { rest = rest[..<cut] }
        guard let slash = rest.firstIndex(of: UInt8(ascii: "/")) else { return nil }
        let host = Array(rest[..<slash]).lowercased()
        guard host.isEmpty || host == Array("localhost".utf8) else { return nil }
        var path: [UInt8] = []
        var i = rest.index(after: slash)
        path.append(UInt8(ascii: "/"))
        while i < rest.endIndex {
            let b = rest[i]
            if b == UInt8(ascii: "%") {
                guard rest.distance(from: i, to: rest.endIndex) >= 3,
                      let hi = hexValue(rest[rest.index(i, offsetBy: 1)]), let lo = hexValue(rest[rest.index(i, offsetBy: 2)])
                else { return nil }
                path.append(hi << 4 | lo)
                i = rest.index(i, offsetBy: 3)
            } else {
                path.append(b)
                i = rest.index(after: i)
            }
        }
        guard !path.contains(0), DBusText.isValidString(path) else { return nil }
        let parts = path.split(separator: UInt8(ascii: "/"), omittingEmptySubsequences: false).dropFirst()
        guard !parts.contains(where: { $0 == [0x2E] || $0 == [0x2E, 0x2E] }) else { return nil }
        // No trailing slash but for the root.
        while path.count > 1, path.last == UInt8(ascii: "/") { path.removeLast() }
        return String(decoding: path, as: UTF8.self)
    }

    private static func isLetter(_ b: UInt8) -> Bool { (b | 0x20) >= 0x61 && (b | 0x20) <= 0x7A }
    private static func isDigit(_ b: UInt8) -> Bool { b >= 0x30 && b <= 0x39 }
    private static func hexValue(_ b: UInt8) -> UInt8? {
        switch b {
        case 0x30...0x39: b - 0x30
        case 0x41...0x46: b - 0x41 + 10
        case 0x61...0x66: b - 0x61 + 10
        default: nil
        }
    }
}

extension Array where Element == UInt8 {
    /// ASCII lower case.
    fileprivate func lowercased() -> [UInt8] { map { $0 >= 0x41 && $0 <= 0x5A ? $0 | 0x20 : $0 } }
}

/// What kind of thing is at a path (the portals open plain files and show
/// folders, nothing else).
enum PortalFileKind { case file, directory, other }

func portalFileKind(_ path: String) -> PortalFileKind? {
    var status = stat()
    guard unsafe stat(path, &status) == 0 else { return nil }
    switch status.st_mode & S_IFMT {
    case S_IFREG: return .file
    case S_IFDIR: return .directory
    default: return .other
    }
}

/// The three interfaces every object answers.
enum PortalStandard {
    /// The reply for a Peer, Introspectable or Properties call, or nil when
    /// the call is for something else. `properties` gives `interface`'s
    /// properties, or nil for an interface the object doesn't have.
    static func answer(_ call: Message, c: PortalCall, machineID: [UInt8], introspection: String,
                       properties: (String) -> [String: DBusValue]?) -> ServiceReply? {
        if let r = StandardInterfaces.peer(call, machineID: machineID) { return r }
        if let r = StandardInterfaces.introspect(call, introspection) { return r }
        guard c.interface == "org.freedesktop.DBus.Properties" else { return nil }
        switch c.member {
        case "Get":
            guard c.body.count == 2, case .string(let i)? = c.body.first, case .string(let p) = c.body[1] else {
                return .error(PortalError.invalidArgs, "Get takes an interface and a property")
            }
            guard let all = properties(String(decoding: i, as: UTF8.self)) else {
                return .error(PortalError.unknownInterface, "no such interface")
            }
            guard let v = all[String(decoding: p, as: UTF8.self)] else {
                return .error(PortalError.unknownProperty, "no such property")
            }
            return .reply([.variant(v)])
        case "GetAll":
            guard c.body.count == 1, case .string(let i)? = c.body.first else {
                return .error(PortalError.invalidArgs, "GetAll takes an interface")
            }
            guard let all = properties(String(decoding: i, as: UTF8.self)) else {
                return .error(PortalError.unknownInterface, "no such interface")
            }
            let rows = all.keys.sorted().map { DBusValue.dictEntry(key: .string(Array($0.utf8)), value: .variant(all[$0]!)) }
            return .reply([.array(PortalSettings.entryType, rows)])
        case "Set":
            return .error(PortalError.propertyReadOnly, "the desktop's properties can't be set")
        default:
            return .error(PortalError.unknownMethod, "no such method")
        }
    }
}
