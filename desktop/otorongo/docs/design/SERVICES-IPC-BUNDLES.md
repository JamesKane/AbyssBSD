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

- One per session, started first by `loginwindow`. Its socket is
  `$XDG_RUNTIME_DIR/otorongo/bootstrap` (mode 0600; mind the 104-byte
  `sun_path`).
- **Register**: a service started by `loginwindow` is given its registration
  as an inherited, pre-bound listening socket (launchd-style on-demand). A
  later registration must come from a process `loginwindow` started with
  that name in its plan; names cannot be claimed by just anyone.
- **Lookup**: `bootstrapd` connects to the service on the client's behalf and
  passes the client fd to the service along with the client's credentials.
  It holds no message traffic afterwards.
- **On demand**: services declared in a plist (`/usr/local/Otorongo/System/Library/LaunchAgents/*.plist`,
  `launchd.plist(5)`-shaped keys: `Label`, `ProgramArguments`, `MachServices`,
  `KeepAlive`) are started on first lookup.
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
  sealed shm fd.
- Each service declares its messages in a small IDL (a Swift DSL, or a
  plist), from which client and server stubs are generated. That is MIG's
  role in Jaguar. A later generator can emit a Mach-message variant for
  the personality.
- Parsers are byte-oriented, never `String`-based, and fuzzed.

## 4. The services

| Service | Name | Purpose | Notes |
|---|---|---|---|
| Pasteboard | `com.otorongo.pbs` | `NSPasteboard`: general, find, font, ruler, drag; type lists; **lazy promises** (the owner provides data on demand via a callback right) | Bridges to Wayland `wl_data_device` and `primary_selection` for foreign apps: the WindowServer talks to `pbs` on their behalf. |
| Distributed notifications | `com.otorongo.notifyd` | `NSDistributedNotificationCenter` and `notify(3)`-style tokens | Subscribers filter by name; posting is rate-limited per sender. |
| Launch Services | `com.otorongo.lsd` | Index of every `.app` (native and synthesized), `CFBundleDocumentTypes`, URL schemes, `NSServices`; "open this URL / file with the default app"; `open(1)` | Watches the application folders with kqueue. Bridges `xdg-open` and `mimeapps.list` so both worlds agree on defaults. |
| Menus | per-app vocabulary service, plus `com.otorongo.menubar` | MenuWire: describe, validate, activate, subscribe. Typed verbs, so menus are also the scripting surface (`otomenu` CLI) | ADE's MenuWire, unchanged in shape. Fix: a stalled subscriber must not block the service. |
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
    MacOS/Foo             ELF executable (or a launcher script, for synthesized bundles)
    Resources/            Foo.icns, *.lproj/, theme-able images, nibs (later)
    Frameworks/           private .framework bundles (rpath @executable_path/../Frameworks)
    PlugIns/              .menu extras, .prefPane, .service bundles
```

- Fat bundles: `Contents/MacOS/Foo` is either a single ELF, or a tiny stub
  that `exec`s `Contents/MacOS/<arch>/Foo`. ELF has no fat format, and this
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
