// SPDX-License-Identifier: BSD-2-Clause
//
// oto-greeter (PHASE6 S3): the login window. `loginwindow` runs it before a
// session exists and reads one line from its standard output:
//
//   session NAME      the person who logged in (PAM accepted the password)
//   restart | shutdown
//
//   oto-greeter [--fake-auth NAME:PASSWORD] [--user NAME[=Full Name] ...] [--computer NAME]
//   oto-greeter --scene login-1|login-2|login-3      (a still, for the reference checks)
//
// `--fake-auth` is for development sessions: it replaces PAM with one account.

@_spi(Otorongo) import AppKit
import Foundation
import GreeterCore

#if canImport(Glibc)
import Glibc
#endif

func fail(_ s: String) -> Never {
    FileHandle.standardError.write(Data("oto-greeter: \(s)\n".utf8))
    exit(2)
}

var args = CommandLine.arguments.dropFirst()[...]
var fake: FakeAuthenticator?
var users: [GreeterUser] = []
var computer: String?
var scene: String?
while let a = args.popFirst() {
    switch a {
    case "--fake-auth":
        guard let v = args.popFirst(), let c = v.firstIndex(of: ":") else { fail("--fake-auth needs NAME:PASSWORD") }
        fake = FakeAuthenticator(name: String(v[..<c]), password: String(v[v.index(after: c)...]))
    case "--user":
        guard let v = args.popFirst() else { fail("--user needs NAME") }
        let parts = v.split(separator: "=", maxSplits: 1).map(String.init)
        users.append(GreeterUser(name: parts[0], fullName: parts.count > 1 ? parts[1] : parts[0], uid: 1000 + UInt32(users.count)))
    case "--computer": computer = args.popFirst()
    case "--scene": scene = args.popFirst()
    default: fail("unknown argument \(a)")
    }
}

@MainActor final class Delegate: NSObject, NSApplicationDelegate {
    var controller: GreeterController?
    func applicationDidFinishLaunching(_ notification: Notification) {
        if users.isEmpty {
            let passwd = (try? Data(contentsOf: URL(fileURLWithPath: "/etc/passwd"))).map { [UInt8]($0) } ?? []
            users = UserList.parse(passwd: passwd)
        }
        if scene != nil && users.isEmpty { users = [GreeterUser(name: "jim", fullName: "Jim Midnite", uid: 1001)] }
        guard !users.isEmpty else { fail("no one to log in") }
        let name = computer ?? (scene != nil ? "Jim Midnite\u{2019}s Computer" : ProcessInfo.processInfo.hostName)
        var model = GreeterModel(users: users, computerName: name)
        let auth: any Authenticator = fake ?? PAMAuthenticator()
        let c = GreeterController(model: model, authenticator: auth)
        controller = c
        switch scene {
        case "login-2": model.chooseSelected(); c.set(model: model)
        case "login-3": model.chooseSelected(); model.beginLogin(); c.set(model: model)
        case nil, "login-1": break
        default: fail("no scene \(scene ?? "")")
        }
        c.finish = { action in
            let line: String
            switch action {
            case .startSession(let u): line = "session \(u.name)"
            case .restart: line = "restart"
            case .shutDown: line = "shutdown"
            case .none: return
            }
            FileHandle.standardOutput.write(Data((line + "\n").utf8))
            exit(0)
        }
        if let s = scene {
            let y: CGFloat = s == "login-1" ? 214 : 208
            c.window.setFrameOrigin(NSPoint(x: 272, y: y))
        } else {
            c.window.center()
        }
        c.show()
    }
}

MainActor.assumeIsolated {
    let d = Delegate()
    NSApplication.shared.delegate = d
    withExtendedLifetime(d) { NSApplication.shared.run() }
}
