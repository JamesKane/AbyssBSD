# Phase 4, S7.Q: Qt global menus

Qt 5/6 applications' menu bars appear in Otorongo's menu bar, as GTK's do
(S6). Branch `worktree-agent-a1f4bfec15336f983`, on top of
`phase4/s7-portals-notifications-qt` (the `BusService` seam). Not merged, not
pushed. PHASE4.md is untouched; this file is the notes.

## What is built

The path, end to end:

```
Qt app (KDE platform integration)
  ├─ org_kde_kwin_appmenu.set_address(":1.N", "/MenuBar/1")  → WindowServer
  │     → ForeignMenuWire set {kind: dbusmenu, window, pid, unique-name, menubar}
  │     → dbus-bridge; the surface's menu address = menus.<app>_w<win>.<pid>
  └─ com.canonical.dbusmenu on the app's connection to dbus-bridge
        ← GetLayout / AboutToShow / signals ─ DbusMenuWindow ─ MenuWire service ─ the bar
        → Event(id, "clicked") on activation
```

- **`Protocols/org-kde-appmenu.xml`** (BSD-2-Clause): our own description of
  `org_kde_kwin_appmenu_manager` (`create(new_id, wl_surface)`) and
  `org_kde_kwin_appmenu` (`set_address(string, string)`, `release`), both v1.
  Written from the facts (names, order, argument types) read from the
  `wl_interface` tables in the installed `libQt6WaylandClient`; no KDE text.
  Generated code by `tools/gen-protocols.sh`.
- **WindowServer** (`CWlroots/kde_appmenu.c`, `WindowServerCore/KdeAppMenu.swift`):
  per surface, validates the two strings (printable ASCII, at most 255
  bytes, a path starting with `/`) and sends the bridge `set` with
  `kind: dbusmenu`, `clear` exactly once per `set` when the object, the
  surface, the toplevel or the client goes, and gives the window the bridge's
  address as its menu address. Address priority: `otorongo_menu_manager_v1`'s
  own, then GTK's, then Qt's. A second appmenu object for a surface replaces
  the first (the old one is inert). **The global is offered only while a
  menu bar runs** (`tw_kde_appmenu_set_offered`, driven from the same
  `menuBarChanged` as gtk_shell1's capability). This interface has no
  capabilities event, so the global itself comes and goes; Qt reads the
  registry once, at start.
- **`ForeignMenuWire`**: `Properties.kind` (`.gtk` default, `.dbusmenu`).
  Only a non-GTK kind is put on the wire, so GTK's messages are byte-for-byte
  what they were and a `set` with no `kind` is GTK's. An unknown or non-UTF-8
  `kind` refuses the whole `set`.
- **`AppMenuRegistrar`** (`com.canonical.AppMenu.Registrar`, a `BusService`
  registered in `dbus-bridge/main.swift`): `RegisterWindow(u, o)`,
  `UnregisterWindow(u)`, `GetMenuForWindow(u)`, Peer and Introspectable.
  Registrations are kept per connection (64 each, 1024 in all), end with the
  connection, and are answered to that connection alone.
- **`DbusMenu`** (pure) and **`DbusMenuWindow`** (a `ForeignWindowMenus`, as
  `WindowMenus` now is too; `DBusBridge` holds either, by `kind`):
  - `GetLayout(0, -1, [only the properties used])`, parsed with a depth limit
    (8 levels), a node limit (2000), at most 512 children a node, labels cut
    at 256 bytes; a reply of the wrong shape is refused whole, one over the
    limits is cut. `ItemsPropertiesUpdated` is applied in place;
    `LayoutUpdated` reads the layout again (one read in flight, one queued).
  - Properties: `label` (`_` mnemonics stripped, `__` → `_`), `enabled`,
    `visible`, `type=separator`, `toggle-type`/`toggle-state` (checkmark and
    radio, -1 is mixed), `shortcut` (`aas`, and a list of one-field structs
    too; first chord only), `children-display=submenu`.
  - **Lazy submenus**: a submenu that says it has children and shows none is
    asked `AboutToShow`, then the layout is read again once the answers are
    in. The re-read is compared with the copy and told to nobody if the
    same, and the asks are budgeted (`maxAboutToShow` 128 a start, 32 more
    each time the app itself says `LayoutUpdated`), so the echo ADE chased
    can't loop. When the bar opens a menu, `AboutToShow` goes for that top
    level (Qt refreshes enabled flags then).
  - Nothing waits: the bar reads a copy; `Event(id, "clicked", 0, 0)` is
    sent without waiting; a call not answered in 2 s leaves the window's
    menus empty until the app speaks again, as for GTK.
  - **Verbs are the menu path** (`settings.science-mode`), not the id; the id
    is looked up from the current copy at activation. Duplicates are `-2`.
    Components are cut at 24 bytes.
  - A window is served only from the connection of the process the
    WindowServer names (the bridge's existing check).

## Verified

**For real (Linux, this box), by `tools/smoke/session.sh`:** stock `kcalc`
26.08.3 (Qt 6.11.2, plasma-integration 6.8.3, `QT_QPA_PLATFORM=wayland`,
`QT_QPA_PLATFORMTHEME=kde`) against the real WindowServer, bootstrapd,
SystemUIServer and `dbus-bridge`:

- the bar shows `kcalc | File | Edit | Settings | Help`;
- `otomenu describe` of the bridge's MenuWire service lists kcalc's real
  menus with its real shortcuts (`⌃Q`, `⌃Z`, `⌃⇧Z`, `⌃⌥,`...), disabled
  items disabled by kcalc, Simple Mode checked;
- `otomenu run … settings.science-mode` switches kcalc to Science Mode, and
  the service then describes Science Mode as checked and Simple Mode not;
- a pointer click on the bar, Edit then its first item, is `chose Undo`;
- **with the Registrar not owned, kcalc exports nothing** (tried by
  taking out the registration: no menus in the bar). So the Registrar is what
  makes Qt export, as ADE found.
- the whole smoke passes (`session smoke: ok`), `qt menus: ok`.

The smoke prints `qt menus: ok|skipped|failed`. Skipped when there is no
`kcalc`, or kcalc dies at once for want of a Qt platform plugin; failed
otherwise. `OTO_SMOKE_REQUIRE_QT=1` makes skipped a failure. **FreeBSD is
left skipped-allowed**: I could not establish whether the jail has `kcalc`
and KDE's platform plugin, and was told not to use the jail.

**Against fakes only** (unit tests, each well under 1 s): everything that
needs a hostile or odd peer. `FakeQt` (Tests/DBusBridgeTests) speaks real
D-Bus bytes as `QDBusMenuBar` exports them. 33 new tests in services, 2 in
OtoIPC (`kind`), 7 in WindowServerCore (real Wayland clients: the global
follows the bar, address and clear, replacement, gtk-over-qt priority,
hostile strings). Hostile input covered: malformed, wrong-typed and
over-deep/over-wide layouts, labels of control bytes, a model that renumbers
forever, signals for other objects, a silent or late app, another process's
connection, a registrar flooded and mis-called.

## Found

1. kcalc through plasma-integration **never calls `RegisterWindow`**: no
   registration reached the Registrar. It only needs the name to exist. The
   address comes by `org_kde_kwin_appmenu`, by surface, which is exact.
2. Qt sends `_` mnemonics (not `&`) in dbusmenu labels, as the spec says.
3. kcalc's dbusmenu is eager (no lazy submenus in its menus), so the
   `AboutToShow` path is tested only against `FakeQt`.
4. A surface that says both GTK and Qt addresses sends the bridge two `set`s
   for one window number; the bridge keeps the last. Nothing real does this.

## Not built

- **Mapping a `RegisterWindow` to a window by the caller's process** (for
  Qt without KDE's integration, which says no surface). Plain Qt on Wayland
  gets the Registrar's yes but then has no way to tell us which window.
  Proposed design: the WindowServer would tell the bridge (`ForeignMenuWire`
  `window {window, pid}` / `clear`) which menu-less windows each process has;
  when a registration arrives from a connection whose process has exactly
  one, the bridge would act as for a `set`; with none or several, nothing,
  never a guess across processes. It needs a message the WindowServer sends
  for every toplevel and a way to give the window its address from the
  bridge's side; the registrations are already kept (`registrations(of:)`)
  for it. Without it, a Qt app lacking KDE's platform plugin shows no global
  menu and, having been told one exists, **shows no menu bar of its own**:
  the same risk as GTK's. Not tested live (no such Qt app here: every Qt
  app on this box loads plasma-integration with the theme set).
- Qt 5 was not run (no Qt 5 app installed); the interfaces are the same.
- `GetGroupProperties` (not needed: `GetLayout` carries the properties).
- Icons, `icon-name`/`icon-data` and `disposition`.
- Key equivalents are shown, not intercepted: ⌃ shortcuts reach the app.
- FreeBSD: nothing run (see above). The new code has no Linux-only API; the
  C is plain libwayland; the Swift is in the strict-memory-safety modules.

## Decisions for the owner (Proposed, built as written)

1. **Control stays Control** in Qt shortcuts (`⌃Q`), as ADE ruled: the app
   listens for Ctrl; ⌘ would show a key that does nothing. GTK's `<Primary>`
   is ⌘ because GTK's own word for it is the platform's.
2. **The KDE manager global exists only while a menu bar runs** (unlike
   gtk_shell1, which is always there with capability 0): the interface has
   nothing else to say "no".
3. **`GetMenuForWindow` answers only the caller's own windows**: window ids
   aren't unique across processes.
4. **Address priority** for one surface: `otorongo_menu_manager_v1`, then
   GTK, then Qt.
5. **Qt name `kcalc`-style app names** come from the surface's app id's last
   component (`org.kde.kcalc` → `kcalc`), as for GTK.
6. **`OTO_SMOKE_REQUIRE_QT`** exists, FreeBSD not required until someone has
   established Qt there.
7. Whether to build the by-process mapping above, which touches the
   WindowServer's per-toplevel traffic.

## Later: Qt without KDE's integration (PHASE6 S6b)

Under XWayland (opt-in) a Qt app on the xcb platform registers its X11 window id; the WindowServer's `x11` message and a
pid-checked pairing in the bridge serve it ([PHASE6.md S6b](PHASE6.md)). A Qt app on the Wayland platform without KDE's
integration still names no surface and has no menus in the bar.
