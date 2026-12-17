# Otorongo: architecture

- Status: Draft. Layers 0–4 and their packages exist (Phase 1); the rest is design.
- Date: 2026-11-27, updated 2026-11-28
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
| `pbs` | Pasteboard server: general (find, font and ruler to come; drag stays in its application); lazy promises; reaches foreign apps' copies through `ext-data-control` | `pbs` | [SERVICES-IPC-BUNDLES §4](design/SERVICES-IPC-BUNDLES.md) |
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
| 3. Text | `OtoText` engine and `OtoTextModel` editing model; public face is AppKit's text classes | engine internal | HarfBuzz + FreeType + fontconfig, with font fallback (built). Attributed strings and line breaking were built in Phase 5, bidi (UAX #9) in Phase 6. A `CoreText` face comes later, for the personality. |
| 4. Appearance | `Appearance` | internal (AppKit and the WindowServer use it) | Theme tokens and draw lists (ADE's language, a new runner over `CoreGraphics`), verified against the 10.2 references. Paints control *parts*, not controls. |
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

## 6. Packages, build and repository shape

Otorongo is **several SwiftPM packages, not one**
([ADR-0007](adr/0007-multiple-packages.md)). The kits (the Mac OS X
libraries) are packages of their own, so that:

- third-party apps depend only on the kits they use;
- FreeBSD ports ship each kit as its own package;
- the personality can rebuild exactly the kits as Mach-O, without the shell.

### 6.1 The packages

| Package | Products (modules) | Depends on | Kind |
|---|---|---|---|
| `otorongo-platform` | `OtoPlatform` (C shims, `Spawn`, kqueue/fd helpers) | none | internal library |
| `otorongo-ipc` | `OtoIPC` (port-shaped framing, `ServiceConnection`, IDL + generated clients for `bootstrapd`, `pbs`, `notifyd`, `lsd`, menus) | platform | library used by kits and services |
| `otorongo-coregraphics` | **`CoreGraphics`** | platform | **kit** |
| `otorongo-text` | `OtoText` (shaping/layout engine); later **`CoreText`** | CoreGraphics | **kit** (engine internal) |
| `otorongo-appearance` | `Appearance` (draw-list interpreter, compiled Aqua parts) + `aqua-theme` resources | CoreGraphics, text | library used by AppKit *and* the WindowServer |
| `otorongo-appkit` | **`AppKit`** (+ internal `WaylandClient`, `OtoRuntime` for `Selector` and action tables, the `@Responder` macro) | all of the above, swift-syntax (macros only) | **kit** |
| `otorongo-quartzcore` | **`QuartzCore`** (display link; later layers) | appkit's `WaylandClient` seam | **kit**, later |
| `otorongo-windowserver` | `WindowServer` executable | platform, ipc, appearance, wlroots | system |
| `otorongo-services` | `bootstrapd`, `pbs`, `notifyd`, `lsd`, `dbus-bridge`, `settings-helper` | platform, ipc | system |
| `otorongo-shell` | `loginwindow`, `SystemUIServer`, `Dock`, `Finder`, System Preferences + panes, menu extras | the kits | system apps |
| `otorongo-apps` | TextEdit, Terminal, Preview, Calculator, Activity Monitor, … | the kits | bundled apps |
| `otorongo-samples` | sample apps for the two-SDK test, built against public `AppKit` only | appkit | samples |
| `otorongo-integration` | tests only: apps under a headless WindowServer, run as a process | appkit (links); windowserver (runs its built binaries) | tests |
| `otorongo-devtools` | `otorongo-refcheck` and `svg2dl` (built in Phase 1); later `otorongo-bundle` (SwiftPM plugin + CLI), `defaults`, `open` | coregraphics, text, appearance | tools |

Rules:

- **Kits depend only downward**: platform → ipc → CoreGraphics → text →
  appearance → AppKit. A kit never imports the WindowServer, services,
  shell or apps, so the personality can take the kits alone.
- **The WindowServer does not depend on AppKit.** It shares only
  `Appearance` (for the foreign-window frames) and `OtoIPC`.
- Internal modules (`OtoPlatform`, `OtoIPC`, `OtoText`, `Appearance`,
  `WaylandClient`) are public *products* so that sibling packages can use
  them, but they are marked SPI (`@_spi(Otorongo)`) and documented as not
  for apps.
- Each kit is built with **library evolution** (`-enable-library-evolution`,
  shipping `.swiftinterface`), so that an app built against kit version N
  keeps running when the kit is updated. Whether this works for these kits on
  FreeBSD is checked in Phase 1, when the first kit exists.
- Kits install as `.framework` bundles (ARCHITECTURE §5) with
  `Modules/*.swiftinterface`, and `otorongo-bundle` points `swift build` at
  them for third-party apps that aren't built from source.

### 6.2 One repository for now

All packages live in this one repo, under `Packages/<name>/`, each with its
own `Package.swift`, and they refer to one another by **path**
dependencies. That keeps cross-kit changes atomic while APIs are young.
`Packages/` has no root `Package.swift`; a top-level script
(`tools/dev build|test [package…]`) builds them in dependency order.
When a kit's API settles, it can move to its own repo by switching
its dependents from `path:` to `url:` + version, with no source changes.

### 6.3 Build, test, ship

- Toolchain: Swift 6.4 (`swift6` package; it installs under
  `/usr/local/swift6/usr/local/bin`). Swift Build works on FreeBSD
  6.4, so the default build system is fine ([spike A](spikes/A-foundation.md)).
  Resources are found through `Bundle`, never relative to `.build/`.
- Tests: swift-testing for new tests, and XCTest for imported ADE tests.
  Both work on FreeBSD 6.4 ([spike B](spikes/B-macros.md)).
- Golden-image tests are frozen only after the reference check passes
  ([REFERENCE-SCREENS.md](REFERENCE-SCREENS.md)).
- Development host: Linux or FreeBSD. A change is green only when it is
  green on both, and on a FreeBSD VM or jail for anything touching devd,
  PAM, DRM or jails.
- Packaging: a ports overlay (`ports/`) of a runtime and devel pair built
  from one source tree: `x11/otorongo` (the desktop, its apps and runtime),
  `devel/otorongo-devel` (the SDK and `otorongo-bundle`) and
  `x11/otorongo-foreign` (Firefox policy, GTK and Qt themes). Not one port per
  package: SwiftPM path dependencies compile their dependencies from source
  ([PHASE7](PHASE7.md) P7.0b). The services package synthesizes `.app` bundles for
  `.desktop` files in a post-install hook.
- Documentation for the people who use and build on it: [USER-GUIDE](USER-GUIDE.md) (the desktop),
  [COMING-FROM-COCOA](COMING-FROM-COCOA.md) (writing an app), [API-COVERAGE](API-COVERAGE.md) (generated by
  `tools/docs/api-coverage.py`) and the manual pages in [man/](man/README.md).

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
- 0007: several packages; the kits are separate, ABI-stable packages.
