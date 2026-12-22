// SPDX-License-Identifier: BSD-2-Clause
//
// loginwindow: the session leader (PHASE2 P2.14), started on a VT (or nested
// in a development session) by the user whose session it is. `--autologin`
// starts the session at once; `--greeter PATH` runs the login window first
// (oto-greeter, PHASE6 S3) and starts the session when it says that person
// logged in.
//
//   loginwindow --vt-active              (print the active VT's number)
//   loginwindow --activate-vt N          (root: switch to VT N, the rc script's step before a session; see VirtualTerminal.swift)
//   loginwindow (--autologin | --greeter PATH [ARG ...] [--]) [--windowserver PATH] [--headless]
//               [--bootstrapd PATH | --no-bootstrapd]
//               [--shell PATH ...] [--service NAME=PATH ...]
//               [--shell-service NAME=PATH ...] [--lock PATH | --no-lock] [--login-items PLIST]
//               [--agents DIR ...] [--relogin]
//
// --relogin is the installed service's: after a log out, or when the session dies, this program starts itself over
// (the same process, so whoever watches it sees one), and the login window's Restart and Shut Down are done. Without
// it loginwindow exits when the session ends, as a development session and the tests want.
//
// --shell starts a shell process, --service a service that may claim the
// system name NAME, and --shell-service one process that is both. They start
// in the order given.
//
// --lock names the screen lock (oto-lock, PHASE6 S3), started with the privileged connection when the
// control socket is asked to `lock` (the system menu's Lock Screen, the idle time) and not before; it
// defaults to the oto-lock beside this program, when there is one. --no-lock gives the session none.
//
// --agents reads the services declared in DIR's property lists (see
// LaunchAgents.swift), in place of the system's directory. Where an agent has
// a label or service the command line also gives, the command line's is kept.
// Kept-alive agents start before its components.
//
// bootstrapd is looked for on $PATH unless named; without it the session
// runs, and services fall back to sockets in the runtime directory.

import Foundation
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import LoginWindowCore

// Blocked while this program started itself over (below): a stop that came then ends it here.
var heldSignals = sigset_t()
unsafe sigemptyset(&heldSignals)
unsafe sigprocmask(SIG_SETMASK, &heldSignals, nil)

// Nothing this session starts is told which of its arguments are files an
// open request handed it: only `lsd` says so, for what it starts itself.
unsafe unsetenv(LaunchWire.openFilesVariable)

func fail(_ msg: String, code: Int32 = 2) -> Never {
    FileHandle.standardError.write(Data("loginwindow: \(msg)\n".utf8))
    exit(code)
}

var args = CommandLine.arguments.dropFirst()[...]
@MainActor func value(for option: String) -> String {
    guard let v = args.popFirst() else { fail("\(option) needs a path") }
    return v
}

func component(_ path: String, privileged: Bool, serviceName: String? = nil) -> ComponentSpec {
    ComponentSpec(name: (path as NSString).lastPathComponent, argv: [path], privileged: privileged,
                  serviceName: serviceName)
}

/// `NAME=PATH`: the system name a service may claim, and its executable.
func service(_ option: String, _ value: String, privileged: Bool) -> ComponentSpec {
    let bytes = value.utf8
    guard let equals = bytes.firstIndex(of: UInt8(ascii: "=")) else { fail("\(option) needs NAME=PATH") }
    let name = String(decoding: bytes[..<equals], as: UTF8.self)
    let path = String(decoding: bytes[bytes.index(after: equals)...], as: UTF8.self)
    guard Bootstrap.isValid(name), Bootstrap.owningPid(name) == nil else { fail("\(option): \(name) is not a system name") }
    guard !path.isEmpty else { fail("\(option) needs NAME=PATH") }
    return component(path, privileged: privileged, serviceName: name)
}

var autologin = false, headless = false
var activateVT: Int?
var queryVT = false
var greeter: [String]?
var windowServer = "WindowServer"
var bootstrapd: String? = "bootstrapd"
var components: [ComponentSpec] = []
var loginItemsPlist: String?
var lockPath: String?
var noLock = false
var relogin = false
var agentDirectories: [String] = []
while let a = args.popFirst() {
    switch a {
    case "--autologin": autologin = true
    case "--headless": headless = true
    // As root, before a session starts on a VT (the rc script's job): switch to it and wait. See VirtualTerminal.swift.
    case "--activate-vt":
        guard let n = Int(value(for: a)), VirtualTerminal(n) != nil else { fail("--activate-vt needs a VT number from 1 to 16") }
        activateVT = n
    case "--vt-active": queryVT = true
    case "--greeter":
        // --greeter PATH [ARGUMENT ...] ends at the next option that names a path of ours, or at `--`.
        var g = [value(for: a)]
        while let n = args.first, n != "--" , !n.hasPrefix("--windowserver"), !n.hasPrefix("--shell"), !n.hasPrefix("--service"),
              !n.hasPrefix("--bootstrapd"), !n.hasPrefix("--lock"), !n.hasPrefix("--no-lock"), !n.hasPrefix("--no-bootstrapd"), !n.hasPrefix("--login-items"), !n.hasPrefix("--agents"),
              n != "--autologin", n != "--headless", n != "--relogin" { g.append(args.removeFirst()) }
        if args.first == "--" { args.removeFirst() }
        greeter = g
    case "--windowserver": windowServer = value(for: a)
    case "--bootstrapd": bootstrapd = value(for: a)
    case "--no-bootstrapd": bootstrapd = nil
    case "--shell": components.append(component(value(for: a), privileged: true))
    case "--service": components.append(service(a, value(for: a), privileged: false))
    case "--shell-service": components.append(service(a, value(for: a), privileged: true))
    case "--lock": lockPath = value(for: a)
    case "--no-lock": noLock = true
    case "--relogin": relogin = true
    case "--login-items": loginItemsPlist = value(for: a)
    case "--agents": agentDirectories.append(value(for: a))
    default: fail("unknown argument \(a)")
    }
}
if queryVT {
    switch VirtualTerminal.active(using: SystemTerminalControl()) {
    case .success(let n): print(n); exit(0)
    case .failure(let e): fail("cannot read the active VT: errno \(e.errno)", code: 1)
    }
}
if let n = activateVT, let vt = VirtualTerminal(n) {
    let stamp = { (line: String) in FileHandle.standardError.write(Data("loginwindow: \(line)\n".utf8)) }
    switch vt.activate(using: SystemTerminalControl(), log: stamp) {
    case .alreadyActive, .activated: exit(0)
    case .failed: exit(1)
    }
}
guard autologin || greeter != nil else {
    fail("give --greeter PATH to ask who is logging in, or --autologin for a development session")
}

let env = ProcessInfo.processInfo.environment
let layout: SessionLayout
do { layout = try SessionLayout.prepare(environment: env) } catch { fail("\(error)", code: 1) }
// IPC services (the control socket) live in the same runtime directory.
unsafe setenv("XDG_RUNTIME_DIR", layout.runtimeDir, 1)

guard let wsPath = Spawn.resolveExecutable(windowServer) else { fail("no WindowServer at \(windowServer)") }
let home = env["HOME"] ?? NSHomeDirectory()
let items = LoginItems.paths(fromPlistAt: loginItemsPlist
    ?? LoginItems.defaultsPath(home: home, environment: env))

var bootstrapdArgv: [String]?
if let b = bootstrapd {
    if let path = Spawn.resolveExecutable(b) {
        bootstrapdArgv = layout.bootstrapdArguments(executable: path)
    } else {
        FileHandle.standardError.write(Data("loginwindow: no bootstrapd at \(b); services use the runtime directory\n".utf8))
    }
}

if lockPath == nil, !noLock, let own = try? Platform.selfExecutable() {
    let beside = (own as NSString).deletingLastPathComponent + "/oto-lock"
    if FileManager.default.isExecutableFile(atPath: beside) { lockPath = beside }
}
if let lockPath, !noLock {
    components.append(ComponentSpec(name: "lock", argv: [lockPath], privileged: true, onRequest: true))
}

if agentDirectories.isEmpty { agentDirectories = [LaunchAgent.systemDirectory] }
var agents: [LaunchAgent] = []
var complaints: [String] = []
for directory in agentDirectories {
    let found = LaunchAgent.load(directory: directory)
    agents += found.agents
    complaints += found.complaints
}
let declared = LaunchAgent.components(for: agents, besides: components)
for complaint in complaints + declared.complaints {
    FileHandle.standardError.write(Data("loginwindow: \(complaint)\n".utf8))
}

// No `DISPLAY` reaches the session unless XWayland runs (P6.0d, opt-in): the one this process was started
// under (a development session nested in X11) goes to the WindowServer alone, whose nested backend needs it.
var windowServerEnvironment = ["XDG_RUNTIME_DIR": layout.runtimeDir]
if let inherited = env["DISPLAY"] { windowServerEnvironment["DISPLAY"] = inherited }
unsafe unsetenv("DISPLAY")

let supervisor = Supervisor(
    bootstrapd: bootstrapdArgv,
    windowServer: layout.windowServerArguments(executable: wsPath, headless: headless)
        + ["--x-display-file", layout.xDisplayFile],
    windowServerEnvironment: windowServerEnvironment,
    layout: layout, components: declared.components + components, loginItems: items, greeter: greeter,
    controlPath: layout.socketDir + "/loginwindow.sock")
let code = supervisor.run()
guard relogin else { exit(code) }

func note(_ line: String) { FileHandle.standardError.write(Data("loginwindow: \(line)\n".utf8)) }

var again = supervisor.ending.startsOver(upFor: supervisor.upFor, autologin: autologin)
if supervisor.ending == .restart || supervisor.ending == .shutDown {
    // shutdown(8) is for root and the group operator.
    let r = Spawn.run(["/sbin/shutdown", supervisor.ending == .restart ? "-r" : "-p", "now"], stderr: .merge)
    if !r.succeeded {
        note("shutdown: \(r.stdoutText)")
        again = true
    }
}
guard again, let own = try? Platform.selfExecutable() else { exit(code) }
note("starting over")
// From here a stop waits for the new start, which lets it through; the descriptors stay behind.
unsafe sigaddset(&heldSignals, SIGTERM)
unsafe sigaddset(&heldSignals, SIGINT)
unsafe sigaddset(&heldSignals, SIGHUP)
unsafe sigprocmask(SIG_BLOCK, &heldSignals, nil)
closefrom(3)
var argv: [UnsafeMutablePointer<CChar>?] = unsafe CommandLine.arguments.map { unsafe strdup($0) } + [nil]
unsafe execv(own, &argv)
fail("could not start over: errno \(errno)", code: 1)
