// SPDX-License-Identifier: BSD-2-Clause
//
// `otorongo-bundle`'s work (PHASE3 P3.8, ADR-0006, SERVICES-IPC-BUNDLES §5):
// turn a SwiftPM product into an application bundle,
//
//   Foo.app/Contents/Info.plist
//   Foo.app/Contents/PkgInfo            "APPL????"
//   Foo.app/Contents/<platform>/Foo     the executable (ADR-0006: `FreeBSD`, `Linux`; not `MacOS`)
//   Foo.app/Contents/Resources/…        the resources folder, and the package's SwiftPM resource
//                                       bundles (`.bundle` on FreeBSD, `.resources` on Linux), copied
//                                       or linked
//
// The Info.plist is a template's keys (if one is given) with the bundle's
// own keys filled in where the template leaves them out; values given on
// the command line win over both. It is written as an XML property list,
// which Jaguar's bundles also used.

import Foundation

package struct BundleSpec: Sendable {
    /// The built executable to copy into `Contents/<platform>`.
    package var executable: String
    /// `CFBundleExecutable`, when it is not the bundle's name (`Activity Monitor.app` runs `ActivityMonitor`).
    package var executableName: String?
    /// The directory under `Contents` that holds the executable: `FreeBSD` or `Linux`, the host's by default.
    /// Tests override it.
    package var platform = Bundler.hostPlatform
    /// `OTOArchitectures`: the executable's instruction set, the host's by default; a cross-built
    /// executable (aarch64, bundled on an amd64 server) names its own.
    package var architecture = Bundler.architecture
    /// A SwiftPM build directory; the resource bundles beside the executable (`Package_Target.bundle` and
    /// `Package_Target.resources`) go into `Contents/Resources`.
    package var resourceBundlesFrom: String?
    /// When set, the resource bundles are kept once in this directory (copied there if it lacks them) and
    /// the bundle holds relative symbolic links to them: a staged install shares one copy among its bundles.
    package var linkResourceBundlesInto: String?
    /// `CFBundleDocumentTypes` entries, added to the template's.
    package var documentTypes: [DocumentType] = []
    /// `NSServices` entries, added to the template's.
    package var services: [ServiceSpec] = []
    /// `CFBundleIconFile`: a file name in `Contents/Resources`.
    package var iconFile: String?
    /// The bundle's name (`Foo` for `Foo.app`); also `CFBundleName`.
    package var name: String
    package var identifier: String
    package var version = "1.0"
    package var principalClass = "NSApplication"
    /// A folder whose contents go into `Contents/Resources`.
    package var resources: String?
    /// An Info.plist whose keys the bundle starts from.
    package var infoTemplate: String?
    /// Where `Foo.app` is made; an existing one is replaced.
    package var outputDirectory: String

    package init(executable: String, name: String, identifier: String, outputDirectory: String) {
        self.executable = executable; self.name = name; self.identifier = identifier
        self.outputDirectory = outputDirectory
    }
}

/// One `CFBundleDocumentTypes` entry: what `lsd` reads to open a file with the application.
package struct DocumentType: Sendable, Equatable {
    package var name: String
    package var extensions: [String] = []
    /// `Editor`, `Viewer`, `Shell` or `None`.
    package var role = "Viewer"
    /// Uniform type identifiers (`public.png`), written as `LSItemContentTypes` and `CFBundleTypeUTIs`.
    package var utis: [String] = []
    package var mimeTypes: [String] = []
    /// `NSDocumentClass`: the `NSDocument` subclass that reads and writes it (`Module.Class`), which Apple's
    /// AppKit reads from the Info.plist; Otorongo registers its types in code.
    package var documentClass: String?

    package init(name: String, extensions: [String] = [], role: String = "Viewer", utis: [String] = [],
                 mimeTypes: [String] = [], documentClass: String? = nil) {
        self.name = name; self.extensions = extensions; self.role = role; self.utis = utis
        self.mimeTypes = mimeTypes; self.documentClass = documentClass
    }

    /// Parse `name=PNG image;ext=png,apng;role=Viewer;uti=public.png;mime=image/png;class=Mod.Doc`.
    /// Only `name` and one of `ext`, `uti` or `mime` are required.
    package init(parsing text: String) throws(BundleError) {
        var t = DocumentType(name: "")
        for field in text.split(separator: ";", omittingEmptySubsequences: true) {
            guard let eq = field.firstIndex(of: "=") else { throw BundleError("document type field \"\(field)\" is not key=value") }
            let key = field[..<eq].trimmingCharacters(in: .whitespaces)
            let value = String(field[field.index(after: eq)...])
            let list = value.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
            switch key {
            case "name": t.name = value
            case "ext": t.extensions = list
            case "role": t.role = value
            case "uti": t.utis = list
            case "mime": t.mimeTypes = list
            case "class": t.documentClass = value.isEmpty ? nil : value
            default: throw BundleError("unknown document type key \"\(key)\"")
            }
        }
        guard !t.name.isEmpty else { throw BundleError("a document type needs name=") }
        guard !(t.extensions.isEmpty && t.utis.isEmpty && t.mimeTypes.isEmpty) else {
            throw BundleError("document type \"\(t.name)\" needs ext=, uti= or mime=")
        }
        guard ["Editor", "Viewer", "Shell", "None"].contains(t.role) else {
            throw BundleError("document type role \"\(t.role)\" is not Editor, Viewer, Shell or None")
        }
        self = t
    }

    var plist: [String: Any] {
        var d: [String: Any] = ["CFBundleTypeName": name, "CFBundleTypeRole": role]
        if !extensions.isEmpty { d["CFBundleTypeExtensions"] = extensions }
        if !mimeTypes.isEmpty { d["CFBundleTypeMIMETypes"] = mimeTypes }
        if !utis.isEmpty { d["LSItemContentTypes"] = utis; d["CFBundleTypeUTIs"] = utis }
        if let documentClass { d["NSDocumentClass"] = documentClass }
        return d
    }
}

/// One `NSServices` entry: what `lsd` reads to list a service in other applications' Services menus, and
/// what Apple's system reads to offer it.
package struct ServiceSpec: Sendable, Equatable {
    /// `NSMessage`: the method the provider is asked to run.
    package var message: String
    /// `NSMenuItem` (`default`): the title, `Group/Item` for a submenu.
    package var menu: String
    /// `NSPortName`: what Apple's system looks the provider up by; Otorongo does not use it.
    package var port: String?
    package var sendTypes: [String] = []
    package var returnTypes: [String] = []
    /// `NSKeyEquivalent` (`default`).
    package var keyEquivalent: String?
    /// `NSUserData`.
    package var userData: String?
    /// `NSTimeout`, in milliseconds.
    package var timeout: Int?

    package init(message: String, menu: String) { self.message = message; self.menu = menu }

    /// Parse `message=makeUppercase;menu=TextTools/Make Uppercase;port=TextTools;send=public.utf8-plain-text;
    /// return=public.utf8-plain-text;timeout=5000` (one line). `message` and `menu` are required; `send` and
    /// `return` are comma-separated type lists; `key=` and `data=` set `NSKeyEquivalent` and `NSUserData`.
    package init(parsing text: String) throws(BundleError) {
        var s = ServiceSpec(message: "", menu: "")
        for field in text.split(separator: ";", omittingEmptySubsequences: true) {
            guard let eq = field.firstIndex(of: "=") else { throw BundleError("service field \"\(field)\" is not key=value") }
            let key = field[..<eq].trimmingCharacters(in: .whitespaces)
            let value = String(field[field.index(after: eq)...])
            let list = value.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
            switch key {
            case "message": s.message = value
            case "menu": s.menu = value
            case "port": s.port = value.isEmpty ? nil : value
            case "send": s.sendTypes = list
            case "return": s.returnTypes = list
            case "key": s.keyEquivalent = value.isEmpty ? nil : value
            case "data": s.userData = value.isEmpty ? nil : value
            case "timeout":
                guard let t = Int(value), t >= 0 else { throw BundleError("service timeout \"\(value)\" is not a number of milliseconds") }
                s.timeout = t
            default: throw BundleError("unknown service key \"\(key)\"")
            }
        }
        guard !s.message.isEmpty else { throw BundleError("a service needs message=") }
        guard !s.menu.isEmpty else { throw BundleError("service \"\(s.message)\" needs menu=") }
        self = s
    }

    var plist: [String: Any] {
        var d: [String: Any] = ["NSMessage": message, "NSMenuItem": ["default": menu]]
        if let port { d["NSPortName"] = port }
        if !sendTypes.isEmpty { d["NSSendTypes"] = sendTypes }
        if !returnTypes.isEmpty { d["NSReturnTypes"] = returnTypes }
        if let keyEquivalent { d["NSKeyEquivalent"] = ["default": keyEquivalent] }
        if let userData { d["NSUserData"] = userData }
        if let timeout { d["NSTimeout"] = timeout }
        return d
    }
}

package struct BundleError: Error, CustomStringConvertible {
    package let description: String
    init(_ d: String) { description = d }
}

package enum Bundler {
    /// Make the bundle; its path.
    @discardableResult
    package static func assemble(_ spec: BundleSpec) throws(BundleError) -> String {
        let fm = FileManager.default
        guard fm.isExecutableFile(atPath: spec.executable) else {
            throw BundleError("\(spec.executable) is not an executable file")
        }
        guard Self.isFileName(spec.name) else { throw BundleError("bad bundle name \"\(spec.name)\"") }
        guard Self.isFileName(spec.executableName ?? spec.name) else { throw BundleError("bad executable name") }
        guard Self.isFileName(spec.platform) else { throw BundleError("bad platform \"\(spec.platform)\"") }
        if let icon = spec.iconFile, !Self.isFileName(icon) { throw BundleError("bad icon file name \"\(icon)\"") }
        let app = (spec.outputDirectory as NSString).appendingPathComponent(spec.name + ".app")
        let contents = (app as NSString).appendingPathComponent("Contents")
        let platformDirectory = (contents as NSString).appendingPathComponent(spec.platform)
        let resources = (contents as NSString).appendingPathComponent("Resources")
        do {
            if fm.fileExists(atPath: app) { try fm.removeItem(atPath: app) }
            try fm.createDirectory(atPath: platformDirectory, withIntermediateDirectories: true)
            let exe = (platformDirectory as NSString).appendingPathComponent(spec.executableName ?? spec.name)
            try Self.copyTree(spec.executable, to: exe)
            try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: exe)
            if let r = spec.resources {
                var isDir: ObjCBool = false
                guard fm.fileExists(atPath: r, isDirectory: &isDir), isDir.boolValue else {
                    throw BundleError("\(r) is not a folder")
                }
                try Self.copyTree(r, to: resources)
            } else {
                try fm.createDirectory(atPath: resources, withIntermediateDirectories: true)
            }
            if let build = spec.resourceBundlesFrom {
                try addResourceBundles(from: build, to: resources, linkingInto: spec.linkResourceBundlesInto)
            }
            let info = try infoDictionary(spec)
            let data = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
            try data.write(to: URL(fileURLWithPath: (contents as NSString).appendingPathComponent("Info.plist")))
            try Data("APPL????".utf8).write(to: URL(fileURLWithPath: (contents as NSString).appendingPathComponent("PkgInfo")))
        } catch let e as BundleError {
            throw e
        } catch {
            throw BundleError("could not make \(app): \(error)")
        }
        return app
    }

    /// Copy a file, a link or a tree the way `cp -R` does for someone who does not own it: contents, links and modes, not the
    /// owner. `FileManager.copyItem` asks to keep the owner (`fchown(fd, 0, 0)`), which fails with EPERM for a person
    /// copying what a package installed under /usr/local, which is what bundling against the installed SDK does. Modes keep
    /// the owner's write bit, so that the bundle can be removed again.
    package static func copyTree(_ source: String, to destination: String) throws {
        let fm = FileManager.default
        let attributes = try fm.attributesOfItem(atPath: source)
        let mode = ((attributes[.posixPermissions] as? NSNumber)?.intValue ?? 0o644) & 0o7777 | 0o200
        switch attributes[.type] as? FileAttributeType {
        case .typeDirectory:
            try fm.createDirectory(atPath: destination, withIntermediateDirectories: true)
            for name in try fm.contentsOfDirectory(atPath: source).sorted() {
                try copyTree((source as NSString).appendingPathComponent(name),
                             to: (destination as NSString).appendingPathComponent(name))
            }
            try fm.setAttributes([.posixPermissions: mode], ofItemAtPath: destination)
        case .typeSymbolicLink:
            try fm.createSymbolicLink(atPath: destination, withDestinationPath: try fm.destinationOfSymbolicLink(atPath: source))
        default:
            try Data(contentsOf: URL(fileURLWithPath: source)).write(to: URL(fileURLWithPath: destination))
            try fm.setAttributes([.posixPermissions: mode], ofItemAtPath: destination)
        }
    }

    /// A SwiftPM resource bundle's file name: `Package_Target.bundle` (FreeBSD) or `Package_Target.resources` (Linux).
    /// A test target's (`Package_FooTests.bundle`, its fixtures) is not the application's.
    package static func isResourceBundle(_ name: String) -> Bool {
        guard name.contains("_") else { return false }
        for suffix in [".bundle", ".resources"] where name.hasSuffix(suffix) {
            return !name.dropLast(suffix.count).hasSuffix("Tests")
        }
        return false
    }

    static func isFileName(_ s: String) -> Bool {
        !s.isEmpty && s != "." && s != ".." && !s.utf8.contains(0x2F) && !s.utf8.contains(0)
    }

    /// Copy (or link) the resource bundles found beside a built executable into `resources`.
    static func addResourceBundles(from build: String, to resources: String, linkingInto shared: String?) throws {
        let fm = FileManager.default
        guard let names = try? fm.contentsOfDirectory(atPath: build) else { throw BundleError("cannot read \(build)") }
        for name in names.sorted() where isResourceBundle(name) {
            let source = (build as NSString).appendingPathComponent(name)
            var isDir: ObjCBool = false
            guard fm.fileExists(atPath: source, isDirectory: &isDir), isDir.boolValue else { continue }
            let destination = (resources as NSString).appendingPathComponent(name)
            if fm.fileExists(atPath: destination) || (try? fm.destinationOfSymbolicLink(atPath: destination)) != nil {
                try fm.removeItem(atPath: destination)
            }
            if let shared {
                try fm.createDirectory(atPath: shared, withIntermediateDirectories: true)
                let one = (shared as NSString).appendingPathComponent(name)
                if !fm.fileExists(atPath: one) { try copyTree(source, to: one) }
                try fm.createSymbolicLink(atPath: destination,
                                          withDestinationPath: relativePath(from: resources, to: one))
            } else {
                try copyTree(source, to: destination)
            }
        }
    }

    /// The path that leads from directory `from` to `to`, as a relative one (both made absolute first).
    package static func relativePath(from: String, to: String) -> String {
        func parts(_ p: String) -> [Substring] {
            let abs = p.hasPrefix("/") ? p : FileManager.default.currentDirectoryPath + "/" + p
            var out: [Substring] = []
            for c in abs.split(separator: "/") {
                if c == "." { continue }
                if c == ".." { _ = out.popLast() } else { out.append(c) }
            }
            return out
        }
        let a = parts(from), b = parts(to)
        var i = 0
        while i < a.count, i < b.count, a[i] == b[i] { i += 1 }
        return (Array(repeating: "..", count: a.count - i) + b[i...].map(String.init)).joined(separator: "/")
    }

    /// The Info.plist: the template's keys, then the bundle's where the
    /// template has none, then the ones this bundle must state exactly.
    package static func infoDictionary(_ spec: BundleSpec) throws(BundleError) -> [String: Any] {
        var info: [String: Any] = [:]
        if let t = spec.infoTemplate {
            guard let data = FileManager.default.contents(atPath: t) else { throw BundleError("cannot read \(t)") }
            guard let plist = try? PropertyListSerialization.propertyList(from: data, format: nil),
                  let dict = plist as? [String: Any] else {
                throw BundleError("\(t) is not a property-list dictionary")
            }
            info = dict
        }
        let defaults: [String: Any] = [
            "CFBundleInfoDictionaryVersion": "6.0",
            "CFBundlePackageType": "APPL",
            "CFBundleSignature": "????",
            "CFBundleDevelopmentRegion": "English",
            "CFBundleShortVersionString": spec.version,
            "CFBundleVersion": spec.version,
            "NSPrincipalClass": spec.principalClass,
            "OTOArchitectures": [spec.architecture],
        ]
        for (k, v) in defaults where info[k] == nil { info[k] = v }
        // These describe this bundle; a template can't say otherwise.
        info["CFBundleName"] = spec.name
        info["CFBundleExecutable"] = spec.executableName ?? spec.name
        info["CFBundleIdentifier"] = spec.identifier
        if let icon = spec.iconFile { info["CFBundleIconFile"] = icon }
        if !spec.documentTypes.isEmpty {
            info["CFBundleDocumentTypes"] = (info["CFBundleDocumentTypes"] as? [[String: Any]] ?? []) + spec.documentTypes.map(\.plist)
        }
        if !spec.services.isEmpty {
            info["NSServices"] = (info["NSServices"] as? [[String: Any]] ?? []) + spec.services.map(\.plist)
        }
        return info
    }

    /// The `Contents/` directory name for this host's executables (ADR-0006).
    package static var hostPlatform: String {
        #if os(FreeBSD)
        "FreeBSD"
        #elseif os(Linux)
        "Linux"
        #elseif os(macOS)
        "MacOS"
        #else
        "Unknown"
        #endif
    }

    /// The ISA the executable was built for, as SERVICES §5 names them.
    package static var architecture: String {
        #if arch(x86_64)
        "amd64"
        #elseif arch(arm64)
        "aarch64"
        #else
        "unknown"
        #endif
    }
}
