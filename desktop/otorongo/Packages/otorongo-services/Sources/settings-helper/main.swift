// SPDX-License-Identifier: BSD-2-Clause
//
// `settings-helper` (PHASE6 P6.0b): the one root process that applies what a
// System Preferences pane changes system-wide. Not a session service: it is
// started by the system (rc.d on FreeBSD, a unit on Linux) and listens on
// `OTO_SETTINGS_SOCKET` (default `/var/run/otorongo/settings-helper.sock`),
// mode 0666, **asking the kernel who called** on every connection. Everything
// else is `SettingsHelperCore`: only `wheel` and root are served, only with a
// key that an administrator's password gave (root needs none), and only closed
// `SettingsPlan`s are applied. The password is checked by PAM's service
// `otorongo`, through `auth-helper` when it runs (docs/AUTH-HELPER.md).
//
// One request, one reply, one connection at a time; a client that says nothing
// is dropped at the timeout.

import Foundation
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
import SettingsHelperCore

#if canImport(Glibc)
import Glibc
#endif

func say(_ line: String) {
    FileHandle.standardError.write(Data("settings-helper: \(line)\n".utf8))
}

struct Unsupported: Error, CustomStringConvertible {
    var description: String
}

#if !os(Linux)
let rcSettings = RCSettings { argv in
    let r = Spawn.run(argv, stderr: .merge)
    return (r.code, r.stdoutText)
}
#endif

/// Applies plans to this system. Each is a few system calls on values the plan's decoder has already checked.
struct SystemExecutor: PlanExecutor {
    func apply(_ plan: SettingsPlan) throws {
        switch plan {
        case .setTime(let seconds):
            var ts = timespec(tv_sec: Int(seconds), tv_nsec: 0)
            guard unsafe clock_settime(CLOCK_REALTIME, &ts) == 0 else {
                throw Unsupported(description: unsafe "clock_settime: \(String(cString: strerror(errno)))")
            }
        case .setTimeZone(let name):
            // The decoder allows only letters, digits and `_+-` in `/`-separated parts, none starting with a dot,
            // so the path stays under the zone directory; the file must be there.
            let zone = "/usr/share/zoneinfo/" + name
            var st = stat()
            guard unsafe stat(zone, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
                throw Unsupported(description: "no such zone \(name)")
            }
            let link = "/etc/localtime"
            let temp = link + ".otorongo-new"
            unsafe unlink(temp)
            guard unsafe symlink(zone, temp) == 0, unsafe rename(temp, link) == 0 else {
                throw Unsupported(description: unsafe "localtime: \(String(cString: strerror(errno)))")
            }
        case .setHostName(let name):
            let rc = unsafe name.withCString { unsafe sethostname($0, numericCast(name.utf8.count)) }
            guard rc == 0 else {
                throw Unsupported(description: unsafe "sethostname: \(String(cString: strerror(errno)))")
            }
            #if !os(Linux)
            try rcSettings.keepHostName(name)
            #endif
        case .setSharing(.remoteLogin, let on):
            #if os(Linux)
            throw Unsupported(description: "sharing is not applied on this system")
            #else
            try rcSettings.setRemoteLogin(on)
            #endif
        }
    }
}

/// Root, or a member of `wheel`, by the group database: its member list, or that group as the user's primary.
func isWheelMember(_ uid: UInt32) -> Bool {
    guard let group = unsafe getgrnam("wheel"), let pw = unsafe getpwuid(uid_t(uid)) else { return false }
    if unsafe pw.pointee.pw_gid == group.pointee.gr_gid { return true }
    let name = unsafe String(cString: pw.pointee.pw_name)
    var member = unsafe group.pointee.gr_mem
    while let entry = unsafe member?.pointee {
        if unsafe String(cString: entry) == name { return true }
        unsafe member = unsafe member?.advanced(by: 1)
    }
    return false
}

/// Whether the password is the account's. A refusal takes a second at least, whoever checks it.
func checkPassword(_ user: String, _ password: [UInt8]) -> PasswordAnswer {
    let start = ContinuousClock.now
    switch PAM.authenticate(service: PAM.defaultService(), user: user, password: String(decoding: password, as: UTF8.self)) {
    case .accepted:
        say("the padlock was opened with \(user)'s password")
        return .accepted
    case .rejected:
        let left = Duration.seconds(1) - start.duration(to: .now)
        if left > .zero { usleep(UInt32(left / .microseconds(1))) }
        say("a password for \(user) was refused")
        return .refused
    case .unavailable(let why):
        say("no password check: \(why)")
        return .unavailable("the password could not be checked")
    }
}

signal(SIGPIPE, SIG_IGN)
let helper = SettingsHelper(
    policy: CallerPolicy(isWheelMember: isWheelMember),
    passwords: PasswordPolicy(userID: { name in unsafe getpwnam(name).map { unsafe UInt32($0.pointee.pw_uid) } }, check: checkPassword),
    executor: SystemExecutor())
let path = ProcessInfo.processInfo.environment["OTO_SETTINGS_SOCKET"] ?? "/var/run/otorongo/settings-helper.sock"
let server: IPC.Server
do { server = try IPC.Server(path: path, mode: 0o666) } catch {
    say("can't listen on \(path): \(error)")
    exit(1)
}
say("ready on \(path)")

while true {
    let client: OwnedFD
    do { client = try server.accept() } catch { say("accept: \(error)"); continue }
    // What the kernel says about the other end, never what it sends.
    guard let creds = try? UnixSocket.peerCredentials(client.raw) else { continue }
    do {
        let got = try UnixSocket.receive(client.raw, capacity: RequestWire.maxRequest, maxDescriptors: 0)
        for fd in got.descriptors { close(fd) }
        let reply = got.truncated
            ? HelperReply.encode(.invalid, "request too large")
            : helper.handle(request: got.bytes, callerUID: creds.uid, callerPID: creds.pid)
        try UnixSocket.send(client.raw, reply, endOfRecord: true)
    } catch {
        say("a request: \(error)")
    }
}
