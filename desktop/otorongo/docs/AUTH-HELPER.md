# The authentication helper

Status: built and verified in an amd64 guest (`docs/d4/AMD64.md`, "D8"; log `docs/d4/amd64/pam-helper.log`; not yet run on aarch64). Owner's decision, 2026-12-20: PAM login for
a session user goes through a privileged helper.

## Why

`loginwindow` (and with it `oto-greeter` and `oto-lock`) runs as the session user: rc starts it with `daemon -u USER`.
On FreeBSD `pam_unix` reads `master.passwd`, which only root can read, so for an ordinary user every password, right or wrong,
is refused. Running the login window as root would put the whole interface, with its libraries and fonts, in a privileged
process. Instead one small root process answers the PAM conversation.

## Parts

| Part | Where |
|---|---|
| Protocol bytes (`AuthWire`) and client (`AuthHelperClient`) | `Packages/otorongo-platform/Sources/OtoPlatform/AuthHelper.swift` |
| Client choice (helper when there, else PAM in the process) | `OtoPlatform/PAM.swift`, `PAM.authenticate` |
| Decisions (`AuthHelper`: limits, service, user, delay) | `Packages/otorongo-services/Sources/AuthHelperCore` |
| The daemon `libexec/otorongo/auth-helper` | `Packages/otorongo-services/Sources/auth-helper/main.swift` |
| rc script `otorongo_authd` | `ports/x11/otorongo/files/otorongo_authd.in` |

The greeter (`PAMAuthenticator`) and the lock screen call `PAM.authenticate(service: "otorongo", ...)`. When the socket
(`OTO_AUTH_SOCKET`, default `/var/run/otorongo/auth.sock`) is present, that call asks the helper; with no socket, or a stale
file nobody listens on, it runs PAM in its own process, as before (root, Linux, development). Any other service name
(the fallback `login`, `OTO_PAM_SERVICE`) never goes to the helper. `--fake-auth` is untouched.

## Protocol

One request and one reply, one record each on a `SOCK_SEQPACKET` connection; at most 1024 bytes.

```
request  "OAQ" 1   serviceLen u8, service   userLen u8, user   passwordLen u16 big endian, password
reply    "OAR" 1   status u8 (0 accepted, 1 denied, 2 error)   messageLen u8, message (printable ASCII, at most 80)
```

Limits: service 32 bytes, user name 64, password 512. The codec parses bytes, not text; no field may hold a NUL. The reply's
message is the helper's own words ("service not allowed", "busy", "timed out"), never anything the client sent.

## What the daemon does

1. Listens on the socket (mode 0666, in `/var/run/otorongo`, root's directory, mode 0755: nobody else can replace the file).
   The kernel reports each caller's user and process id (`getpeereid` / `SO_PEERCRED`); they go in the log.
2. For every connection starts a child, the same program as `auth-helper --conversation`, with the connection as descriptor 3.
   **The daemon never reads a password and never runs PAM**; a PAM module that hangs, or a client that says nothing, can
   only hang its own child. The daemon kills a child after 15 seconds and answers `error`. At most 8 conversations run at
   once; the ninth is answered `error "busy"`.
3. The child reads the request (the connection has a 2 second receive limit), and decides:
   - does not decode, or is over a limit: `error`;
   - service is not exactly `otorongo`: `error` (so the socket cannot be used to test `sshd`'s or `su`'s stacks);
   - user name is not a plausible account name, or `getpwnam` does not know it: `denied`, after the same delay as a
     wrong password, so the reply does not say which names are accounts;
   - PAM: `pam_authenticate` then `pam_acct_mgmt` (expired or locked accounts, `pam_nologin`) in the same conversation.
     Accepted, `denied`, or `error` when PAM cannot be started.
4. **A refusal waits one second** (fixed) before it is answered, then is logged to syslog (facility `auth`) as
   `denied NAME for uid U pid P: why`. Successes are logged at `info`. The password is in no log line, reply or error text:
   the log text is built from the name, the caller and a fixed reason only (`AuthOutcome` has no password field; a test
   checks every outcome and reply for the secret).
5. The password buffers (the request record, the copy handed to PAM's conversation) are overwritten with zeros when used.
   The client wipes its request record the same way. **Not wiped:** the Swift `String` the greeter holds while the
   person types (Swift offers no way), and PAM's own copies inside libpam.

No PAM session is opened: `loginwindow` starts the user's session.

## Threat model

Who can connect: any local user (and anything running as one). That is the point, since the greeter runs as the session
user and lists every account.

What an attacker with the socket can do:

- **Guess passwords for any local account.** This is already possible through `su(1)` and `login(1)` (`su` needs the
  password of the target; it needs `wheel` only for root). The helper adds a one-second delay per failure inside each
  conversation, at most 8 at once, so about 8 guesses a second against one account, slower than a local `su` loop, and every
  failure is in syslog with the caller's user and process id. It adds no way to learn whether a name is an account.
- **Delay other logins** by filling the 8 slots: a local denial of service of the login window. The limit of 8 and the
  15 second kill keep it from becoming a hang; the session in progress is not affected, and root's `service otorongo_authd
  restart` clears it. A per-caller limit and a lockout per account were left out: a lockout per account would let any user
  lock out anyone else.
- **Not:** run anything as root, read the password database, name another PAM service, authenticate as a user that does not
  exist, or make the daemon wait forever.

What the helper does not defend against: root, or a process that can already `ptrace` the login window (it holds the
password while it is typed). A compromised session user can already read keystrokes.

Possible later hardening: a group (`otorongo-login`) for the socket instead of 0666; a failure counter per account with a
growing delay (careful: lockout as above); PAM's own `pam_faildelay` in `etc/pam.d/otorongo`.

## Operating it

```
sysrc otorongo_authd_enable=YES
service otorongo_authd start        # status, stop
tail /var/log/auth.log              # or /var/log/messages: denied/accepted lines
```

`otorongo_session` runs after it (`REQUIRE`). `otorongo_authd_socket` and `OTO_AUTH_SOCKET` name another path (the client
reads `OTO_AUTH_SOCKET` too). The PAM stack is `PREFIX/etc/pam.d/otorongo`.

## Tests

`swift test` in `otorongo-platform` (`AuthHelperTests`: codec, limits, wipe, client over a socket pair, timeout, stale
socket, no password in a failure) and `otorongo-services` (`AuthHelperTests`: decisions with a fake PAM and users). All run
in a few milliseconds without PAM or root. `tools/smoke/greeter.sh` with `OTO_GREETER_PASSWORD` is the end-to-end check, run
as the ordinary user in a guest.
