// SPDX-License-Identifier: BSD-2-Clause
//
// An application that can be launched (PHASE4 S3.1, S3.2): an `.app` bundle,
// or a port's desktop entry.
//
// **Where a bundle's executable is** (ADR-0006, Proposed amendment):
// `Contents/FreeBSD/<name>` (`Contents/Linux` on the development hosts).
// Stock Foundation's `Bundle.main` finds an application's `Info.plist` and
// resources only from there; from the Mac's `Contents/MacOS` it finds
// neither (measured on both hosts, 2026-11-30). `Contents/MacOS` is still
// launched when there is nothing else: a script needs no `Bundle.main`.

import Foundation
@_spi(Otorongo) import OtoIPC

package struct Application: Equatable, Sendable {
    package enum Program: Equatable, Sendable {
        /// A bundle's executable.
        case executable(String)
        /// A port's entry: what it runs is worked out at each launch.
        case entry(DesktopEntry)
    }

    /// `CFBundleIdentifier`, or the desktop file ID without `.desktop`.
    package var identifier: String
    package var name: String
    /// The bundle, or the desktop entry's file.
    package var path: String
    package var program: Program
    /// A bundle's icon file, or what the entry names.
    package var icon: String
    /// `LSUIElement`: no Dock tile and no menu bar.
    package var isAccessory = false
    /// The media types it says it opens, and for a bundle the file name
    /// extensions.
    package var documentTypes: Set<String> = []
    package var documentExtensions: Set<String> = []
    /// What `NSServices` says it provides.
    package var services: [LaunchWire.Service] = []

    /// The most types and extensions read from one application.
    private static let maxDocumentTypes = 512

    /// More than any Info.plist; a bigger one is refused.
    package static let maxPlistBytes = 1 << 20

    #if os(FreeBSD)
    package static let platformDirectory = "FreeBSD"
    #else
    package static let platformDirectory = "Linux"
    #endif

    /// The bundle at `path`, an absolute path to a directory ending `.app`.
    /// Nil without a readable `Info.plist` naming an executable that is there.
    package static func bundle(at path: String) -> Application? {
        guard path.hasPrefix("/"), path.hasSuffix(".app"),
              let data = contents(of: path + "/Contents/Info.plist", limit: maxPlistBytes),
              let plist = unsafe (try? PropertyListSerialization.propertyList(from: data, format: nil)) as? [String: Any],
              let executableName = plist["CFBundleExecutable"] as? String, isFileName(executableName)
        else { return nil }
        let candidates = [platformDirectory, "MacOS"].map { "\(path)/Contents/\($0)/\(executableName)" }
        guard let executable = candidates.first(where: isExecutableFile) else { return nil }
        let file = String(path.split(separator: "/").last ?? "").dropLast(4)
        let name = (plist["CFBundleDisplayName"] as? String) ?? (plist["CFBundleName"] as? String) ?? String(file)
        var icon = ""
        if let named = plist["CFBundleIconFile"] as? String, isFileName(named) {
            let full = "\(path)/Contents/Resources/\(named)"
            icon = [full, full + ".png", full + ".icns"].first { FileManager.default.fileExists(atPath: $0) } ?? ""
        }
        var app = Application(identifier: plist["CFBundleIdentifier"] as? String ?? "", name: name, path: path,
                              program: .executable(executable), icon: icon)
        app.isAccessory = plist["LSUIElement"] as? Bool ?? false
        for kind in (plist["CFBundleDocumentTypes"] as? [[String: Any]] ?? []).prefix(maxDocumentTypes) {
            let extensions = (kind["CFBundleTypeExtensions"] as? [String] ?? []).prefix(maxDocumentTypes)
            // "*" would take every file.
            app.documentExtensions.formUnion(extensions.map { $0.lowercased() }.filter { $0 != "*" && !$0.isEmpty })
            app.documentTypes.formUnion((kind["CFBundleTypeMIMETypes"] as? [String] ?? []).prefix(maxDocumentTypes))
        }
        app.services = services(in: plist["NSServices"], application: app.identifier)
        return app
    }

    /// The services an `NSServices` array declares (Cocoa's keys): entries
    /// without a menu title or a message are skipped, and every count and
    /// length is bounded.
    static func services(in value: Any?, application: String) -> [LaunchWire.Service] {
        guard !application.isEmpty, let entries = value as? [[String: Any]] else { return [] }
        func text(_ any: Any?) -> String? {
            // "NSMenuItem" and "NSKeyEquivalent" are `{default = …}` dictionaries.
            let s = (any as? [String: Any])?["default"] as? String ?? any as? String
            guard let s, !s.isEmpty, s.utf8.count <= LaunchWire.maxServiceText, !s.utf8.contains(0) else { return nil }
            return s
        }
        func types(_ any: Any?) -> [String] {
            ((any as? [String]) ?? []).filter { !$0.isEmpty && $0.utf8.count <= LaunchWire.maxServiceText && !$0.utf8.contains(0) }
                .prefix(LaunchWire.maxServiceTypes).map { $0 }
        }
        var out: [LaunchWire.Service] = []
        for entry in entries.prefix(LaunchWire.maxServicesPerApplication) {
            guard let title = text(entry["NSMenuItem"]), let message = text(entry["NSMessage"]) else { continue }
            let timeout = (entry["NSTimeout"] as? Int).map { min(max($0, 0), 600_000) } ?? 0
            out.append(LaunchWire.Service(application: application, title: title, message: message,
                                          sendTypes: types(entry["NSSendTypes"]), returnTypes: types(entry["NSReturnTypes"]),
                                          keyEquivalent: text(entry["NSKeyEquivalent"]) ?? "",
                                          userData: text(entry["NSUserData"]) ?? "", timeout: timeout))
        }
        return out
    }

    /// The application of the desktop entry at `path`, if it is one a person
    /// should see.
    package static func entry(_ entry: DesktopEntry, id: String, path: String) -> Application? {
        guard entry.skipReason() == nil, entry.launches(location: path) != nil else { return nil }
        let identifier = id.hasSuffix(".desktop") ? String(id.dropLast(8)) : id
        var app = Application(identifier: identifier, name: entry.name, path: path, program: .entry(entry),
                              icon: entry.icon)
        app.documentTypes = Set(entry.mimeTypes.prefix(maxDocumentTypes))
        return app
    }

    /// A regular file's bytes, no more than `limit` of them: nil when it is
    /// bigger, or anything else (a FIFO would wait for a writer).
    static func contents(of path: String, limit: Int) -> Data? {
        var info = stat()
        guard unsafe stat(path, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_size <= limit,
              let file = FileHandle(forReadingAtPath: path) else { return nil }
        defer { try? file.close() }
        let data = (try? file.read(upToCount: limit + 1)) ?? Data()
        return data.count <= limit ? data : nil
    }

    private static func isFileName(_ s: String) -> Bool {
        !s.isEmpty && s != "." && s != ".." && !s.utf8.contains(0x2F) && !s.utf8.contains(0)
    }

    static func isExecutableFile(_ path: String) -> Bool {
        var info = stat()
        return unsafe stat(path, &info) == 0 && info.st_mode & S_IFMT == S_IFREG && access(path, X_OK) == 0
    }
}
