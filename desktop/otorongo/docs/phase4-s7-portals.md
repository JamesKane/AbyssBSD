# Phase 4, S7.P: the portals `dbus-bridge` answers

Notes for the owner; PHASE4.md is not edited by this stage. Code:
`Packages/otorongo-services/Sources/DBusBridgeCore/Portal*.swift`,
`FileManagerService.swift`; tests `Tests/DBusBridgeTests/PortalTests.swift`.

## Built

- **`org.freedesktop.portal.Desktop`** at `/org/freedesktop/portal/desktop`
  (`PortalService`, a `BusService`), with Peer, Introspectable and Properties
  answered, and only these interfaces:
  - `Settings` (version 2): `ReadAll` (`""` matches every namespace, a
    trailing `*` is a prefix, anything else is exact; at most 16 patterns of
    256 bytes), `ReadOne`, the deprecated `Read` (variant in variant),
    `SettingChanged` (sent to the connections that have read settings).
    Values (`PortalSettings.swift`, `AquaSettings`): `org.freedesktop.appearance`
    `color-scheme` 2 (light), `accent-color` `(ddd)` = the theme's
    `menuHighlight` `#3973c1`, `contrast` 0; `org.gnome.desktop.interface`
    `font-name` "Noto Sans 13", `monospace-font-name` "DejaVu Sans Mono 13",
    `color-scheme` "prefer-light". Not offered because the theme does not say:
    `gtk-theme`, cursor theme, document font.
  - `OpenURI` (version 4): `OpenURI`, `SchemeSupported`; `OpenFile` and
    `OpenDirectory` answer `NotSupported` (descriptors are closed by the bridge
    as they are read, so the fd can never arrive). The Request object
    (`/org/freedesktop/portal/desktop/request/<1_N>/<token>`, `Close`, and one
    `Response(u, a{sv})`) is as the spec has it; `handle_token` is checked
    (1 to 64 of `[A-Za-z0-9_]`), a duplicate is refused. Only `http`, `https`,
    `mailto` and `file:` URIs of an existing plain file (or folder) are
    opened; anything else is response 2. Response 0 means lsd started it.
- **`org.freedesktop.FileManager1`** (`FileManagerService`): `ShowFolders`,
  `ShowItems`, `ShowItemProperties`, which ask the Finder to open the paths.
- **`LaunchServicesBackend`** (`PortalBackend.swift`): the real effect, never
  blocking. A link: `lsd` "scheme" (new request, below) then "launch" with
  the URI; a document: "handler" then "launch" (as `open` does); folders and
  items: the running Finder's menu service `open` (`MenuClient.beginOpen`, as
  `open` does), or, with no Finder running, `lsd` starts the Finder bundle
  with the paths. Each step is one non-blocking request, collected by the
  bridge's poll loop, ended at 3 s; 16 steps at once at most; a closing
  connection cancels its steps and closes their sockets.
- **lsd "scheme" request** (`LaunchWire.Request.scheme`,
  `ApplicationIndex.application(handlingScheme:)`): which application says it
  handles `x-scheme-handler/<scheme>` (bundle before port entry). Additive.
- `Bridge.turn(wakeAt:)` and four lines in `dbus-bridge/main.swift` fold the
  backend's descriptors and deadline into the loop; `tools/smoke/session.sh`
  has its own `portals:` block.
- Limits (`PortalLimits`): 16 requests per connection, URI 4096 bytes,
  `parent_window`/startup id 256, 32 options each with key 64 and string
  value 4096, 32 URIs per FileManager1 call, 64 SettingChanged listeners.
  Everything is dropped with its connection (`closed`).

## Not built, on purpose

FileChooser and Screenshot (no open panel or capture UI exists; an application
that finds no such interface draws its own dialog; they are not advertised and
the introspection says so in a test), Inhibit, the Notification portal, Account,
Camera, Print and the rest. A future FileChooser belongs with `NSOpenPanel`.

## Verified

Real, on Linux: a real `gdbus`/`busctl` against the running bridge
(ReadOne/Read/ReadAll with globs, Properties.Get version, introspection, an
error for a missing setting); a real GDBus client (a 30-line C program using
`g_dbus_connection_signal_subscribe`, not committed) calling `OpenURI` against
the real bridge and the real `lsd` with a desktop entry that handles
`https`: the handle was the path it predicted, `Response` 0 arrived, and the
entry's program received the URI; the same for a `file:` URI of a text file
(entry for `text/plain`); `mailto` with no handler and `gopher:` gave response
2; `OpenFile` gave `NotSupported`. The smoke's `portals` block was run alone
against the bridge (`portals: ok`). `swift test` of otorongo-services: 192 tests
in 0.5 s, all green.

Against fakes only: the Finder (no Finder ran; `beginOpen` and the "no Finder"
`lsd` launch are tested with hooks), `SettingChanged` delivery (no theme
switch exists to cause one; tested through `settingChanged`), the whole
`session.sh` run (needs the shell and a compositor; only its new block ran),
and everything on FreeBSD.

## Found

- GDBus clients that call and exit (`gdbus call`) hang up before `Response`;
  the bridge's "dropped: Broken pipe" log line for those is harmless.
- `gdbus monitor` cannot see `Response`: it is sent to the caller only (the
  bridge is never a bus, ADR-0005).
- `stat(2)` of a `file:` URI is done in line. A path on a hung mount could
  stall the bridge; accepted (we only stat what an application names, one
  path per URI, at most 32), noted for the owner.
- `Bootstrap.lookUp` and `MenuClient.finderService()` talk to `bootstrapd`
  in line (bounded by its 2 s request timeout, normally microseconds). The
  bridge never waits on `lsd` or the Finder themselves.

## Decisions for the owner (Proposed, built as written)

1. The settings are a constant table (`AquaSettings`), not a dependency on the
   Appearance package, which would pull CoreGraphics and text into
   `dbus-bridge`; a test reads `Theme.plist` and fails if the accent or fonts
   drift. The accent is the theme's menu highlight blue; the font size 13 is
   taken as points.
2. `org.gnome.desktop.interface` `color-scheme` is offered (`prefer-light`) for
   GTK versions that read it from there.
3. The Finder is reached the way `open` reaches it (menu-wire `open`), not by
   `lsd` "launch", because a second Finder process would not reach the first.
   `lsd` starts it only when none runs.
4. `ShowItems` on a folder shows its parent (no selection): the Finder's open
   request opens a folder rather than selecting it. `ShowItemProperties` does
   the same as `ShowItems` (no Get Info window yet).
5. `OpenURI` of a folder `file:` URI shows it in the Finder; of a plain file
   opens it in its application; sockets and devices are refused.
6. A new `lsd` request, "scheme", so links find a browser by
   `x-scheme-handler/*`; no default-browser setting exists.
7. `OpenFile`/`OpenDirectory` are refused rather than half-working; GLib's
   portal path for `file:` URIs inside sandboxes will fall back or fail.
