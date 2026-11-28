# Otorongo: architecture

- Status: Draft
- Date: 2026-11-27
- Read first: [VISION.md](VISION.md) and [PERSONALITY-BRIDGE.md](PERSONALITY-BRIDGE.md).

## 1. The picture

```
 ┌───────────────────────────── a user session ─────────────────────────────┐
 │                                                                           │
 │  Otorongo apps (ELF, Swift)            Foreign apps (ELF, GTK/Qt/SDL)     │
 │  Finder · Dock · SystemUIServer ·      Firefox · GIMP · LibreOffice ·     │
 │  TextEdit · Terminal · Preview ·       Inkscape · mpv · ...               │
 │  System Preferences · 3rd-party .app        │            │                │
 │        │                                    │      D-Bus (menus, portal)  │
 │  ┌─────▼───────────── frameworks ───────┐   │            │                │
 │  │ AppKit  (views, responders, controls,│   │     ┌──────▼──────────┐     │
 │  │          windows, menus, documents)  │   │     │ dbus-bridge      │    │
 │  │ Appearance (theme data → Aqua)       │   │     │ (a bridge, not   │    │
 │  │ TextSystem (layout, editing)         │   │     │  a bus)          │    │
 │  │ CoreGraphics (Quartz 2D API)         │   │     └──────┬──────────┘     │
 │  │ Core services (run loop, plist,      │   │            │                │
 │  │   defaults, bundles, IPC client)     │   │            │                │
 │  │ WaylandClient (internal)             │   │            │                │
 │  └──┬─────────────────────────┬─────────┘   │            │                │
 │     │ Wayland                 │ service IPC │            │ service IPC    │
 │  ┌──▼───────────────────────┐ │  ┌──────────▼────────────▼─────────────┐  │
 │  │ WindowServer             │ │  │ services: bootstrapd · pbs ·        │  │
 │  │ (wlroots, Swift)         │◄┼──┤ notifyd · lsd · menu routing ·      │  │
 │  │ composition, Aqua frames │ │  │ portal                              │  │
 │  │ for foreign windows,     │ └─►│                                     │  │
 │  │ input, outputs, shadows  │    └─────────────────────────────────────┘  │
 │  └──┬───────────────────────┘                                             │
 │     │ loginwindow supervises everything above (session leader)            │
 └─────┼─────────────────────────────────────────────────────────────────────┘
       │ DRM/KMS · libinput · seatd · devd · sound(4) · mixer(3) · PAM
 ┌─────▼──────────── FreeBSD 15.x  (or AbyssBSD-Rust, same ABI) ─────────────┐
 └───────────────────────────────────────────────────────────────────────────┘
```

Four kinds of thing are drawn here: **frameworks** (libraries in the app's
process), **services** (per-session daemons reached by name), the
**WindowServer** (the compositor), and **apps**, which include the shell. The
main structural break from ADE is that the toolkit is a real library and
every app, including Finder and the Dock, is an ordinary client of it.

## 2. Process model

| Process | Role | Jaguar analogue | Design |
|---|---|---|---|
| `loginwindow` | PAM greeter on its own VT; then session leader. Starts and restarts session processes, owns Log Out / Restart / Shut Down and Force Quit. | `loginwindow` | [WINDOWSERVER-AND-SHELL §7](design/WINDOWSERVER-AND-SHELL.md) |
| `WindowServer` | Wayland compositor: outputs, input, composition, server-side Aqua frames for foreign windows, shadows, window layering, privileged shell protocols | WindowServer (Quartz Compositor) | [WINDOWSERVER-AND-SHELL §2–6](design/WINDOWSERVER-AND-SHELL.md) |
| `bootstrapd` | Per-session name registry: a name goes in, a connection comes out | `mach_init` bootstrap server | [SERVICES-IPC-BUNDLES §2](design/SERVICES-IPC-BUNDLES.md) |
| `pbs` | Pasteboard server: general, find, font, ruler and drag pasteboards; lazy promises; bridges Wayland data-device for foreign apps | `pbs` | [SERVICES-IPC-BUNDLES §4](design/SERVICES-IPC-BUNDLES.md) |
| `notifyd` | Distributed notifications (`NSDistributedNotificationCenter`) | `notifyd` / distnoted | [SERVICES-IPC-BUNDLES §4](design/SERVICES-IPC-BUNDLES.md) |
| `lsd` | Launch Services: indexes `.app` bundles (native and synthesized), document types, URL schemes; answers "open this" | Launch Services (`coreservicesd`) | [SERVICES-IPC-BUNDLES §4–5](design/SERVICES-IPC-BUNDLES.md) |
| `dbus-bridge` | Answers *only* for Otorongo services over D-Bus: GTK/Qt menus → menu service, freedesktop portals (file chooser, settings), notifications | none | [FOREIGN-APPS §3](design/FOREIGN-APPS.md) |
| `SystemUIServer` | Right side of the menu bar: menu extras (clock, volume, battery, network, displays), plus the menu bar itself | SystemUIServer | [WINDOWSERVER-AND-SHELL §7](design/WINDOWSERVER-AND-SHELL.md) |
| `Dock` | The Dock, minimised windows, application switching (⌘-Tab) | Dock | same |
| `Finder` | Desktop icons and wallpaper, file browsing, Get Info, Trash, volume mounts | Finder | same |
| privileged helpers | `settings-helper` (rc.conf, users, network), `mount-helper` | `AuthorizationServices` helpers | [SERVICES-IPC-BUNDLES §6](design/SERVICES-IPC-BUNDLES.md) |

Names are working names. They are descriptive on purpose, so a Mac developer
can guess what each one does. Whether the shipped names can reuse Apple's
role names (Finder, Dock, Aqua) is an open trademark question
([ROADMAP §5](ROADMAP.md)).

## 3. Framework stack

Bottom to top. Each layer may import only layers below it. Details are in
[design/FRAMEWORKS.md](design/FRAMEWORKS.md).

| Layer | Module(s) | Public? | Notes |
|---|---|---|---|
| 0. Platform | `OtoPlatform` (C shims: kqueue, pdfork, SCM_RIGHTS, sysctl, `sun_path`) | internal | Small C, everything else Swift. Byte-oriented parsing. |
| 1. Core services | `CoreFoundation`-shaped: `RunLoop` sources (fd, timer, signal), property lists (XML and binary), user defaults domains, bundles, the IPC client | public (Swift spellings of `NSRunLoop`, `NSUserDefaults`, `NSBundle`, `NSPropertyListSerialization`, `NSNotificationCenter`) | Uses the toolchain's Foundation where it already provides the class, and fills gaps where it does not. |
| 2. Graphics | `CoreGraphics` | public | Quartz 2D API (`CGContext`, `CGPath`, `CGColorSpace`, `CGImage`, transforms, clipping, graphics state). Backed by cairo + pixman in v1. Geometry types come from Foundation. |
| 3. Text | `TextSystem` engine; public face is AppKit's text classes | engine internal | HarfBuzz + FreeType + fontconfig. Attributed strings, line breaking, bidi, font fallback. A `CoreText` face comes later, for the personality. |
| 4. Appearance | `Appearance` | internal (AppKit uses it) | Theme tokens + draw-list interpreter (ADE's `aquadraw`, retargeted to `CoreGraphics`). Paints control *parts*, not controls. |
| 5. Window-server client | `WaylandClient` | internal | ADE's `surface`, adapted: registry, xdg-shell, shm and dma-buf buffers, input, data-device, Otorongo protocols when present. |
| 6. AppKit | `AppKit` | public | `NSApplication`, `NSWindow`, `NSView`, `NSResponder`, `NSEvent`, `NSMenu`, the controls and cells, `NSScrollView`, `NSTableView`/`NSOutlineView`/`NSBrowser`, the text views, `NSDocument`, `NSUndoManager`, panels, sheets, drawers, the Services menu, pasteboard, drag and drop. |

Above that are the apps. They import `AppKit` (and maybe `CoreGraphics`) and
nothing internal.

## 4. Communication paths

| From → to | Transport | Format |
|---|---|---|
| Any client ↔ WindowServer | Wayland | Standard protocols, plus optional `otorongo-*` extensions ([WINDOWSERVER-AND-SHELL §4](design/WINDOWSERVER-AND-SHELL.md)) |
| Shell ↔ WindowServer (privileged) | Wayland on a second, mode-0600 socket, handed out by `loginwindow` | `otorongo-shell-v1` |
| App ↔ service | Unix `SOCK_SEQPACKET`, connection obtained from `bootstrapd` | Port-shaped messages: CurrentIPC framing, typed fields, descriptors via `SCM_RIGHTS`, large payloads as sealed shm ([SERVICES-IPC-BUNDLES §3](design/SERVICES-IPC-BUNDLES.md)) |
| Menu bar ↔ app's menus | via the above, address learned from the WindowServer on focus change | MenuWire (ADE's vocabulary protocol) |
| Foreign app ↔ Otorongo | D-Bus wire to `dbus-bridge`, Wayland to WindowServer | `org.gtk.Menus`, `com.canonical.dbusmenu`, `org.freedesktop.portal.*` |
| Persistent state | files | `~/Library/Preferences/<domain>.plist` (XML or binary plist), atomic rename, kqueue watch |

No path in this table is a bus. `bootstrapd` hands out connections and then
steps aside; it never routes messages ([ADR-0005](adr/0005-no-bus-ports-shaped-ipc.md)).

## 5. Filesystem layout

Mac-shaped where users and developers see it, and FreeBSD-shaped where the
system manages it (`hier(7)`, ports).

| Path | Contents |
|---|---|
| `/usr/local/Otorongo/System/Library/Frameworks/*.framework` | Framework bundles: `.so` + `Resources/` + `Info.plist` (search path also includes `/usr/local/lib`) |
| `/usr/local/Otorongo/System/Library/CoreServices/` | `Finder.app`, `Dock.app`, `SystemUIServer.app`, `loginwindow.app`, services |
| `/usr/local/Otorongo/Applications/` | Bundled apps (TextEdit, Terminal, Preview, System Preferences, …) |
| `/Applications` | Third-party `.app` bundles, plus `.app`s synthesized from `.desktop` files. Created by the package, owned by root, admin-writable. |
| `~/Applications`, `~/Library/{Preferences,Application Support,Caches,Fonts}` | Per-user, as on the Mac |
| `~/Desktop`, `~/Documents`, `~/Downloads`, … | Created at first login (XDG user dirs point at the same places) |
| `$XDG_RUNTIME_DIR/otorongo/` | Sockets: `bootstrap`, the WindowServer's Wayland sockets |

The Finder shows a Mac-like root ("Macintosh HD"-style volume view, with
`Applications`, `Library`, `Users`) as a *presentation* over the real tree
(`/home` appears as Users). Nothing is moved or bind-mounted
([WINDOWSERVER-AND-SHELL §7.3](design/WINDOWSERVER-AND-SHELL.md)).

## 6. Build and repository shape

- One SwiftPM package at first (`Package.swift` at the root), with
  `--build-system native` pinned (Swift Build does not recognise the FreeBSD
  ports toolchain layout).
- `Sources/` per module; `Apps/` per app; `Services/` per daemon;
  `Protocols/` (XML); `Themes/`; `Fonts/`; `Tests/` (XCTest. Swift-testing
  macros are missing from the FreeBSD toolchain).
- Golden-image tests for every Aqua control and window state, and
  pixel-diffed on both Linux and FreeBSD, following ADE.
- Development host: Linux or FreeBSD. A change is green only when it is
  green on both, and on a FreeBSD VM for anything touching devd, PAM, DRM or
  jails.
- Packaging: a ports overlay (`ports/x11-wm/otorongo`, …). The package
  synthesizes `.app` bundles for `.desktop` files in a post-install hook.

## 7. Cross-cutting rules

1. **Bytes, not Characters, for wire and file formats.** ADE's Swift bugs
   (CRLF read as one line, `hasPrefix` by Character) came from parsing
   byte formats as `String`.
2. **No allocation on the frame path** in the WindowServer; an allocation
   counter test with a positive control enforces it.
3. **Listener lifetimes**: every Wayland listener struct outlives its
   proxy, and every event at the bound version has a handler (ADE HANDOFF
   §2.2/§2.3).
4. **Feature probing**: every protocol, DRM capability and version is
   probed, and capped against one table.
5. **No silent stubs**: an unimplemented API logs once with its caller and
   fails in the documented way.
6. **One fork/exec path** (`Spawn`), async-signal-safe.
7. **Untrusted parsers** (images, fonts in documents, plists from the
   network) run where a crash cannot take the session down. Capsicum, where
   practical.

## 8. Decisions recorded

See [adr/](adr/README.md). The architecture rests on:

- 0001: Swift, amd64 + aarch64 only.
- 0002: BSD-2-Clause, with clean provenance.
- 0003: the framework API is class-based and selector-shaped, ready for ObjC.
- 0004: standard Wayland protocols first; Otorongo protocols are optional.
- 0005: no bus; port-shaped IPC through a bootstrap registry.
- 0006: real `.app` bundles with `Info.plist`, and plist preferences.
