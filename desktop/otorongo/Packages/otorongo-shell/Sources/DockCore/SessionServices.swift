// SPDX-License-Identifier: BSD-2-Clause
//
// `DockServices` over `LaunchWire` and MenuWire. Each call waits on a thread
// of its own and answers on the run loop that runs the Dock.

import Foundation
import FinderCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

@MainActor
package final class SessionServices: DockServices {
    package init() {}

    /// Run `call` off the main thread and hand its result back on it.
    private func ask<T: Sendable>(_ call: @escaping @Sendable () -> T,
                                  reply: @escaping @MainActor (T) -> Void) {
        nonisolated(unsafe) let loop = RunLoop.current   // takes timers from any thread
        nonisolated(unsafe) let reply = reply
        Thread.detachNewThread {
            let result = call()
            unsafe loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { unsafe reply(result) }
            }, forMode: .common)
        }
    }

    /// How long `lsd` is waited for: `loginwindow` starts it and the Dock
    /// together, and nothing yet starts a service when it is asked for
    /// (S4.4). Waiting is on the call's own thread.
    private nonisolated static let patience = 50
    private nonisolated static let pause: useconds_t = 100_000

    private nonisolated static func asking(
        _ call: () throws(LaunchWire.Failure) -> LaunchWire.Application) -> DockApplication? {
        for _ in 0..<patience {
            do throws(LaunchWire.Failure) {
                return application(try call())
            } catch {
                guard case .unreachable = error else { return nil }
                usleep(pause)
            }
        }
        return nil
    }

    private nonisolated static func application(_ a: LaunchWire.Application) -> DockApplication {
        DockApplication(identifier: a.identifier, name: a.name, icon: a.icon)
    }

    package func find(_ identifier: String, reply: @escaping @MainActor (DockApplication?) -> Void) {
        ask({ Self.asking { () throws(LaunchWire.Failure) in try LaunchWire.find(.identifier(identifier)) } },
            reply: reply)
    }

    package func identify(_ process: Int32, reply: @escaping @MainActor (DockApplication?) -> Void) {
        ask({ Self.asking { () throws(LaunchWire.Failure) in try LaunchWire.identify(pid: process) } },
            reply: reply)
    }

    package func launch(_ identifier: String, reply: @escaping @MainActor (String?) -> Void) {
        ask({
            do {
                _ = try LaunchWire.launch(.identifier(identifier))
                return nil
            } catch {
                return "\(error)"
            }
        }, reply: reply)
    }

    /// An application's service, named for its bundle and its process;
    /// a port's has none.
    private nonisolated static func service(of process: Int32) -> String? {
        Bootstrap.list(prefix: "menus.").first { Bootstrap.owningPid($0) == process }
    }

    package func reopen(_ process: Int32) {
        ask({
            // One with no service is only activated.
            if let name = Self.service(of: process) { _ = try? MenuClient.reopen(name) }
            return true
        }, reply: { _ in })
    }

    package func showInFinder(_ identifier: String) {
        ask({
            // Its bundle (or a port's entry), which the Finder shows selected
            // in the folder that holds it.
            guard let path = try? LaunchWire.find(.identifier(identifier)).path, !path.isEmpty,
                  let finder = MenuClient.finderService() else { return false }
            return (try? MenuClient.beginOpen(finder, files: [path])) != nil
        }, reply: { _ in })
    }

    /// The person's Trash, with those of the other volumes.
    private nonisolated static let ownTrash = Trash(
        environment: ProcessInfo.processInfo.environment,
        volumes: { Platform.mountPoints().compactMap { FilePath(bytes: $0) } })

    package func showTrash() {
        ask({
            guard let finder = MenuClient.finderService(), let folder = Self.ownTrash?.user.appending(".Trash") else {
                return false
            }
            try? Self.ownTrash?.prepare()
            return (try? MenuClient.open(finder, files: [folder.description])) != nil
        }, reply: { _ in })
    }

    package func trash(_ files: [FilePath], reply: @escaping @MainActor (String?) -> Void) {
        ask({
            guard let trash = Self.ownTrash else { return "there is no home folder" }
            var problem: String?
            for path in files {
                do { try trash.put(path) } catch { problem = problem ?? "\(error)" }
            }
            return problem
        }, reply: reply)
    }

    private nonisolated static let trashWatch = SessionServices.ownTrash.map { TrashWatch(trash: $0) }

    /// Told what the Trash holds, more than once as each volume answers: a
    /// volume that hangs leaves the others to be told of.
    package func trashIsEmpty(reply: @escaping @MainActor (Bool) -> Void) {
        guard let watch = Self.trashWatch else { return reply(true) }
        nonisolated(unsafe) let loop = RunLoop.current
        nonisolated(unsafe) let reply = reply
        watch.look { empty in
            unsafe loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { unsafe reply(empty) }
            }, forMode: .common)
        }
    }

    package func dockMenu(of process: Int32, reply: @escaping @MainActor (DockApplicationMenu?) -> Void) {
        ask({
            // An application with no service has none to add. One that is slow
            // is given half a second, which the person waits for.
            guard let name = Self.service(of: process),
                  let answer = try? MenuClient.dockMenu(name) else { return nil }
            return DockApplicationMenu(menu: answer.menu, enablement: answer.enablement)
        }, reply: reply)
    }

    package func chooseDockItem(_ verb: String, of process: Int32) {
        ask({
            if let name = Self.service(of: process) { _ = try? MenuClient.dockActivate(name, verb: verb) }
            return true
        }, reply: { _ in })
    }

    package func quit(_ process: Int32) {
        ask({
            // An application with a service is asked, and may say no. One
            // with none gets SIGTERM, which a program may handle as it likes.
            if let name = Self.service(of: process) {
                _ = try? MenuClient.quit(name)
            } else if process > 1 {
                kill(process, SIGTERM)
            }
            return true
        }, reply: { _ in })
    }
}
