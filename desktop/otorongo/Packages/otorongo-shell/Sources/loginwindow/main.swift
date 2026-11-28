// SPDX-License-Identifier: BSD-2-Clause
//
// loginwindow: the session leader (PHASE2 P2.14). The greeter and PAM are
// Phase 6; until then it runs only as `--autologin`, started on a VT (or
// nested in a development session) by the user whose session it is.
//
//   loginwindow --autologin [--windowserver PATH] [--headless]
//               [--bootstrapd PATH | --no-bootstrapd]
//               [--shell PATH ...] [--login-items PLIST]
//
// bootstrapd is looked for on $PATH unless named; without it the session
// runs, and services fall back to sockets in the runtime directory.

import Foundation
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import LoginWindowCore

func fail(_ msg: String, code: Int32 = 2) -> Never {
    FileHandle.standardError.write(Data("loginwindow: \(msg)\n".utf8))
    exit(code)
}

var args = CommandLine.arguments.dropFirst()[...]
@MainActor func value(for option: String) -> String {
    guard let v = args.popFirst() else { fail("\(option) needs a path") }
    return v
}

var autologin = false, headless = false
var windowServer = "WindowServer"
var bootstrapd: String? = "bootstrapd"
var shell: [String] = []
var loginItemsPlist: String?
while let a = args.popFirst() {
    switch a {
    case "--autologin": autologin = true
    case "--headless": headless = true
    case "--windowserver": windowServer = value(for: a)
    case "--bootstrapd": bootstrapd = value(for: a)
    case "--no-bootstrapd": bootstrapd = nil
    case "--shell": shell.append(value(for: a))
    case "--login-items": loginItemsPlist = value(for: a)
    default: fail("unknown argument \(a)")
    }
}
guard autologin else {
    fail("the login greeter arrives in Phase 6; run with --autologin for a development session")
}

let env = ProcessInfo.processInfo.environment
let layout: SessionLayout
do { layout = try SessionLayout.prepare(environment: env) } catch { fail("\(error)", code: 1) }
// IPC services (the control socket) live in the same runtime directory.
setenv("XDG_RUNTIME_DIR", layout.runtimeDir, 1)

guard let wsPath = Spawn.resolveExecutable(windowServer) else { fail("no WindowServer at \(windowServer)") }
let home = env["HOME"] ?? NSHomeDirectory()
let items = LoginItems.paths(fromPlistAt: loginItemsPlist ?? LoginItems.defaultsPath(home: home))
let components = shell.map { ComponentSpec(name: ($0 as NSString).lastPathComponent, argv: [$0], privileged: true) }

var bootstrapdArgv: [String]?
if let b = bootstrapd {
    if let path = Spawn.resolveExecutable(b) {
        bootstrapdArgv = layout.bootstrapdArguments(executable: path)
    } else {
        FileHandle.standardError.write(Data("loginwindow: no bootstrapd at \(b); services use the runtime directory\n".utf8))
    }
}

let supervisor = Supervisor(
    bootstrapd: bootstrapdArgv,
    windowServer: layout.windowServerArguments(executable: wsPath, headless: headless),
    windowServerEnvironment: ["XDG_RUNTIME_DIR": layout.runtimeDir],
    layout: layout, components: components, loginItems: items,
    controlPath: layout.socketDir + "/loginwindow.sock")
exit(supervisor.run())
