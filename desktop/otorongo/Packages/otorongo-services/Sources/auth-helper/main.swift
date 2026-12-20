// SPDX-License-Identifier: BSD-2-Clause
//
// `auth-helper` (docs/AUTH-HELPER.md): the root process that answers the login window's and the lock screen's PAM
// conversation, because the session user cannot read the password database. Started by rc as `otorongo_authd`; it
// listens on `OTO_AUTH_SOCKET` (default `/var/run/otorongo/auth.sock`, mode 0666: the point is that the session user
// reaches it) and asks the kernel who called.
//
// Each connection is served by a child process, the same program run as `auth-helper --conversation PEER`, with the
// connection as descriptor 3. The daemon never runs PAM itself and never reads a password: a conversation that hangs
// (a PAM module waiting on the network, a client that says nothing) is killed at `conversationLimit` and answered
// "error", so nothing can wedge the daemon. At most `maxConversations` run at once; more are answered "busy".
// A refusal waits one second (a fixed delay) before it is answered, and is logged to syslog with the name and the
// caller's user and process id, never the password.

@_spi(Otorongo) import AuthHelperCore
import Foundation
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

let maxConversations = 8
let conversationLimit: Int64 = 15_000
let failureDelayMicroseconds: UInt32 = 1_000_000

func log(_ priority: Int32, _ text: String) {
    // The text never has the password in it (see AuthOutcome); the format string is constant.
    unsafe text.withCString { c in
        unsafe withVaList([c]) { unsafe vsyslog(priority, "%s", $0) }
    }
}

/// openlog keeps the pointer it is given, so the identity must outlive the call: a copy that is never freed.
func openSystemLog() {
    let ident = unsafe strdup("otorongo_authd")
    unsafe openlog(ident, LOG_PID, LOG_AUTH)
}

struct SystemUsers: UserDirectory {
    func exists(_ name: String) -> Bool { unsafe getpwnam(name) != nil }
}

struct PAMChecker: PasswordChecker {
    func check(service: String, user: String, password: String) -> PAM.Result {
        PAM.authenticateHere(service: service, user: user, password: password)
    }
}

func now() -> Int64 {
    var ts = timespec()
    unsafe clock_gettime(CLOCK_MONOTONIC, &ts)
    return Int64(ts.tv_sec) * 1000 + Int64(ts.tv_nsec) / 1_000_000
}

// MARK: - The child: one conversation on descriptor 3

func conversation(peer: String) -> Never {
    let conn: Int32 = 3
    let helper = AuthHelper(checker: PAMChecker(), users: SystemUsers(), failureDelay: { usleep(failureDelayMicroseconds) })
    guard let got = try? UnixSocket.receive(conn, capacity: AuthWire.maxRecord, maxDescriptors: 0), !got.truncated,
          !got.peerClosed else {
        exit(1)
    }
    var record = got.bytes
    let (reply, outcome) = helper.handle(record: record)
    AuthWire.wipe(&record)
    switch outcome {
    case .accepted(let user): log(LOG_INFO, "accepted \(user) for \(peer)")
    case .denied(let user, let why): log(LOG_NOTICE, "denied \(user) for \(peer): \(why)")
    case .refused(let why): log(LOG_WARNING, "refused a request from \(peer): \(why)")
    }
    do { try UnixSocket.send(conn, reply, endOfRecord: true) } catch { exit(1) }
    exit(0)
}

if CommandLine.arguments.count >= 3, CommandLine.arguments[1] == "--conversation" {
    openSystemLog()
    conversation(peer: CommandLine.arguments[2])
}

// MARK: - The daemon

final class Active {
    var child: Spawn.Child?
    let connection: OwnedFD
    let deadline: Int64
    let descriptor: Int32
    let pid: Int32
    init(child: consuming Spawn.Child, connection: consuming OwnedFD, deadline: Int64) {
        self.descriptor = child.descriptor; self.pid = child.pid
        self.child = consume child; self.connection = connection; self.deadline = deadline
    }
}

func reply(_ fd: Int32, _ status: AuthWire.Status, _ message: String) {
    _ = try? UnixSocket.send(fd, AuthWire.encodeReply(status, message), endOfRecord: true)
}

signal(SIGPIPE, SIG_IGN)
openSystemLog()
let environment = ProcessInfo.processInfo.environment
let path = AuthHelperClient.socketPath(environment: environment)
guard let program = Spawn.resolveExecutable(CommandLine.arguments[0]) else {
    log(LOG_ERR, "cannot find my own program to run conversations")
    exit(1)
}
let server: IPC.Server
do { server = try IPC.Server(path: path, mode: 0o666) } catch {
    log(LOG_ERR, "can't listen on \(path): \(error)")
    exit(1)
}
log(LOG_INFO, "ready on \(path)")

var active: [Active] = []
while true {
    var fds = [pollfd(fd: server.fd, events: Int16(POLLIN), revents: 0)]
    for a in active { fds.append(pollfd(fd: a.descriptor, events: Spawn.Child.exitEvents | Int16(POLLIN | POLLHUP | POLLERR), revents: 0)) }
    let t = now()
    var wait: Int64 = 1000
    for a in active { wait = min(wait, max(0, a.deadline - t)) }
    let n = unsafe poll(&fds, nfds_t(fds.count), Int32(wait))
    if n < 0 && errno != EINTR { log(LOG_ERR, "poll: \(SystemError.text(errno))"); exit(1) }

    // Finished or overdue conversations.
    let t2 = now()
    var still: [Active] = []
    for (i, a) in active.enumerated() {
        let ready = n > 0 && (fds[i + 1].revents & Int16(POLLIN | POLLHUP | POLLERR) != 0 || fds[i + 1].revents & Spawn.Child.exitEvents != 0)
        if ready {
            let status = (try? a.child.take()!.reap()) ?? -1
            // Exit status 0 means the child answered; anything else did not.
            if status != 0 {
                reply(a.connection.raw, .error, "the conversation failed")
                log(LOG_WARNING, "a conversation ended with status \(status)")
            }
        } else if t2 >= a.deadline {
            // The child has not been reaped, so its pid is still its own.
            kill(a.pid, SIGKILL)
            _ = try? a.child.take()!.reap()
            reply(a.connection.raw, .error, "timed out")
            log(LOG_WARNING, "a conversation timed out and was killed")
        } else {
            still.append(a)
        }
    }
    active = still

    guard n > 0, fds[0].revents & Int16(POLLIN) != 0 else { continue }
    let client: OwnedFD
    do { client = try server.accept() } catch { log(LOG_WARNING, "accept: \(error)"); continue }
    // What the kernel says about the other end, never what it sends.
    guard let creds = try? UnixSocket.peerCredentials(client.raw) else { continue }
    if active.count >= maxConversations {
        reply(client.raw, .error, "busy")
        log(LOG_WARNING, "busy: a request from uid \(creds.uid) was turned away")
        continue
    }
    let peer = "uid \(creds.uid) pid \(creds.pid.map(String.init) ?? "?")"
    do {
        let child = try Spawn.supervised([program, "--conversation", peer], passing: [client.raw])
        active.append(Active(child: child, connection: client, deadline: now() + conversationLimit))
    } catch {
        reply(client.raw, .error, "cannot start a conversation")
        log(LOG_ERR, "spawn: \(error)")
    }
}
