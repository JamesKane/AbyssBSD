# Design: WindowServer and the shell

- Status: Draft
- Date: 2026-11-27
- Borrows from: ADE `undertow` (Swift at `e329b0c2^:desktop/de/undertow`), ADE `PRODUCT.md`, `PHASE6.md` (frame contract), `PHASE10.md` (menus), `HANDOFF.md`

## 1. Role

The WindowServer is Jaguar's Quartz Compositor rebuilt as a Wayland
compositor. It owns outputs, input, window layering and composition. It does
not own application drawing: Otorongo apps draw their own frames, and the
WindowServer draws Aqua frames only for foreign windows that ask for
server-side decorations. It is the only process that touches DRM and input
devices.

## 2. Foundation: wlroots, from Swift

- **wlroots 0.20** through a small C shim (`cwlroots`), as ADE did. ADE kept
  wlroots when it moved to Rust because about a dozen of its lessons are
  wlroots behaviour. Smithay would mean a second compositor design, and
  Smithay is Rust anyway.
- **Own scene, not `wlr_scene`.** A preallocated structure-of-arrays
  scene, single-threaded, with zero allocations per frame (ADE measured a
  15 µs worst-case frame this way). An allocation-counter test with a
  positive control guards it.
- **Renderer**: wlroots' GLES2 renderer first (proven on Adreno and amdgpu),
  and the Vulkan renderer when it is stable on the FreeBSD drivers. Probe;
  never assume.
- **Backends**: DRM (session via seatd/libseat), headless (tests, goldens)
  and nested Wayland (development).
- **Session pause**: a VT switch destroys every DRM output. Keep per-output
  state and rebind the `wlr_output` underneath (ADE HANDOFF §2.114).
- **Never trust signal data**: wlroots 0.20 emits some signals with NULL
  data. A listener's context is the object it was registered on.

## 3. Frame contract

These are kept from ADE, where they were enforced by benchmarks that gate the
build.

- **C1**: a complete frame every vblank on which anything changed; no torn or
  partial frames.
- **C2**: one misbehaving client cannot make the screen stutter. Its buffer is
  late, so it is drawn late, alone.
- **C5**: frame-time benchmarks gate the build like unit tests.
- **C6**: any shell response the user waits on (⌘-Tab, menu open, Dock
  magnification) shows within 2 frames. Animation (genie, sheet slide, Dock
  bounce) is interruptible and never holds up input.
- Present on damage only, and use a 1 Hz frame clock for minimised and
  occluded windows (xdg `suspended`).

## 4. Protocols

### 4.1 Standard (always offered)

These are what any client, including the macOS personality's processes, may
rely on:

- `xdg_shell` (v6), `xdg_decoration`, `xdg_activation`
- KDE's `org_kde_kwin_server_decoration` (through wlroots): GTK 3 and 4,
  and so Firefox, ask for server-side frames only through it ([PHASE2 §3](../PHASE2.md))
- `wp_presentation`, `wp_viewporter`, `wp_fractional_scale`, `wp_cursor_shape`
- `wp_linux_dmabuf_v1`, `wp_linux_drm_syncobj_v1` (when the kernel's
  timeline syncobj is present)
- `relative_pointer`, `pointer_constraints`, `pointer_gestures`, `tablet_v2`
- `text_input_v3`, `input_method_v2`
- `ext_idle_notify`, `ext_session_lock`, `security_context_v1`
- data device, `primary_selection`
- `gtk_shell1`, only so GTK will hand over its menu addresses (Phase 4, S6:
  from our own description of the interface, not GTK's LGPL file,
  [ADR-0002](../adr/0002-licence.md), amendments)

### 4.2 Shell-only (privileged socket)

`wlr_layer_shell`, `ext_foreign_toplevel_list` / `wlr_foreign_toplevel`,
`wlr_screencopy`, `wlr_output_management`, `ext_data_control` (for `pbs`; Phase 4,
[PHASE4](../PHASE4.md) P4.0c) and `otorongo-shell-v1` are offered
**only** on a second Wayland socket (mode 0600), which `loginwindow` hands to
the shell processes it starts (`wl_display_set_global_filter`, as ADE did).
An ordinary app cannot read the screen, list windows or draw over the menu
bar. `loginwindow` must not leak the privileged `WAYLAND_DISPLAY` to the
processes the shell launches (ADE HANDOFF §2.65).

### 4.3 Otorongo protocols (optional enhancements)

All are MIT-licensed XML in `Protocols/`, and every client must work without
them.

| Protocol | From ADE | What it adds |
|---|---|---|
| `otorongo-menu-v1` | `abyss-menu-v1` | `set_address(surface, service-name)`: an app tells the server where its menu vocabulary lives (a `bootstrapd` name). The server tells only the menu bar, in `otorongo-shell-v1.focused`, with the front application's address (its focused window's, else any of its windows'). An address binds to a surface of the connection that owns it (`foreign_surface` otherwise) and is checked as a service name (`bad_address`); `app_id` is never trusted. Built in Phase 3 (P3.7). |
| `otorongo-application-v1` | none | **Proposed** ([PHASE4 §11](../PHASE4.md), S2.7). Offered to every client, and acts only on the sender's own application: `hide`, `unhide(activate)`, and a `hidden` event on binding, after each request and after the shell's hide or show. Version 2 (PHASE4 S3.0) adds `active` (whether the application is in front), `hide_others` and `unhide_all` (heard from the front one), and, for an application with no window, `set_menu_address` and `activate`. |
| `otorongo-workspace-v1` | none | **Proposed** ([PHASE4 §12](../PHASE4.md), S5.5). Offered to every client and read-only: the running applications (number, process, app id, hidden, in front), pushed on binding and when that changes. No windows, titles or menu addresses, so §4.2's rule stands. For `NSWorkspace`. |
| `otorongo-window-v1` | `abyss-window-v1`, extended | `lower`; `window_at(x,y)` (for screenshots); **`attach_sheet(parent, child)`** (child slides out of the parent's title bar, with the parent's input blocked); **`attach_drawer(parent, child, edge)`**; **`set_level(child, level)`** for Jaguar window levels (floating panels, modal panels) within an app's own windows; `set_minimize_target` (genie destination in the Dock). |
| `otorongo-shell-v1` | `abyss_menubar_v1`, trimmed | Privileged. Built in Phase 2 ([PHASE2 P2.8](../PHASE2.md)): requests `list`, `activate_app`, `hide_app` / `hide_others` / `show_all`, `activate_window`, `force_quit(app)`; events `focused(app, app_id, menu_address)`, `application` and `window` (answering `list`, for the Dock, ⌘-Tab and the Window menu), `switch_applications` (⌘-Tab, drawn by the shell) and `force_quit_requested` (⌥⌘-Esc). Version 2 (PHASE4 S3.4, S3.7) adds `watch` (the listing pushed after each change, ended by `changed`), `take_switching` with `switch_ended`, and `take_key_equivalents` with `key_equivalent` (⌘ keys of a front application with no window, for the bar). Version 3 (PHASE4 S5.6, Proposed) adds `activate_app_keeping_desktop`: as `activate_app`, but the asker's desktop layer, if it has the keyboard, keeps it. Version 4 (PHASE6 S2) adds `set_minimize_effect(effect)` (0 scale, 1 genie): the Dock tells the WindowServer the person's choice in Dock preferences; until it does, `OTO_MINIMIZE_EFFECT` holds. An application is a number per group of windows, not an app id: a connection's windows, joined by those of a connection activated with its token. No islands, shoals, jails or agents. |
| `otorongo-capture-v1` | none | Privileged. A screenshot request that returns one shm/dma-buf, for Grab and `screencapture`. |

### 4.4 X11

`XWayland` is an open decision ([FOREIGN-APPS §4](FOREIGN-APPS.md)). If it is
accepted, it runs rootless and on demand (wlroots' xwayland, or
`xwayland-satellite`), and X windows get server-side Aqua frames like any
foreign toplevel.

## 5. Window management, Jaguar rules

- **No tiling and no snapping**: windows stay where they are put, and their
  positions are remembered per app and per window title
  (ADE's `WindowPlaces`).
- **Application layering, not window layering.** Jaguar raises *all* of an
  app's windows when the app is activated by clicking its Dock icon or with
  ⌘-Tab, and a single window when one is clicked. The WindowServer groups
  toplevels by client (by `xdg_activation` token, falling back to
  connection) to do this.
- **Hide** (⌘-H), **Hide Others** (⌥⌘-H) and **Show All** are app-level.
- **Minimise** uses the genie effect to the Dock (or the scale effect, a
  preference). ⌥-click on a minimise button minimises all of the app's
  windows.
- **Window shadows** are drawn by the compositor from the window geometry,
  and the active window's shadow is larger, as in Jaguar.
- **Focus** follows click. The first click on an inactive window activates
  it and passes through only where Jaguar did (`acceptsFirstMouse`).
- **Multiple displays**: the menu bar is on the main display, and the Dock
  is on the main display's chosen edge. Arranging displays goes through
  System Preferences → Displays (`wlr_output_management`).
- **Exposé** (10.3) is in, built from ADE's Ebb: scaled views of windows
  that are never moved, with F9 (all windows), F10 (application windows),
  F11 (desktop) and hot corners. It follows the frame contract: it starts
  within 2 frames, and the animation can be interrupted.
- **Fast User Switching** (10.3) is a candidate: `loginwindow` keeps
  sessions on separate VTs, which ADE already did.
- **Not in**: tiling and snapping, ever. Spaces (10.5) and ADE's
  Islands/Shoals are not planned, but they are not ruled out by the style
  line.

## 6. Composition, effects and a CoreAnimation seam

- Effects (genie, sheet slide, Dock magnification, menu fade, translucent
  menus, the throbbing default button, which is drawn by the app) each have a
  frame-time **budget** given by the compositor, following ADE's "effects are
  a budget, not a boolean". On weak GPUs they degrade to plain moves, never
  to dropped frames.
- **The CA seam**: CoreAnimation arrived in 10.5, but the personality will
  eventually want a server-side layer tree. The scene's node type is
  therefore general (a transform, opacity, clip and buffer per node), and
  `otorongo-window-v1` reserves a request number range for sub-surface
  animation. Nothing is built on it in Jaguar scope.

## 7. The shell

All the shell processes are ordinary `AppKit` apps; they use the privileged
socket and `otorongo-shell-v1` where needed.

### 7.1 Menu bar (`SystemUIServer`)

- A layer-shell TOP surface across the main display. On the left are the
  Apple menu (About This Computer, Software Update → `pkg`, System
  Preferences, Dock submenu, Location, Recent Items, Force Quit, Sleep,
  Restart, Shut Down, Log Out) and the active application's menus. On the
  right are the menu extras.
- An app's menus come from its MenuWire service (native apps) or from
  `dbus-bridge` (GTK/Qt apps). Validation happens on menu open.
- The application menu (bold app name) is always present. For foreign apps
  it is synthesized: About, Hide, Hide Others, Show All, Quit.
- **Menu extras** are bundles (`.menu`) loaded *out of process*. Each is a
  tiny helper with a status item, so a crashing extra cannot take down the
  bar. Jaguar loaded them in-process; this is a deliberate deviation. A helper
  sends its image, title and menu over IPC and the bar draws them
  ([PHASE4](../PHASE4.md) P4.0d). Phase 4 ships the clock and volume. The set
  is clock, volume (`mixer(3)`), battery (`acpi`/sysctl), network, displays,
  and Eject for removable volumes.

### 7.2 Dock

- A TOP-layer surface at the bottom edge, above windows, with an input region
  and an exclusive zone ([PHASE4](../PHASE4.md) D3). The left and right edges
  come in Phase 6.
  It magnifies under the pointer, with a separator between applications and
  documents, minimised windows and the Trash.
- Running apps come from `otorongo-shell-v1`, and the triangle indicators
  match. The click-and-hold menu lists the app's windows, Keep In Dock,
  Show In Finder and Quit (the 2002 HIG's "Dock Menus" and Figure 3-2).
- A bouncing icon means the app is launching (until its first toplevel
  appears) or wants attention (`xdg_activation`).
- Docked items are a plist in the Dock's preferences domain, as in Jaguar.
- ⌘-Tab moves a highlight along the Dock's running icons, as Jaguar did
  (from sources not yet verified, [refcheck/command-tab.md](../../refcheck/command-tab.md)).
  The Dock takes it with `take_switching`; with no taker the WindowServer
  cycles.

### 7.3 Finder

- Draws the desktop (wallpaper plus icons) as a BACKGROUND layer surface,
  and is an ordinary windowed app for browsing.
- Jaguar modes: **spatial** windows, which remember position, size and view
  per folder, with the toolbar hidden; and **browser** windows with the
  toolbar, back/forward, icon, list and column views, and a search field
  (10.2 added the Finder search field).
- Volume presentation: the computer view shows mounted volumes. The boot
  volume shows `Applications`, `Library`, `System`, `Users` (→ `/home`) and
  the rest of `hier(7)` hidden by default, with "Show all files" as a
  preference. This is presentation only, and the real paths are never
  disguised in Get Info or the Terminal.
- Metadata: Finder info (label, comments, icon position) is stored in
  extended attributes (`extattr(2)`, user namespace) where the filesystem
  supports them, with a per-folder `.otorongo-folder` fallback. Never use
  `.DS_Store`.
- Trash: `~/.Trash`, per-volume `.Trashes/<uid>`, and interoperation with
  XDG trash, so GTK apps' "move to trash" lands in the same place.
- Spring-loaded folders, labels, Get Info, Burn Disc (via `cdrecord`/`growisofs`
  helpers), Connect to Server (SMB via `mount_smbfs`, NFS, SFTP via a FUSE helper:
  later).

### 7.4 `loginwindow`

- Greeter: a Jaguar login window on its own VT (list of users, or name and
  password). PAM through a small C shim. Then it starts the session.
- Session leader: starts WindowServer, bootstrapd and the services, then
  SystemUIServer, Dock and Finder, then login items. It restarts crashed
  shell processes (with a restart budget), and owns Log Out, Restart and Shut
  Down (asking each app through `NSApplication`'s terminate protocol, as
  Jaguar did), plus the Force Quit window (⌥⌘-Esc).
- Children are process descriptors (`pdfork`), and readiness is "the socket
  accepts a connection", never "the file exists" (ADE HANDOFF §2.42).
- Lock and screen saver: `ext_session_lock`, with a password prompt in
  Jaguar's screen-saver style.

### 7.5 System Preferences

One `.prefPane` bundle per subject. The panes run out of process, since panes
are code. They are grouped as in Jaguar:

- **Personal**: Desktop, Dock, General, International, Login Items, Screen
  Effects.
- **Hardware**: Displays, Energy Saver, Keyboard, Mouse, Sound.
- **Internet & Network**: Network, Sharing.
- **System**: Accounts, Date & Time, Software Update, Startup Disk.

Anything system-wide (network, accounts, sharing, startup disk) is sent as a
typed plan to `settings-helper` (root, checks `wheel` membership on every
connection), following ADE's `abyss-settings`. The padlock is the only place
authentication appears.

## 8. What is salvaged

See [SALVAGE.md](../SALVAGE.md): `undertow`'s Backend, Seat, Scene, Metronome
and decoration code; `anchor`'s supervision policies; `aqua`'s scene code as
the *behavioural spec* for menu bar, Dock, Finder and Preferences (not as
code).
