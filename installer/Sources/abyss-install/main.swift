// SPDX-License-Identifier: BSD-2-Clause
//
// abyss-install: the installer's root service (docs/system/installer.md §4.1, §4.6).
//
//   abyss-install [--dry-run] PLAN.plist
//   abyss-install --serve [--socket PATH] [--user NAME]
//   abyss-install --connect [--socket PATH] PLAN.plist
//
// Reads a plan, takes the machine's facts itself (nothing the caller says
// about the disks is trusted), and runs the steps InstallKit compiles, or
// says why there are none. --dry-run prints the steps and changes nothing.
// --serve answers the window on a socket, for root and the one user named
// (the live session's); --connect sends a plan there from a command line.
// Exit status: 0 done, 1 a step failed, 2 refused or unusable input.

import Foundation
import InstallKit
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

func say(_ s: String) { FileHandle.standardError.write(Data(("abyss-install: " + s + "\n").utf8)) }

func usage() -> Never {
    say("""
        usage: abyss-install [--dry-run] PLAN.plist
               abyss-install --serve [--socket PATH] [--user NAME]
               abyss-install --connect [--socket PATH] PLAN.plist
        """)
    exit(2)
}

let defaultSocket = "/var/run/abyss-install.sock"

// Base's tools by their names, whatever the caller's PATH was.
unsafe setenv("PATH", "/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin", 1)

// MARK: The machine's facts

let payloadDir = ProcessInfo.processInfo.environment["ABYSS_INSTALL_PAYLOAD"] ?? "/usr/local/share/abyss-install"

func size(_ path: String) -> UInt64 {
    ((try? FileManager.default.attributesOfItem(atPath: path))?[.size] as? NSNumber)?.uint64Value ?? 0
}

/// A list of packages the medium carries (`desktops/<name>`, `system`): one
/// package name a line; empty where there is no list.
func carried(_ list: String) -> [String] {
    guard let data = FileManager.default.contents(atPath: "\(payloadDir)/\(list)") else { return [] }
    return Array(data).split(separator: UInt8(ascii: "\n")).map { String(decoding: $0, as: UTF8.self) }
        .map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty && !$0.hasPrefix("#") }
}

/// The packages of each desktop the medium carries.
func carriedDesktops() -> [Desktop: [String]] {
    var out: [Desktop: [String]] = [:]
    for d in Desktop.allCases where d != .none {
        let packages = carried("desktops/\(d.rawValue)")
        if !packages.isEmpty { out[d] = packages }
    }
    return out
}

func keymaps() -> Set<String> {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: "/usr/share/vt/keymaps")) ?? []
    return Set(names.filter { $0.hasSuffix(".kbd") }.map { String($0.dropLast(4)) })
}

func timezones() -> Set<String> {
    let base = "/usr/share/zoneinfo"
    var out: Set<String> = []
    for rel in (try? FileManager.default.subpathsOfDirectory(atPath: base)) ?? [] {
        let type = (try? FileManager.default.attributesOfItem(atPath: "\(base)/\(rel)"))?[.type] as? FileAttributeType
        if type == .typeRegular, !rel.hasSuffix(".tab"), !rel.hasSuffix(".zi"), rel != "leapseconds", rel != "tzdata.zi" {
            out.insert(rel)
        }
    }
    return out
}

/// The machine as it is now: GEOM's disks, the disks the running system is
/// on, and what the medium carries.
@Sendable func currentMachine() -> Result<Machine, Refusal> {
    let confxml = Spawn.run(["sysctl", "-b", "kern.geom.confxml"])
    guard confxml.succeeded else {
        return .failure(.machineUnreadable("sysctl kern.geom.confxml: \(confxml.stderrText)"))
    }
    var inventory: Inventory
    do { inventory = try Inventory(confxml: confxml.stdout) } catch {
        return .failure(.machineUnreadable("GEOM's description of them: \(error)"))
    }
    // The exported pools, which a partition the plan erases may hold. Only when the medium carries
    // ZFS (its `layouts` file): elsewhere `zpool` cannot load its module, and a ZFS partition is
    // refused as unread.
    if carried("layouts").contains(Layout.zfs.rawValue) {
        let pools = Spawn.run(["zpool", "import"], stderr: .merge)
        if pools.succeeded || pools.stdoutText.contains("no pools available to import") {
            inventory.noteExportedPools(zpoolImport: pools.stdout)
        }
    }
    var medium: Set<String> = []
    for v in Platform.volumes() where v.source.hasPrefix("/dev/") {
        if let d = inventory.disk(holding: v.source) { medium.insert(d.name) }
    }
    let payload = Payload(espImage: "\(payloadDir)/esp.img", espBytes: size("\(payloadDir)/esp.img"),
                          rootImage: "\(payloadDir)/root.img", rootBytes: size("\(payloadDir)/root.img"),
                          repositories: "\(payloadDir)/repos", desktops: carriedDesktops(), system: carried("system"),
                          layouts: [.ufs] + carried("layouts").compactMap(Layout.init(rawValue:)).filter { $0 != .ufs },
                          firmware: carried("firmware"))
    guard payload.rootBytes > 0, payload.espBytes > 0 else {
        return .failure(.notOnMedium("a system to install (\(payloadDir)/esp.img and root.img)"))
    }
    // The firmware packages fwget(8) names for the machine's devices, as bsdinstall's firmware step asks it.
    let fwget = Spawn.run(["fwget", "-n", "-q"])
    let firmware = fwget.succeeded
        ? fwget.stdoutText.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        : []
    return .success(Machine(inventory: inventory, mediumDisks: medium, keymaps: keymaps(), timezones: timezones(),
                            payload: payload, firmware: firmware))
}

/// Runs steps as processes and file writes.
struct SystemRunner: StepRunner {
    func run(_ step: Step) -> StepOutcome {
        switch step.action {
        case .run(let argv, let input):
            let r = Spawn.run(argv, input: input?.bytes, stderr: .merge)
            return r.succeeded ? .ok : .failed("\(argv[0]) ended with status \(r.code)\n"
                + String(decoding: r.stdout.suffix(failureOutputBytes), as: UTF8.self))
        case .write(let path, let contents):
            return put(contents, at: path, flags: O_TRUNC)
        case .append(let path, let contents):
            return put(contents, at: path, flags: O_APPEND)
        }
    }
}

/// How the command line shows an event; the exit status a final one means.
func show(_ e: Event) -> Int32? {
    switch e {
    case .step(let i, let n, let purpose): say("step \(i + 1) of \(n): \(purpose)"); return nil
    case .done(let device): say("done: \(device) holds the new system"); return 0
    case .failed(let i, let purpose, let output):
        say("could not \(purpose) (step \(i + 1))")
        FileHandle.standardError.write(Data(output.utf8))
        return 1
    case .refused(let why): say(why); return 2
    case .notPermitted: say("this account may not install (root, or abyss_install_user, may)"); return 2
    case .invalid(let why): say("the installer could not read the request: \(why)"); return 2
    case .busy: say("another install is running"); return 2
    case .restarting: say("restarting"); return 0
    case .steps(let list): for p in list { print(p) }; return 0
    case .machine: return 0
    }
}

func readPlan(_ path: String) -> Plan {
    do {
        return try Plan(propertyList: Array(try Data(contentsOf: URL(fileURLWithPath: path))))
    } catch {
        say("cannot read the plan \(path): \(error)")
        exit(2)
    }
}

/// `--socket PATH` and `--user NAME` from what follows the mode.
func options(_ rest: inout [String], allowed: Set<String>) -> [String: String] {
    var out: [String: String] = [:]
    while let a = rest.first, a.hasPrefix("--") {
        guard allowed.contains(a), rest.count >= 2 else { usage() }
        out[a] = rest[1]
        rest.removeFirst(2)
    }
    return out
}

// MARK: The socket

/// One frame's body from a stream.
func receiveFrame(_ fd: Int32) throws -> [UInt8] {
    let n = try frameLength(try UnixSocket.readExactly(fd, 4))
    return n == 0 ? [] : try UnixSocket.readExactly(fd, n)
}

func serve(socket path: String, user: String?) -> Never {
    guard getuid() == 0 else { say("--serve must run as root"); exit(2) }
    var permitted: UInt32?
    if let user {
        guard let pw = unsafe getpwnam(user) else { say("there is no user \(user)"); exit(2) }
        permitted = unsafe UInt32(pw.pointee.pw_uid)
    }
    signal(SIGPIPE, SIG_IGN)
    let installer = InstallServer(policy: CallerPolicy(permittedUID: permitted), machine: currentMachine,
                                  runner: SystemRunner(), restart: {
                                      say("restarting, as the session asked")
                                      _ = Spawn.run(["shutdown", "-r", "now"])
                                  })
    let server: IPC.Server
    // Anyone may connect; each request is checked against the kernel's account of its sender.
    do { server = try IPC.Server(path: path, mode: 0o666, transport: .stream) } catch {
        say("cannot listen on \(path): \(error)")
        exit(1)
    }
    server.requestTimeout = 10
    say("ready on \(path) for root" + (user.map { " and \($0)" } ?? ""))
    while true {
        let client: Int32
        do { client = try server.accept().release() } catch { say("accept: \(error)"); continue }
        // A connection to itself: an install runs for minutes while another asks.
        Thread.detachNewThread {
            defer { close(client) }
            guard let peer = try? UnixSocket.peerCredentials(client) else { return }
            let send: (Event) -> Void = { e in
                // A window that went away does not stop an install half written.
                try? UnixSocket.sendAll(client, frame(e.encoded()))
            }
            do {
                let request = try receiveFrame(client)
                installer.serve(request: request, callerUID: peer.uid, send: send)
            } catch {
                send(.invalid("\(error)"))
            }
        }
    }
}

func connect(socket path: String, plan: Plan) -> Never {
    // The raw descriptor, owned here until exit: an `OwnedFD` bound this way was
    // closed by the release build right after `connect`, before the first send.
    let sock: Int32
    do { sock = try IPC.connect(path: path, transport: .stream).release() } catch {
        say("cannot reach the installer at \(path): \(error)")
        exit(2)
    }
    do {
        try UnixSocket.sendAll(sock, frame(try Request.install(plan).encoded()))
        while true {
            let e = try Event(decoding: try receiveFrame(sock))
            if let status = show(e), e.isFinal { exit(status) }
        }
    } catch {
        say("the installer's answer: \(error)")
        exit(2)
    }
}

// MARK: The modes

// The new system's files get the modes the steps give them, not what the shell
// that started the installer keeps for its own: under `umask 077`, `pw -m` would
// make a home directory its account cannot enter.
umask(0o022)

var args = Array(CommandLine.arguments.dropFirst())
switch args.first {
case "--serve":
    args.removeFirst()
    let o = options(&args, allowed: ["--socket", "--user"])
    guard args.isEmpty else { usage() }
    serve(socket: o["--socket"] ?? defaultSocket, user: o["--user"])
case "--connect":
    args.removeFirst()
    let o = options(&args, allowed: ["--socket"])
    guard args.count == 1 else { usage() }
    connect(socket: o["--socket"] ?? defaultSocket, plan: readPlan(args[0]))
default:
    let dryRun = args.first == "--dry-run"
    if dryRun { args.removeFirst() }
    guard args.count == 1, !args[0].hasPrefix("--") else { usage() }
    let plan = readPlan(args[0])
    if !dryRun, getuid() != 0 {
        say("must run as root (or with --dry-run)")
        exit(2)
    }
    let machine: Machine
    switch currentMachine() {
    case .failure(let why): say(why.description); exit(2)
    case .success(let m): machine = m
    }
    let steps: [Step]
    switch compile(plan, on: machine) {
    case .failure(let refusal):
        say(refusal.description)
        exit(2)
    case .success(let s):
        steps = s
    }
    if dryRun {
        print(render(steps), terminator: "")
        exit(0)
    }
    exit(show(execute(steps, device: plan.disk.device, with: SystemRunner()) { _ = show($0) }) ?? 1)
}

/// Writes `contents` to `path` as the shell's `>` (`O_TRUNC`) or `>>` (`O_APPEND`) does: a file
/// that is not there is made, mode 0644 before the umask, in place (no temporary file renamed over
/// it, whose mode a later `fchmod` would have to set).
func put(_ contents: String, at path: String, flags: Int32) -> StepOutcome {
    let fd = unsafe open(path, O_WRONLY | O_CREAT | flags, 0o644)
    guard fd >= 0 else { return .failed("cannot open \(path): \(unsafe String(cString: strerror(errno)))") }
    defer { close(fd) }
    var bytes = Array(contents.utf8)[...]
    while !bytes.isEmpty {
        let n = unsafe bytes.withUnsafeBytes { unsafe write(fd, $0.baseAddress, $0.count) }
        if n < 0 {
            if errno == EINTR { continue }
            return .failed("cannot write \(path): \(unsafe String(cString: strerror(errno)))")
        }
        bytes = bytes.dropFirst(n)
    }
    return .ok
}
