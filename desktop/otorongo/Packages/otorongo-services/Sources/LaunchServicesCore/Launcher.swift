// SPDX-License-Identifier: BSD-2-Clause
//
// Starting an application (D7): detached, in a session of its own, with none
// of the launcher's descriptors and none of what names them.
//
// What keeps privilege in: `Spawn` closes every descriptor above 2 in the
// child, and the variables below, which would name one, are taken out of its
// environment. Nothing here goes near a shell.

@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

package enum LaunchError: Error, Equatable, CustomStringConvertible {
    /// A file isn't a path or URL the application can be given.
    case cannotOpen
    case failed(String)

    package var description: String {
        switch self {
        case .cannotOpen: "the application can't be given that"
        case .failed(let why): why
        }
    }
}

package struct Launcher: Sendable {
    /// What a launched application never has: the privileged display's
    /// connection and `loginwindow`'s grant of a service name.
    package static let withheld: Set<String> = ["WAYLAND_SOCKET", "OTO_BOOTSTRAP_FD"]

    /// Withheld too, and set only where files are handed to a bundle's
    /// program: one inherited from whatever started `lsd` would claim
    /// arguments as files that nobody opened.
    private static let filesVariable = LaunchWire.openFilesVariable

    /// Where applications start, unless they say otherwise.
    package var home: String

    package init(home: String) { self.home = home }

    /// Start `application` with `files` (absolute paths or URLs): the pid of
    /// each process started (one for each file when it takes one at a time).
    package func launch(_ application: Application, files: [String] = []) throws(LaunchError) -> [Int32] {
        let launches: [[String]]
        var environment: [String: String] = [:]
        var directory = home
        switch application.program {
        case .executable(let path):
            // A bundle gets local files as arguments; there is nothing else
            // yet to hand them over by.
            guard files.allSatisfy({ $0.hasPrefix("/") && !$0.utf8.contains(0) }) else { throw .cannotOpen }
            launches = [[path] + files]
            // Which of its arguments are the request's files: the last
            // `files.count`, so that an option's value is never taken for
            // one.
            if !files.isEmpty { environment[Self.filesVariable] = String(files.count) }
        case .entry(let entry):
            guard let all = entry.launches(files: files, location: application.path) else { throw .cannotOpen }
            launches = all
            if entry.workingDirectory.hasPrefix("/") { directory = entry.workingDirectory }
        }
        var pids: [Int32] = []
        for argv in launches {
            do {
                pids.append(try Spawn.detached(argv, environment: environment,
                                                  removing: Self.withheld.union([Self.filesVariable]),
                                                  directory: directory))
            } catch {
                throw .failed("\(error)")
            }
        }
        return pids
    }
}
