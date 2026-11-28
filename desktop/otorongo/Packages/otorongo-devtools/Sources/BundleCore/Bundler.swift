// SPDX-License-Identifier: BSD-2-Clause
//
// `otorongo-bundle`'s work (PHASE3 P3.8, ADR-0006, SERVICES-IPC-BUNDLES §5):
// turn a SwiftPM product into an application bundle,
//
//   Foo.app/Contents/Info.plist
//   Foo.app/Contents/PkgInfo            "APPL????"
//   Foo.app/Contents/MacOS/Foo          the executable
//   Foo.app/Contents/Resources/…        the resources folder, copied
//
// The Info.plist is a template's keys (if one is given) with the bundle's
// own keys filled in where the template leaves them out; values given on
// the command line win over both. It is written as an XML property list,
// which Jaguar's bundles also used.

import Foundation

package struct BundleSpec: Sendable {
    /// The built executable to copy into `Contents/MacOS`.
    package var executable: String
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
        guard !spec.name.isEmpty, !spec.name.utf8.contains(0x2F) else { throw BundleError("bad bundle name \"\(spec.name)\"") }
        let app = (spec.outputDirectory as NSString).appendingPathComponent(spec.name + ".app")
        let contents = (app as NSString).appendingPathComponent("Contents")
        let macOS = (contents as NSString).appendingPathComponent("MacOS")
        let resources = (contents as NSString).appendingPathComponent("Resources")
        do {
            if fm.fileExists(atPath: app) { try fm.removeItem(atPath: app) }
            try fm.createDirectory(atPath: macOS, withIntermediateDirectories: true)
            let exe = (macOS as NSString).appendingPathComponent(spec.name)
            try fm.copyItem(atPath: spec.executable, toPath: exe)
            try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: exe)
            if let r = spec.resources {
                var isDir: ObjCBool = false
                guard fm.fileExists(atPath: r, isDirectory: &isDir), isDir.boolValue else {
                    throw BundleError("\(r) is not a folder")
                }
                try fm.copyItem(atPath: r, toPath: resources)
            } else {
                try fm.createDirectory(atPath: resources, withIntermediateDirectories: true)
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
            "OTOArchitectures": [Self.architecture],
        ]
        for (k, v) in defaults where info[k] == nil { info[k] = v }
        // These describe this bundle; a template can't say otherwise.
        info["CFBundleName"] = spec.name
        info["CFBundleExecutable"] = spec.name
        info["CFBundleIdentifier"] = spec.identifier
        return info
    }

    /// The ISA the executable was built for, as SERVICES §5 names them.
    static var architecture: String {
        #if arch(x86_64)
        "amd64"
        #elseif arch(arm64)
        "aarch64"
        #else
        "unknown"
        #endif
    }
}
