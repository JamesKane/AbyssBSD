// SPDX-License-Identifier: BSD-2-Clause
//
// Every application there is to launch (PHASE4 S3.3): bundles in the
// application folders, then ports' desktop entries in the data directories.
// Where two have one identifier, the first found is the one.

import Foundation

package struct ApplicationIndex: Sendable {
    /// Folders of bundles, in the order they win.
    package var applicationDirectories: [String]
    /// XDG data directories, in the order they win.
    package var dataDirectories: [String]
    /// `PATH`, for a desktop entry's `TryExec`.
    package var searchPath: String

    package private(set) var applications: [Application] = []

    /// How deep a folder is looked into, and how many files at most: enough
    /// for any real system, and an end to a loop of links.
    static let maxDepth = 3
    static let maxFiles = 4096

    package init(applicationDirectories: [String], dataDirectories: [String], searchPath: String) {
        self.applicationDirectories = applicationDirectories
        self.dataDirectories = dataDirectories
        self.searchPath = searchPath
    }

    /// The folders a session searches, from its environment.
    package init(environment: [String: String]) {
        let home = environment["HOME"] ?? "/"
        func list(_ name: String, _ fallback: String) -> [String] {
            let value = environment[name].flatMap { $0.isEmpty ? nil : $0 } ?? fallback
            // Relative entries are ignored (Base Directory specification).
            return value.split(separator: ":").map(String.init).filter { $0.hasPrefix("/") }
        }
        self.init(
            applicationDirectories: list("OTO_APPLICATION_DIRS",
                                         "\(home)/Applications:/usr/local/Applications:/Applications:/System/Applications"),
            dataDirectories: list("XDG_DATA_HOME", "\(home)/.local/share")
                + list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"),
            searchPath: environment["PATH"] ?? "/usr/local/bin:/usr/bin:/bin")
    }

    package mutating func scan() {
        var found: [Application] = []
        var identifiers: Set<String> = []
        var budget = Self.maxFiles
        func add(_ app: Application) {
            if app.identifier.isEmpty || identifiers.insert(app.identifier).inserted { found.append(app) }
        }
        for directory in applicationDirectories {
            for path in Self.files(under: directory, ending: ".app", budget: &budget) {
                if let app = Application.bundle(at: directory + "/" + path) { add(app) }
            }
        }
        var ids: Set<String> = []
        for directory in dataDirectories {
            let root = directory + "/applications"
            for path in Self.files(under: root, ending: ".desktop", budget: &budget) {
                let id = DesktopEntry.fileID(relativePath: path)
                // The first of an ID is the one, even when it hides the others.
                guard ids.insert(id).inserted,
                      let data = Application.contents(of: root + "/" + path, limit: DesktopEntry.maxBytes),
                      let entry = DesktopEntry(bytes: [UInt8](data)),
                      entry.tryExec.isEmpty || isInstalled(entry.tryExec),
                      let app = Application.entry(entry, id: id, path: root + "/" + path) else { continue }
                add(app)
            }
        }
        applications = found
    }

    /// The names under `root` ending `suffix`, as paths from it, in order.
    /// Folders are looked into; what ends `suffix` is not.
    private static func files(under root: String, ending suffix: String, budget: inout Int) -> [String] {
        var out: [String] = []
        func walk(_ relative: String, depth: Int) {
            let directory = relative.isEmpty ? root : root + "/" + relative
            let names = (try? FileManager.default.contentsOfDirectory(atPath: directory)) ?? []
            for name in names.sorted() where !name.hasPrefix(".") {
                guard budget > 0 else { return }
                budget -= 1
                let path = relative.isEmpty ? name : relative + "/" + name
                if name.hasSuffix(suffix) {
                    out.append(path)
                } else if depth < maxDepth {
                    var isDirectory: ObjCBool = false
                    if unsafe FileManager.default.fileExists(atPath: root + "/" + path, isDirectory: &isDirectory),
                       isDirectory.boolValue {
                        walk(path, depth: depth + 1)
                    }
                }
            }
        }
        walk("", depth: 1)
        return out
    }

    private func isInstalled(_ program: String) -> Bool {
        if program.hasPrefix("/") { return Application.isExecutableFile(program) }
        guard !program.contains("/") else { return false }
        return searchPath.split(separator: ":").contains { Application.isExecutableFile("\($0)/\(program)") }
    }

    // MARK: - Finding

    package func application(identifier: String) -> Application? {
        identifier.isEmpty ? nil : applications.first { $0.identifier == identifier }
    }

    /// The application a process running `executable` is: a bundle it is
    /// inside, else the one port's entry that runs that very program. Nil
    /// when several do (a shell, an interpreter), or none.
    package func application(executable: String) -> Application? {
        let real = Self.resolved(executable)
        if let bundle = applications.first(where: {
            $0.path.hasSuffix(".app") && real.hasPrefix(Self.resolved($0.path) + "/Contents/")
        }) { return bundle }
        let matches = applications.filter { app in
            guard case .entry(let entry) = app.program,
                  let program = entry.launches(location: app.path)?.first?.first,
                  let path = resolvedProgram(program) else { return false }
            return Self.resolved(path) == real
        }
        return matches.count == 1 ? matches[0] : nil
    }

    private static func resolved(_ path: String) -> String {
        URL(fileURLWithPath: path).resolvingSymlinksInPath().path
    }

    private func resolvedProgram(_ program: String) -> String? {
        if program.hasPrefix("/") { return program }
        guard !program.contains("/") else { return nil }
        return searchPath.split(separator: ":").lazy.map { "\($0)/\(program)" }
            .first(where: Application.isExecutableFile)
    }

    /// By the name people see, or the bundle's file name, whatever the case.
    package func application(named name: String) -> Application? {
        let wanted = name.lowercased()
        return applications.first { $0.name.lowercased() == wanted }
            ?? applications.first {
                $0.path.hasSuffix(".app") && $0.path.split(separator: "/").last?.lowercased() == wanted + ".app"
            }
    }
}
