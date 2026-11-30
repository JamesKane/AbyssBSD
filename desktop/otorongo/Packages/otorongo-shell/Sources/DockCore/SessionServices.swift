// SPDX-License-Identifier: BSD-2-Clause
//
// `DockServices` over `LaunchWire` and MenuWire. Each call waits on a thread
// of its own and answers on the run loop that runs the Dock.

import Foundation
@_spi(Otorongo) import OtoIPC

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
            loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { reply(result) }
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

    package func reopen(_ process: Int32) {
        ask({
            // Its service is named for its bundle and its process; one that
            // has none (a port's) is only activated.
            let mine = Bootstrap.list(prefix: "menus.").filter { Bootstrap.owningPid($0) == process }
            if let name = mine.first { _ = try? MenuClient.reopen(name) }
            return true
        }, reply: { _ in })
    }
}
