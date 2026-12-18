// SPDX-License-Identifier: BSD-2-Clause
//
// `org.freedesktop.portal.FileChooser` (PHASE5 T3): a foreign application
// asks for a file to open or a name to save, and gets Otorongo's own Open or
// Save panel instead of drawing one of its own. The bridge only parses the
// request and builds the answer; the panel is a program of its own
// (`oto-filechooser`, an AppKit app), run by the backend with the request on
// its command line, which writes its answer on its standard output: `ok`
// or `cancel` and a NUL, then each chosen path and a NUL. The answer is
// bytes; no path is ever treated as text on the way (FILE names are not
// always UTF-8).
//
// Not offered: SaveFiles (several names into one folder), choices
// (combo boxes in the dialog), and the `current_filter` answer; a filter
// chosen in the panel is applied there and not reported.

import DBusWire

/// What an application asked a file chooser for.
@_spi(Otorongo)
public struct FileChooserRequest: Equatable, Sendable {
    public enum Kind: String, Sendable { case open, save }
    public var kind: Kind = .open
    public var title = ""
    public var acceptLabel = ""
    public var multiple = false
    public var directory = false
    /// The name a save starts with.
    public var currentName = ""
    /// The folder to start in, as bytes (a path).
    public var currentFolder: [UInt8] = []
    /// Filters: a label, and the glob patterns (`*.txt`) it takes. MIME-type filters are
    /// left out: this desktop has no MIME database to ask.
    public var filters: [(label: String, patterns: [String])] = []

    public init() {}

    public static func == (a: Self, b: Self) -> Bool {
        a.kind == b.kind && a.title == b.title && a.acceptLabel == b.acceptLabel && a.multiple == b.multiple
            && a.directory == b.directory && a.currentName == b.currentName && a.currentFolder == b.currentFolder
            && a.filters.map(\.label) == b.filters.map(\.label) && a.filters.map(\.patterns) == b.filters.map(\.patterns)
    }
}

/// What the person chose: each path as bytes.
@_spi(Otorongo)
public struct FileChooserResult: Equatable, Sendable {
    public var paths: [[UInt8]]
    public init(paths: [[UInt8]]) { self.paths = paths }
}

enum PortalFileChooser {
    /// The command line that puts `request` to the panel program.
    static func arguments(_ r: FileChooserRequest) -> [String] {
        var a = [r.kind.rawValue]
        if r.multiple { a.append("--multiple") }
        if r.directory { a.append("--directory") }
        if !r.title.isEmpty { a += ["--title", r.title] }
        if !r.acceptLabel.isEmpty { a += ["--accept", r.acceptLabel] }
        if !r.currentName.isEmpty { a += ["--name", r.currentName] }
        if !r.currentFolder.isEmpty { a += ["--folder", String(decoding: r.currentFolder, as: UTF8.self)] }
        for f in r.filters.prefix(16) { a += ["--filter", f.label + "\u{1}" + f.patterns.prefix(32).joined(separator: "\u{1}")] }
        return a
    }

    /// The panel program's answer: nil for a cancelled or unreadable one.
    static func parse(_ output: [UInt8]) -> FileChooserResult? {
        var fields: [[UInt8]] = []
        var current: [UInt8] = []
        for b in output {
            if b == 0 { fields.append(current); current = [] } else { current.append(b) }
        }
        guard fields.first == Array("ok".utf8), fields.count > 1 else { return nil }
        let paths = fields.dropFirst().filter { $0.first == UInt8(ascii: "/") }
        return paths.isEmpty ? nil : FileChooserResult(paths: Array(paths))
    }

    /// `file://` and the path's bytes, percent-encoded but for what a URI keeps.
    static func uri(_ path: [UInt8]) -> [UInt8] {
        var out = Array("file://".utf8)
        let hex = Array("0123456789ABCDEF".utf8)
        for b in path {
            let keep = (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A)
                || b == 0x2F || b == 0x2D || b == 0x2E || b == 0x5F || b == 0x7E
            if keep { out.append(b) } else { out += [0x25, hex[Int(b >> 4)], hex[Int(b & 15)]] }
        }
        return out
    }

    /// The options of OpenFile or SaveFile, as a request; nil when they are malformed.
    static func request(_ kind: FileChooserRequest.Kind, title: String, options o: [String: DBusValue]) -> FileChooserRequest? {
        var r = FileChooserRequest()
        r.kind = kind
        r.title = title
        func text(_ key: String) -> String? {
            if case .string(let b)? = o[key] { return String(decoding: b, as: UTF8.self) }
            return nil
        }
        func flag(_ key: String) -> Bool { if case .boolean(let b)? = o[key] { return b }; return false }
        r.acceptLabel = text("accept_label") ?? ""
        r.multiple = flag("multiple") && kind == .open
        r.directory = flag("directory") && kind == .open
        r.currentName = text("current_name") ?? ""
        // The folder and file are `ay`: NUL-terminated paths.
        for key in ["current_folder", "current_file"] {
            let bytes: [UInt8]?
            switch o[key] {
            case .bytes(let b)?: bytes = b
            case .array(_, let items)?: bytes = items.compactMap { if case .byte(let b) = $0 { b } else { nil } }
            default: bytes = nil
            }
            if var b = bytes, !b.isEmpty {
                while b.last == 0 { b.removeLast() }
                if key == "current_folder" { r.currentFolder = b }
                else if let slash = b.lastIndex(of: 0x2F) {
                    r.currentFolder = Array(b[..<slash])
                    if r.currentName.isEmpty { r.currentName = String(decoding: b[(slash + 1)...], as: UTF8.self) }
                }
            }
        }
        // `a(sa(us))`: label, then (kind, pattern); kind 0 is a glob, 1 a MIME type.
        if case .array(_, let list)? = o["filters"] {
            guard list.count <= 64 else { return nil }
            for case .structure(let parts) in list {
                guard parts.count == 2, case .string(let label) = parts[0], case .array(_, let rules) = parts[1] else { return nil }
                var globs: [String] = []
                for case .structure(let rule) in rules.prefix(64) {
                    if rule.count == 2, case .uint32(0) = rule[0], case .string(let g) = rule[1] { globs.append(String(decoding: g, as: UTF8.self)) }
                }
                if !globs.isEmpty { r.filters.append((String(decoding: label, as: UTF8.self), globs)) }
            }
        }
        return r
    }
}

extension PortalService {
    static let fileChooserInterface = "org.freedesktop.portal.FileChooser"
    static let fileChooserVersion: UInt32 = 4

    func fileChooserCall(_ c: PortalCall, _ id: ConnectionID, _ respond: @escaping (ServiceReply) -> Void) {
        switch c.member {
        case "OpenFile", "SaveFile":
            guard c.body.count == 3, PortalArgs.string(c.body[0], max: limits.maxShortBytes) != nil,
                  let title = PortalArgs.string(c.body[1], max: limits.maxValueBytes),
                  let options = PortalArgs.options(c.body[2], limits),
                  let request = PortalFileChooser.request(c.member == "OpenFile" ? .open : .save, title: title, options: options)
            else {
                return respond(.error(PortalError.invalidArgs, "\(c.member) takes a window, a title and options"))
            }
            guard let path = newRequest(for: id, options, respond) else { return }
            respond(.reply([.objectPath(Array(path.utf8))]))
            backend.chooseFiles(request, owner: id) { [weak self] result, why in
                if result == nil, !why.isEmpty { self?.say("FileChooser: \(why)") }
                self?.respondToRequest(path, id, result == nil ? (why.isEmpty ? 1 : 2) : 0, results: result.map {
                    [.dictEntry(key: .string(Array("uris".utf8)),
                                value: .variant(.array(.string, $0.paths.map { .string(PortalFileChooser.uri($0)) })))]
                } ?? [])
            }
        case "SaveFiles":
            respond(.error(PortalError.notSupported, "SaveFiles is not offered; ask SaveFile"))
        default:
            respond(.error(PortalError.unknownMethod, "no such method"))
        }
    }
}
