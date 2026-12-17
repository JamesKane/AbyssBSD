# Design: foreign applications

- Status: Draft. Two decisions (§4, §3.3) are open.
- Date: 2026-11-27

"Foreign" means anything not built on Otorongo's AppKit: GTK, Qt, SDL, Electron
and terminal apps from FreeBSD ports. The vision puts compatibility with them
ahead of purity (VISION §3.2). The goal is that each one *looks* like it
belongs, *behaves* like a Jaguar window, and puts its menus in the bar where
its toolkit allows it.

## 1. Windows

- Foreign toplevels that negotiate server-side decorations via
  `xdg_decoration` get **Aqua frames drawn by the WindowServer**: title bar,
  traffic lights, proxy icon if the title is a path, and the resize corner.
  ADE did this for every foreign app.
- Clients that insist on client-side decorations (GTK4 apps with header
  bars, libadwaita) keep their own frames. We do not fight them. Instead the
  GTK theme (§5) makes their frame Aqua-like.
- App grouping, Hide, ⌘-Tab, Dock icons and minimise work the same as for
  native apps. The Dock icon comes from the synthesized `.app` (§6).

## 2. Global menu bar

| Toolkit | Mechanism | State in ADE | Otorongo |
|---|---|---|---|
| GTK 3/4 (`GMenuModel`) | `gtk_shell1.set_dbus_properties` gives bus name + menu paths; `dbus-bridge` reads `org.gtk.Menus` / `org.gtk.Actions` and serves MenuWire | Shipped; Swift at `e329b0c2^:desktop/de/dbusmenus` | Resurrect |
| Qt 5/6 | `com.canonical.dbusmenu` (+ the KDE appmenu Wayland protocol `org_kde_kwin_appmenu` for the address) | Built in P10.7, **removed** 2026-09-30 ("one foreign toolkit: GTK"); Swift at `894c55a9^` | **Open decision §3.3**, recommended: restore |
| Firefox / Thunderbird | GTK path; needs a pref / env for the global-menu export | Shipped in ADE | Same. Firefox also draws its own tab-strip title bar unless `browser.tabs.inTitlebar` is 0; Otorongo ships that as a Firefox policy so it gets an Aqua frame (PHASE2 P2.0c) |
| Electron, SDL, others | none | none | In-window menus stay in the window; the bar shows the synthesized app menu only |

Rules learned in ADE (PHASE10 §4–6):

- Advertise the global-menu capability **only while a menu bar is
  running**, otherwise GTK hides its in-window menus and the user loses them
  completely.
- GTK does not export key equivalents set with `set_accels_for_action`, so
  the bridge reads them from `org.gtk.Actions` where it can. The rest show
  without shortcuts; their keys still work in the app.
- `win.*` actions resolve only through the window's own object path.
- Do not derive a bus name from `app_id`, because GTK 3 sets `app_id` from the
  program name.

## 3. `dbus-bridge`: a bridge, never a bus

Kept from ADE's decision (PRODUCT §5.6) and its hand-written wire code. There
is no `dbus-daemon` and no libdbus.

- Foreign apps find a session "bus" address (`DBUS_SESSION_BUS_ADDRESS`)
  that is actually `dbus-bridge`. It answers *only* for names Otorongo
  implements:
  - `org.freedesktop.portal.Desktop`: FileChooser (shows Otorongo's open/save
    panel and returns a document via the portal mechanism), Settings (colour
    scheme, accent, fonts derived from the theme), OpenURI (→ `lsd`), and
    Screenshot (→ `otorongo-capture-v1` with a user prompt);
  - `org.freedesktop.Notifications`: rendered as a Jaguar-style floating
    panel, since Jaguar had no notification centre;
  - the menu bridging in §2;
  - `org.freedesktop.FileManager1` (→ Finder "reveal").
- Apps never reach each other through it, nothing is started by name, and
  there are no monitors. Single-instance apps that rely on the bus fall back
  to their own mechanism. This is an accepted cost, measured per app.
- Known casualties to track: MPRIS (media keys) and AT-SPI (accessibility).
  Each gets its own narrow bridge when needed, never a general bus.

### 3.3 Decision: restore Qt global menus? (open)

ADE dropped Qt to keep one foreign toolkit. Otorongo's stated goal is
compatibility with existing FreeBSD desktop applications, and much of that
software is Qt (KDE apps, VLC, qBittorrent, Krita, FreeCAD). **Recommendation:
restore**, from `894c55a9^`, with the reader bugs fixed (SALVAGE §3). The cost
is one more D-Bus interface and the KDE appmenu protocol in the WindowServer.

## 4. Decision: XWayland? (accepted: opt-in; built, PHASE6 S6b)

ADE decided **no** (PRODUCT §5.2, PHASE9 §6.3) and asserted it in tests.
AbyssBSD-Rust's Scoria runs X11 through `xwayland-satellite`.

Arguments for allowing it in Otorongo:

- Jaguar users ran X11 apps too: Apple shipped X11.app as a 10.2 beta in
  January 2003.
- The ports tree still has X11-only applications that people use (old Motif
  tools, some scientific software, Wine's X11 driver, xterm).

Arguments against:

- X11 has no isolation; any X client can read others' input.
- X11 has no global menus and needs a second decoration path.

**Recommendation: allow, opt-in and on demand.** Use rootless XWayland,
started the first time an X client connects. X windows are confined to the
WindowServer's X11 security model (all X clients share one trust domain,
separate from Wayland clients). They get Aqua SSD and Dock icons from their
`.desktop`. This is presented as "X11" in the Applications/Utilities folder,
the same way Apple presented it.

## 5. Making foreign apps look Aqua

- **GTK 3/4 theme** generated from the same theme tokens as
  `Appearance` (gel buttons approximated in CSS, pinstripe backgrounds,
  Aqua selection colours). It is generated at build time and again when the
  theme or accent changes; GTK reads it via the portal's Settings.
- **Qt**: a QStyle plugin is the faithful route, but it is a Qt plugin
  (C++, LGPL Qt), so it lives in its own package. Fallback is Fusion with
  Aqua palette via `qt6ct`-style config.
- **Icons**: a freedesktop icon theme generated from Otorongo's icon draw
  lists, so foreign apps' toolbar icons are in style where the theme covers
  them.
- **Cursors**: an Xcursor theme of the 18 Jaguar cursors (ADE draws them as
  draw lists).
- **Fonts**: fontconfig defaults set to the Otorongo system font, so
  foreign apps match.

## 6. Bundles for foreign apps

Following ADE's `appgen`, but with a real `Info.plist` ([ADR-0006](../adr/0006-app-bundles-and-plists.md)):

- A package post-install hook turns each `.desktop` entry into
  `/Applications/<Name>.app/`:
  - `Contents/Info.plist` with `CFBundleIdentifier` from the desktop-file ID,
    `CFBundleExecutable`, `CFBundleDocumentTypes` from `MimeType=`,
    `CFBundleURLTypes` from `x-scheme-handler/*`, and
    `OTOSynthesizedFrom = /usr/local/share/applications/foo.desktop`;
  - `Contents/MacOS/<Name>`: a launcher script that `exec`s `Exec=`;
  - `Contents/Resources/<Name>.icns` (or PNGs) from the icon theme.
- `lsd` indexes synthesized and native bundles the same way. Removing the
  package removes the bundle.
- The Dock and Finder never show `.desktop` files directly.

## 7. What a foreign app does not get

- The Services menu, `NSDocument` semantics or AppKit undo.
- The Jaguar open/save panel *in-window*. A GTK app gets it only through
  the portal (`GTK_USE_PORTAL=1`, default in GTK 4).
- Pixel-perfect Aqua. Close is good enough. The test is "would a Jaguar user
  notice it is foreign?". It is answered by comparing the ten most-installed
  GUI ports against the gallery's third-party Aqua reference (`browser`,
  Internet Explorer 5.2) and the native app references
  ([REFERENCE-SCREENS §4.5](../REFERENCE-SCREENS.md)).
