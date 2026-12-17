// SPDX-License-Identifier: BSD-2-Clause
//
// Where the preference domains are (ADR-0006, spike A's amendment): a domain is one property list,
// `<domain>.plist`, in `$XDG_CONFIG_HOME` when that is an absolute path and `~/.config` otherwise: the file
// `UserDefaults` of the stock Foundation reads and writes, and PrefPaneKit's `PreferenceStore` over it.
//
// Files are read as bytes (`Data`) and parsed as XML or binary property lists by `PropertyListSerialization`;
// a write goes to a temporary file in the same folder and is renamed over the old one, so a reader (or a
// watcher: SystemUIServer watches the files it uses) never sees half a file.

import Foundation

public struct DefaultsError: Error, CustomStringConvertible {
    public let description: String
    public init(_ description: String) { self.description = description }
}

public struct DefaultsStore: Sendable {
    public let directory: String

    public init(directory: String) { self.directory = directory }

    /// The store of a session's environment: `$XDG_CONFIG_HOME` (absolute) or `$HOME/.config`.
    public init(environment: [String: String]) throws(DefaultsError) {
        if let x = environment["XDG_CONFIG_HOME"], x.utf8.first == UInt8(ascii: "/") {
            directory = x
        } else if let home = environment["HOME"], home.utf8.first == UInt8(ascii: "/") {
            directory = home + "/.config"
        } else {
            throw DefaultsError("no home folder (HOME is not set)")
        }
    }

    /// A domain name, or (when it holds a slash) a path to a property list, the `.plist` left off or not.
    func path(of domain: String) throws(DefaultsError) -> String {
        guard !domain.isEmpty, !domain.utf8.contains(0), domain != ".", domain != ".." else {
            throw DefaultsError("bad domain \"\(domain)\"")
        }
        if domain.utf8.contains(0x2F) { return domain.hasSuffix(".plist") ? domain : domain + ".plist" }
        guard !domain.hasPrefix(".") else { throw DefaultsError("bad domain \"\(domain)\"") }
        return directory + "/" + domain + ".plist"
    }

    /// The domains that have a file here, sorted.
    public func domains() -> [String] {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: directory)) ?? []
        return names.filter { $0.hasSuffix(".plist") && $0.utf8.count > 6 && !$0.hasPrefix(".") }
            .map { String($0.dropLast(6)) }.sorted()
    }

    /// The domain's dictionary, or nil when it has no file.
    public func load(_ domain: String) throws(DefaultsError) -> [String: Any]? {
        let file = try path(of: domain)
        guard let data = FileManager.default.contents(atPath: file) else {
            guard !FileManager.default.fileExists(atPath: file) else { throw DefaultsError("cannot read \(file)") }
            return nil
        }
        return try Self.parse(data, from: file)
    }

    /// A property list's bytes (XML or binary) as a dictionary.
    public static func parse(_ data: Data, from name: String = "the property list") throws(DefaultsError) -> [String: Any] {
        guard let plist = try? PropertyListSerialization.propertyList(from: data, options: [], format: nil) else {
            throw DefaultsError("\(name) is not a property list")
        }
        guard let dict = plist as? [String: Any] else { throw DefaultsError("\(name) is not a dictionary") }
        return dict
    }

    /// Write the domain's dictionary, keeping the format of the file that is there (XML if none).
    public func save(_ dict: [String: Any], to domain: String) throws(DefaultsError) {
        let file = try path(of: domain)
        var format = PropertyListSerialization.PropertyListFormat.xml
        if let old = FileManager.default.contents(atPath: file), old.starts(with: Array("bplist".utf8)) { format = .binary }
        let data: Data
        do { data = try PropertyListSerialization.data(fromPropertyList: dict, format: format, options: 0) } catch {
            throw DefaultsError("cannot make a property list of it: \(error)")
        }
        try Self.write(data, toFile: file)
    }

    static func write(_ data: Data, toFile file: String) throws(DefaultsError) {
        let fm = FileManager.default
        let folder = (file as NSString).deletingLastPathComponent
        let temporary = (folder.isEmpty ? "." : folder) + "/.defaults-\(getpid())-\(UInt32.random(in: 0..<UInt32.max)).tmp"
        do {
            try fm.createDirectory(atPath: folder.isEmpty ? "." : folder, withIntermediateDirectories: true)
            guard fm.createFile(atPath: temporary, contents: data, attributes: [.posixPermissions: 0o600]) else {
                throw DefaultsError("cannot write \(temporary)")
            }
            if let attributes = try? fm.attributesOfItem(atPath: file), let mode = attributes[.posixPermissions] as? NSNumber {
                try? fm.setAttributes([.posixPermissions: mode], ofItemAtPath: temporary)
            }
            guard rename(temporary, file) == 0 else {
                try? fm.removeItem(atPath: temporary)
                throw DefaultsError("cannot replace \(file)")
            }
        } catch let e as DefaultsError {
            throw e
        } catch {
            throw DefaultsError("cannot write \(file): \(error)")
        }
    }

    public func remove(_ domain: String) throws(DefaultsError) {
        let file = try path(of: domain)
        guard FileManager.default.fileExists(atPath: file) else { throw DefaultsError("Domain \(domain) does not exist") }
        do { try FileManager.default.removeItem(atPath: file) } catch { throw DefaultsError("cannot remove \(file): \(error)") }
    }
}
