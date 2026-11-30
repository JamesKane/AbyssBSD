// SPDX-License-Identifier: BSD-2-Clause
//
// Asking loginwindow to end the session, over its control socket (PHASE2
// P2.14), without waiting for it.

import Dispatch
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

package enum LoginWindow {
    /// Where loginwindow serves its control socket: in the session's runtime
    /// directory.
    package static var controlPath: String { IPC.runtimeDirPath() + "/loginwindow.sock" }

    /// Ask to log out. `done` is told, on another thread, why it didn't take,
    /// or nil.
    package static func logOut(at path: String = controlPath, done: @escaping @Sendable (String?) -> Void) {
        DispatchQueue.global().async {
            do {
                let sock = try IPC.connect(path: path)
                Bootstrap.applyTimeouts(sock.raw, seconds: 2)
                var request = Msg()
                request.set("method", "logout")
                try IPC.send(request, on: sock.raw)
                var reply = try IPC.receive(on: sock.raw)
                reply.closeFDs()
                done(reply.bool("ok") == true ? nil : reply.string("error") ?? "loginwindow said no")
            } catch {
                done("\(error)")
            }
        }
    }
}
