// SPDX-License-Identifier: BSD-2-Clause
//
// Where a session's sockets live and what each process is told about them
// (PHASE2 P2.14). New for Otorongo; ADE's anchor read the same facts from
// its plan file.

import Foundation
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC

/// The session's runtime directory and the WindowServer's two sockets.
@_spi(Otorongo)
public struct SessionLayout: Equatable, Sendable {
    /// `$XDG_RUNTIME_DIR`, made by `loginwindow` when the system gave none
    /// (FreeBSD sets none, ADE HANDOFF §2.31).
    public let runtimeDir: String
    /// The WindowServer's ordinary Wayland socket: every app's
    /// `WAYLAND_DISPLAY`.
    public let waylandSocket: String
    /// The privileged socket (mode 0600, WINDOWSERVER-AND-SHELL §4.2). Only
    /// `loginwindow` connects to it, once for each shell process, and hands
    /// the connection over; its path is never put in anyone's environment.
    public let privilegedSocket: String
    /// `bootstrapd`'s socket (PHASE3 P3.7): where OtoIPC's `Bootstrap`
    /// looks for it.
    public let bootstrapSocket: String
    /// Where `dbus-bridge` listens: the session's D-Bus "bus" for GTK, which
    /// is a bridge and never a bus (ADR-0005, FOREIGN-APPS §3).
    public let dbusSocket: String
    /// The X display XWayland answers on (":1"), once the WindowServer runs
    /// one: what `DISPLAY` is for everything the session starts. Nil while
    /// XWayland is off, and then no `DISPLAY` is given at all.
    public var display: String?
    /// Where the WindowServer publishes that display (`--x-display-file`),
    /// only when it was asked to run XWayland (P6.0d, opt-in).
    public var xDisplayFile: String { socketDir + "/x-display" }

    public init(runtimeDir: String) {
        self.runtimeDir = runtimeDir
        let dir = runtimeDir + "/otorongo"
        waylandSocket = dir + "/wayland-0"
        privilegedSocket = dir + "/wayland-privileged"
        bootstrapSocket = dir + "/bootstrap.sock"
        dbusSocket = dir + "/bus"
    }

    /// The directory the sockets are in (IPC's runtime directory too).
    public var socketDir: String { runtimeDir + "/otorongo" }

    /// What every session process is told: where the runtime directory is
    /// and which display to use. Not `GTK_CSD=0`: plain GTK 3 apps ask for
    /// server-side frames without it, and header-bar apps keep their own
    /// frames (PHASE2 P2.0c, revised by the owner 2026-11-28).
    public var sessionEnvironment: [String: String] {
        var env = ["XDG_RUNTIME_DIR": runtimeDir, "WAYLAND_DISPLAY": waylandSocket,
                   "DBUS_SESSION_BUS_ADDRESS": "unix:path=" + dbusSocket]
        if let display { env["DISPLAY"] = display }
        return env
    }

    /// An X display name as the WindowServer writes it: ":N", or ":N.M",
    /// digits only, one line. Anything else is not a display (the file is
    /// ours, but what is in a file is read as data).
    public static func parseDisplay(_ bytes: [UInt8]) -> String? {
        var b = bytes
        if b.last == 0x0A { b.removeLast() }
        guard b.count >= 2, b.count <= 16, b[0] == UInt8(ascii: ":") else { return nil }
        var digits = 0, dots = 0
        for c in b.dropFirst() {
            if c >= 0x30 && c <= 0x39 { digits += 1 } else if c == 0x2E && dots == 0 && digits > 0 { dots = 1 } else { return nil }
        }
        return b.last == 0x2E ? nil : String(decoding: b, as: UTF8.self)
    }

    /// The display published at `path`, or nil when there is none: XWayland is off.
    public static func readDisplay(atPath path: String) -> String? {
        let fd = unsafe open(path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var buffer = [UInt8](repeating: 0, count: 32)
        let n = unsafe buffer.withUnsafeMutableBufferPointer { unsafe read(fd, $0.baseAddress, $0.count) }
        guard n > 0 else { return nil }
        return parseDisplay(Array(buffer[0..<n]))
    }

    /// What a child is told, given whether it is a shell process. A shell
    /// process also gets `WAYLAND_SOCKET=3`: libwayland connects through
    /// that descriptor and removes the variable, so nothing the shell
    /// launches inherits the privileged connection (ADE HANDOFF §2.65).
    /// Its children get `WAYLAND_DISPLAY`, the ordinary socket.
    public func environment(for spec: ComponentSpec) -> [String: String] {
        var env = sessionEnvironment
        if spec.privileged { env["WAYLAND_SOCKET"] = "3" }
        if let fd = spec.grantDescriptor { env[Bootstrap.grantVariable] = String(fd) }
        for (k, v) in spec.environment { env[k] = v }
        return env
    }

    /// `bootstrapd`'s command line: where to listen, and its end of the
    /// control connection as descriptor 3.
    public func bootstrapdArguments(executable: String) -> [String] {
        [executable, "--socket", bootstrapSocket, "--control-fd", "3"]
    }

    /// The WindowServer's command line: its mode, then where to listen.
    public func windowServerArguments(executable: String, headless: Bool) -> [String] {
        [executable, headless ? "headless" : "run",
         "--socket", waylandSocket, "--privileged-socket", privilegedSocket]
    }

    /// The layout for `environment`, making the runtime directory when
    /// `XDG_RUNTIME_DIR` is unset: `$TMPDIR` (or `/tmp`) plus
    /// `otorongo-runtime-<uid>`, mode 0700, ours, not a symbolic link. The
    /// socket directory inside it is made too.
    public static func prepare(environment: [String: String]) throws(SystemError) -> SessionLayout {
        let dir: String
        if let x = environment["XDG_RUNTIME_DIR"], !x.isEmpty {
            dir = x
        } else {
            var tmp = environment["TMPDIR"] ?? "/tmp"
            if tmp.isEmpty { tmp = "/tmp" }
            while tmp.count > 1 && tmp.hasSuffix("/") { tmp.removeLast() }
            dir = tmp + "/otorongo-runtime-\(geteuid())"
            try makePrivateDirectory(dir)
        }
        let layout = SessionLayout(runtimeDir: dir)
        try makePrivateDirectory(layout.socketDir)
        return layout
    }

    /// Make `dir` (mode 0700) if it is missing, then check it is a directory,
    /// ours, and 0700. `lstat`: a symbolic link planted there is refused.
    static func makePrivateDirectory(_ dir: String) throws(SystemError) {
        if unsafe mkdir(dir, 0o700) != 0 && errno != EEXIST { throw .last("mkdir \(dir)") }
        var st = stat()
        guard unsafe lstat(dir, &st) == 0 else { throw .last("lstat \(dir)") }
        guard st.st_mode & S_IFMT == S_IFDIR else { throw SystemError("\(dir)", errno: ENOTDIR) }
        guard st.st_uid == geteuid() else { throw SystemError("\(dir) is not ours", errno: EPERM) }
        if st.st_mode & 0o777 != 0o700, unsafe chmod(dir, 0o700) != 0 { throw .last("chmod 0700 \(dir)") }
    }
}

/// Whether something is listening at a Unix socket path.
///
/// **Connecting is the readiness test.** The file appearing is not: `bind`
/// makes it and `listen` is a separate call, so a client that came in
/// between gets ECONNREFUSED (ADE HANDOFF §2.42). The connection is dropped
/// at once; it reaches no protocol.
@_spi(Otorongo)
public func socketAccepts(_ path: String, transport: IPC.Transport = .stream) -> Bool {
    (try? IPC.connect(path: path, transport: transport)) != nil
}

/// Jaguar's login items: `AutoLaunchedApplicationDictionary` in the
/// `loginwindow` preferences domain, an array of dictionaries whose `Path`
/// names what to open. Phase 2 opens executables; `.app` bundles wait for
/// Launch Services (Phase 4).
@_spi(Otorongo)
public enum LoginItems {
    /// The `org.otorongo.loginwindow` domain where stock `UserDefaults`
    /// keeps it (ADR-0006, Phase 0 amendment): in `$XDG_CONFIG_HOME` when
    /// that is an absolute path, else in `~/.config`.
    public static func defaultsPath(home: String, environment: [String: String]) -> String {
        var dir = home + "/.config"
        if let x = environment["XDG_CONFIG_HOME"], x.utf8.first == UInt8(ascii: "/") { dir = x }
        return dir + "/org.otorongo.loginwindow.plist"
    }

    /// The paths listed in the plist at `path`: none when the file is
    /// missing or isn't the expected shape.
    public static func paths(fromPlistAt path: String) -> [String] {
        guard let data = FileManager.default.contents(atPath: path),
              let root = unsafe try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              let items = root["AutoLaunchedApplicationDictionary"] as? [[String: Any]] else { return [] }
        return items.compactMap { $0["Path"] as? String }.filter { !$0.isEmpty }
    }
}
