// SPDX-License-Identifier: BSD-2-Clause
//
// Asking loginwindow to end the session, over its control socket (PHASE2
// P2.14), without waiting for it.

import Dispatch
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

package enum LoginWindow {
    /// Where loginwindow serves its control socket: in the session's runtime
    /// directory.
    package static var controlPath: String { IPC.runtimeDirPath() + "/loginwindow.sock" }

    /// Ask to log out. `done` is told, on another thread, why it didn't take,
    /// or nil.
    package static func logOut(at path: String = controlPath, done: @escaping @Sendable (String?) -> Void) {
        call("logout", at: path, done: done)
    }

    /// Ask to end the session and restart the computer. loginwindow says ok at once: shutdown(8) may still refuse
    /// a person who is not in the group `operator`, and then the login window comes back.
    package static func restart(at path: String = controlPath, done: @escaping @Sendable (String?) -> Void) {
        call("restart", at: path, done: done)
    }

    /// Ask to end the session and turn the computer off, as `restart`.
    package static func shutDown(at path: String = controlPath, done: @escaping @Sendable (String?) -> Void) {
        call("shutdown", at: path, done: done)
    }

    /// Ask to lock the screen (PHASE6 S3). loginwindow starts the lock with the privileged connection, and says
    /// ok at once, also when the screen is locked already.
    package static func lock(at path: String = controlPath, done: @escaping @Sendable (String?) -> Void) {
        call("lock", at: path, done: done)
    }

    private static func call(_ method: String, at path: String, done: @escaping @Sendable (String?) -> Void) {
        DispatchQueue.global().async {
            do {
                // `release()` and an explicit close: an OwnedFD is closed after its last use, which for `.raw` as the last argument is before the call.
                let sock = try IPC.connect(path: path).release()
                defer { close(sock) }
                Bootstrap.applyTimeouts(sock, seconds: 2)
                var request = Msg()
                request.set("method", method)
                try IPC.send(request, on: sock)
                var reply = try IPC.receive(on: sock)
                reply.closeFDs()
                done(reply.bool("ok") == true ? nil : reply.string("error") ?? "loginwindow said no")
            } catch {
                done("\(error)")
            }
        }
    }
}
