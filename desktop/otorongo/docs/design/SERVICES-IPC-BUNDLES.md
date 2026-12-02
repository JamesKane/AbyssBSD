# Design: services, IPC and bundles

- Status: Draft
- Date: 2026-11-27
- Depends on: [ADR-0005](../adr/0005-no-bus-ports-shaped-ipc.md), [ADR-0006](../adr/0006-app-bundles-and-plists.md)
- Borrows from: ADE `CurrentIPC` (Swift at `e329b0c2^:desktop/de/currentipc`), `MenuWire`, PRODUCT §5.5–5.6

## 1. Why the IPC is shaped like Mach ports

In Jaguar, a process found a service by asking the bootstrap server for a
name and getting a **send right** back. After that it talked to the service
directly, and could hand rights to other processes inside messages. That model
is capability IPC, and it is what the personality's `sys/mach` and
`darwinlaunchd` will provide for real.

Otorongo uses the same model on FreeBSD primitives, so that its services can
later be reached through Mach ports without a redesign:

| Mach concept | Otorongo on FreeBSD | AbyssBSD-Rust personality |
|---|---|---|
| bootstrap port, `bootstrap_look_up(name)` | `bootstrapd` socket, `lookup(name)` returns a connected socket fd | `darwinlaunchd` |
| send right | a connected `SOCK_SEQPACKET` fd | Mach send right |
| port right in a message | fd via `SCM_RIGHTS` | port descriptor |
| out-of-line memory | sealed `shm_open(SHM_ANON)` fd (`F_SEAL_*` where available) | OOL descriptor |
| audit trailer (sender's uid/pid) | `LOCAL_PEERCRED` | audit trailer |
| dead-name notification | `EV_EOF` on the fd in kqueue | `MACH_NOTIFY_DEAD_NAME` |

## 2. `bootstrapd`

Built in Phase 3 (PHASE3 P3.7, owner's decision P3.0a): the daemon is
`otorongo-services`' `bootstrapd`, the client is `OtoIPC`'s `Bootstrap`.

- One per session, started first by `loginwindow`, before the
  WindowServer. Its socket is `$XDG_RUNTIME_DIR/otorongo/bootstrap.sock`
  (mode 0600; mind the 104-byte `sun_path`). Readiness is a connection
  that succeeds.
- **A name service only.** `bootstrapd` never relays a message and keeps no
  state but the table of names. Every connection is non-blocking, so no
  client or service can stall it.
- **Names** are bytes: 1–64 of `[A-Za-z0-9._-]`, no empty dot-separated
  part. There are two name spaces:
  - **per-process names** end in `.<pid>` (`menus.com.example.converter.4242`);
    only the process with that pid may claim one (the peer credentials of
    the claiming connection);
  - **system names** are every other name (`com.otorongo.pbs`); only a
    process `loginwindow` started for that name may claim it.
- **Check-in**: a service sends `check-in {name}` on a connection it keeps;
  the name is released when that connection closes (the dead-name
  notification of §1). A system name is claimed through a **granted
  connection**: `loginwindow` holds the other end of a control socket pair
  `bootstrapd` got as descriptor 3. For each service it starts, it makes a
  socket pair, sends one end to `bootstrapd` with `grant {name}`, and hands
  the other to the child as descriptor 3 with `OTO_BOOTSTRAP_FD=3`. That
  connection may claim exactly that name and nothing else; holding it is
  the right, so there is no pid to race and no token to steal. The client
  library unsets the variable and makes the descriptor close-on-exec, so
  nothing the service starts inherits the grant. `bootstrapd` exits when
  the control connection closes; `loginwindow` ends the session if
  `bootstrapd` exits.
- **Foreign menus** (PHASE4 S6.2): one exception to the per-process rule.
  `dbus-bridge` serves each GTK window's menus under
  `menus.<app>_w<window>.<pid>`, where the pid is the GTK application's
  (`ForeignMenuWire.address`; the `_` never occurs in an application's own
  MenuWire name). The connection holding the system name
  `com.otorongo.dbus-bridge` may send more `check-in`s for names of exactly
  that shape (`ForeignMenuWire.isAddress`) and no other; each is answered
  `claimed {name, ok}`, refused if someone else holds the name, and released
  by `release {name}` or when that connection closes. The trust is the
  channel's, not a pid's: that connection is the end of the private socket
  pair `loginwindow` granted to the process it started for the name (whose
  pid `bootstrapd` can't learn anyway, since a socket pair's peer
  credentials are its maker's). A client claiming such a name still meets
  the per-process rule. `connect` says which name a client looked up.
- **Look-up**: a client sends `look-up {name}`. `bootstrapd` makes a socket
  pair, sends one end to the service down its check-in connection as
  `connect {name, uid, gid, pid, connection}`, with the credentials read from
  **the client's own connection to `bootstrapd`** (the only place they are
  true: a descriptor passed on carries the credentials of whoever made it),
  and returns the other end to the client. A service that isn't reading is
  reported as busy, never waited for.
- **List**: `list {prefix}` returns the names held (for `otomenu list` and,
  later, the menu bar).
- **Without `bootstrapd`** (nested development, tests, another compositor):
  `Bootstrap.checkIn` listens on `$XDG_RUNTIME_DIR/otorongo/<name>.sock`
  and `Bootstrap.lookUp` connects there; the service takes credentials from
  the socket. The client library picks the path by whether `bootstrapd`
  answers a connection.
- **On demand** (Phase 4, S4.4): services declared in a plist
  (`/usr/local/Otorongo/System/Library/LaunchAgents/*.plist`,
  `launchd.plist(5)`'s key names: `Label`, `ProgramArguments`,
  `MachServices`, `KeepAlive`, `Disabled`) are started on first look-up.
  `loginwindow` reads them, and it alone starts processes: it `declare`s
  each such name to `bootstrapd`, which sends `start {name}` back when one
  is looked up. A service that exits is started again at the next look-up,
  within `loginwindow`'s restart budget; one given up on is `withdraw`n. A
  kept-alive agent is an ordinary component. None gets the privileged
  connection.
- **A service on its way** (granted to a process `loginwindow` has started,
  or asked for) can be looked up before it checks in. The client has its end
  at once; `bootstrapd` keeps the service's and hands it over at check-in,
  so what the client sends meanwhile waits in the socket, as in a Mach port.
  If the service doesn't come (its grant closes unused, it is withdrawn, or
  10 s pass) the client reads the end of the connection. At most 32 are held
  for one name and 128 in all. `list` names only what is held now.
- **Not a bus**: there are no broadcasts, no name-owner-changed signals, no
  monitoring, and no routing. Distributed notifications are a *service*
  (`notifyd`) that clients subscribe to, with per-name filtering on the
  sender's side.
- Jailed or sandboxed apps get a `bootstrapd` *view* restricted to an
  allowlist of names. This is where a future sandbox hooks in.

## 3. Message format

- Transport: `SOCK_SEQPACKET`, one message per record, sent with `MSG_EOR`.
- Framing: CurrentIPC's typed fields (4-byte big-endian lengths, tagged
  fields) are kept so the existing Swift code and its cross-language fixtures
  carry over. Records are capped at 64 KiB, and bigger payloads travel as a
  sealed anonymous memory object (`memfd_create`, on Linux and FreeBSD):
  `SealedMemory` in `OtoPlatform`. The reader requires the write, grow and
  shrink seals and refuses anything else, since reading a file another
  process controls could wait on it for ever. Built for large menu replies
  (PHASE4 S2.1).
- Each service declares its messages in a small IDL (a Swift DSL, or a
  plist), from which client and server stubs are generated. That is MIG's
  role in Jaguar. A later generator can emit a Mach-message variant for
  the personality.
- Parsers are byte-oriented, never `String`-based, and fuzzed.

## 4. The services

| Service | Name | Purpose | Notes |
|---|---|---|---|
| Pasteboard | `com.otorongo.pbs` | `NSPasteboard`: general, find, font, ruler (**not drag**: a drag's data travels on the application's own data-device connection, so its pasteboard stays in the application); type lists; **lazy promises** (the owner provides data on demand via a callback right) | Bridges to Wayland for foreign apps as a client of `ext-data-control`, offered only on the privileged socket; the WindowServer talks to no service ([PHASE4](../PHASE4.md) P4.0c). |
| Distributed notifications | `com.otorongo.notifyd` | `NSDistributedNotificationCenter` (no `notify(3)` tokens: [PHASE4](../PHASE4.md) D9) | Subscribers filter by name; posting is rate-limited per sender. |
| Launch Services | `com.otorongo.lsd` | Index of every `.app` (native and synthesized), `CFBundleDocumentTypes`, URL schemes, `NSServices`; "open this URL / file with the default app"; `open(1)` | Watches the application folders with kqueue. Bridges `xdg-open` and `mimeapps.list` so both worlds agree on defaults. |
| Menus | per-app vocabulary service, plus `com.otorongo.menubar` | MenuWire: describe, validate, activate, subscribe. Typed verbs, so menus are also the scripting surface (`otomenu` CLI) | ADE's MenuWire, unchanged in shape, under per-process names `menus.<bundle id>.<pid>` (Phase 3, P3.7). Fixed: a stalled subscriber no longer blocks the service. |
| Fonts | in-process (fontconfig) | no font server | Jaguar's ATSServer is not reproduced. |
| Preferences | files, no daemon | `UserDefaults` domains as `~/Library/Preferences/<domain>.plist`, atomic rename, kqueue watch | `defaults(1)` tool with Jaguar syntax. A daemon (`cfprefsd`) arrived after Jaguar and is not needed. |
| Portal | `com.otorongo.portal` | file chooser returning a **descriptor** (for sandboxed apps), screenshot, open URI | Also served to foreign apps through `dbus-bridge`. |
| Network discovery | `mDNSResponder` (Apache-2.0, in ports) | Rendezvous, which was Jaguar's headline networking feature | Finder's Network and Sharing preferences use `dns_sd.h`. |
| Search | `com.otorongo.mds` | Spotlight (10.4): a per-user metadata and content index, importer plug-ins per document type (`.mdimporter`-shaped bundles that run sandboxed), queries from the menu-bar search field and Finder's search | Watches with kqueue where practical, plus periodic crawl; importers are untrusted parsers, so each runs in Capsicum. The index stays in `~/Library/Caches`, never leaves the machine. |
| Printing | CUPS (Apache-2.0) | as in Jaguar, which adopted CUPS in 10.2 | Print panel → CUPS. |

## 5. Bundles

[ADR-0006](../adr/0006-app-bundles-and-plists.md) covers the decision. The
layout:

```
Foo.app/
  Contents/
    Info.plist            CFBundleIdentifier, CFBundleExecutable, CFBundleName,
                          CFBundleIconFile, CFBundleDocumentTypes, CFBundleURLTypes,
                          NSServices, NSPrincipalClass, LSMinimumSystemVersion,
                          OTOArchitectures (amd64, aarch64)
    FreeBSD/Foo           ELF executable (ADR-0006, amendment 2: stock Foundation looks here)
    Resources/            Foo.icns, *.lproj/, theme-able images, nibs (later)
    Frameworks/           private .framework bundles (rpath @executable_path/../Frameworks)
    PlugIns/              .menu extras, .prefPane, .service bundles
```

- Fat bundles: `Contents/FreeBSD/Foo` is either a single ELF, or a tiny stub
  that `exec`s `Contents/FreeBSD/<arch>/Foo`. ELF has no fat format, and this
  keeps one `.app` for both ISAs.
- The same `Info.plist` keys mean the same things in a Mach-O bundle under
  the personality. `lsd` indexes both, so the Dock, Finder and "Open With"
  see one world.
- `.framework` bundles: `Versions/A/{Foo.so, Resources, Headers?}` with
  `Current` symlinks, as on the Mac. Swift modules ship their
  `.swiftmodule` / `.swiftinterface` inside, so that `swift build` can find
  them through a `-F`-like search path.

## 6. Privileged helpers

ADE's pattern, unchanged: an unprivileged UI sends a **typed plan**
(`settingswire`) to a root helper that checks the caller (`LOCAL_PEERCRED`,
`wheel` membership) on every connection and writes whole files (`rc.conf.d/`,
`/etc/…`) atomically. The padlock in System Preferences, which is
`AuthorizationServices`' role, asks for the password once per unlock through
PAM.
