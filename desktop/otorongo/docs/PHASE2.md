# Phase 2: WindowServer

- Status: **Headless and nested complete, 2026-11-28; the hardware exit is open** (criteria 2 and 7, the metal half of 5: the DRM, libseat, libinput and VT paths have not yet run). See §12.
- Date: 2026-11-28
- Roadmap entry: [ROADMAP.md](ROADMAP.md) Phase 2
- Depends on: [PHASE1.md](PHASE1.md) (CoreGraphics, Appearance, platform,
  refcheck), [WINDOWSERVER-AND-SHELL](design/WINDOWSERVER-AND-SHELL.md)
  (§2–§7.4), [FOREIGN-APPS §1](design/FOREIGN-APPS.md),
  [ADR-0004](adr/0004-standard-protocols-first.md) (standard protocols),
  [ADR-0007](adr/0007-multiple-packages.md) (packages),
  [SALVAGE.md](SALVAGE.md) (`undertow`, `anchor`)

## 1. Goal

At the end of Phase 2, **foreign Wayland apps run in a Jaguar session**:

- `WindowServer` is a wlroots 0.20 compositor in Swift with DRM, headless
  and nested backends, its own scene and frame clock, and the standard
  protocols of WINDOWSERVER-AND-SHELL §4.1.
- Foreign windows that ask for server-side decorations get **Aqua frames**
  and **Jaguar window shadows**, drawn through `Appearance` and
  `CoreGraphics`, and both pass their checks against the Guidebook Gallery
  references.
- The frame contract (C1, C2, C5) is measured by benchmarks that gate the
  build. C6 (shell responses within 2 frames) has nothing to measure until
  the shell exists, so it moves to Phase 4; the input → vblank timestamp it
  needs is kept in the frame records from the start.
- `loginwindow` exists as a session leader: it starts and supervises the
  WindowServer and hands the privileged socket to shell processes. There is
  no greeter yet: autologin for development only.

No Otorongo app draws a window yet. AppKit is Phase 3, and the menu bar,
Dock and Finder are Phase 4. The screen shows a desktop colour, foreign
windows in Aqua frames, and the Aqua pointer.

### 1.1 Exit criteria

All of these must hold. "Both hosts" means Linux and the FreeBSD 15.1 amd64
jail, as in Phase 1.

1. `otorongo-windowserver` and `otorongo-shell` build and test with
   `tools/dev test` on both hosts. Every test stays under a second.
2. **Firefox** and a **GTK 3 app without a header bar** (geany) run under
   the WindowServer **on FreeBSD hardware** (abyss-build: amd64, AMD RX
   6700, DRM through seatd), with Aqua frames drawn by the server. Plain
   GTK 3 apps ask for them unprompted; Firefox needs
   `browser.tabs.inTitlebar` 0, which Otorongo ships as a Firefox policy
   (§3, P2.0c as revised). A GTK 4
   header-bar app (gtk4-widget-factory) runs with its own frame, as
   FOREIGN-APPS §1 says. aarch64 hardware is deferred with the aarch64
   build (2026-11-27); the roadmap row is amended to match.
3. The same session runs headless on both hosts and nested on the Linux
   dev host.
4. A **scene check** of a captured screen (a test client in a server-drawn
   frame, active and inactive, over the desktop) passes against the
   references, with the **frame and the window shadow unmasked**. Phase 1
   masked the shadows; this phase verifies them, on references where the
   shadow falls on a plain background (Phase 1's lesson about translucent
   parts). If no reference shows an active and an inactive shadow that way,
   the "larger when active" rule takes the REFERENCE-SCREENS §5 route and
   says so in its record.
5. **Frame-time benchmarks gate the build** (C5): C1 (pacing) and C2 (a
   misbehaving client) on headless in CI on both hosts, and once on DRM on
   abyss-build, with the results recorded in §12. The allocation probe
   proves no allocation on the frame path, with a positive control.
6. Only `loginwindow`'s shell children get the privileged socket. An
   ordinary client can't bind layer-shell, screencopy, foreign-toplevel,
   output management, session lock or `otorongo-shell-v1` (tested).
7. A VT switch away and back on DRM keeps every window and output
   (ADE HANDOFF §2.114), checked by hand on abyss-build.

## 2. Scope

**In:**

- the `otorongo-windowserver` package: the wlroots shim, the backends,
  outputs, the frame clock, the scene, input, the standard protocols, the
  privileged socket, Aqua frames, shadows and the pointer;
- the first Otorongo protocol, `otorongo-shell-v1`, trimmed to what this
  phase can test (`focused`, `force_quit`, the app list);
- the frame-contract benchmarks and a `tools/dev bench` lane;
- the `otorongo-shell` package, holding only `loginwindow` (session leader);
- a capture path for reference checks of the live screen;
- the WindowServer test clients (a presenter, an adversary, a lock client,
  virtual input), in C or Swift, built by the package.

**Out** (later phases):

- AppKit, `WaylandClient`, `otorongo-menu-v1` and `otorongo-window-v1`
  (Phase 3);
- C6 measurements, `gtk_shell1` and `otorongo-capture-v1` (Phase 4; Phase
  2 captures through screencopy on the privileged socket);
- the menu bar, the Dock, Finder, `bootstrapd`, `dbus-bridge` and global
  menus (Phase 4);
- the greeter, PAM, screen lock UI, Exposé, genie, Graphite, the GTK theme
  and cursors for foreign apps (Phase 6);
- minimise to the Dock: Phase 2 minimises by hiding the window, and the
  shell's window list will bring it back in Phase 4;
- XWayland (open question 2 in the roadmap; not needed for the exit);
- aarch64 hardware (deferred with the aarch64 build, 2026-11-27).

## 3. Before anything is imported

**Settled by the owner on 2026-11-28:** benchmarks run in their own lane
(P2.0a, as proposed); the metal run is **deferred** until a machine is set
up (P2.0b), so exit criteria 2 and 7 and the metal half of 5 stay open,
while everything else is done headless and nested, with Firefox and GTK
apps run nested on Linux and headless on FreeBSD in the meantime; KDE's
server-decoration protocol is offered (P2.0c).

**P2.0c revised by the owner on 2026-11-28**, after the evidence below was
corrected: the session does **not** set `GTK_CSD=0` (geany asks for an Aqua
frame without it, checked in the jail with `WAYLAND_DEBUG`; its only other
effect would be an Aqua title bar over GTK 3 header bars), and Otorongo
**ships a Firefox policy** (`distribution/policies.json`, setting
`browser.tabs.inTitlebar` to 0) with its packages in Phase 7, so Firefox
gets an Aqua frame with its tabs below it.

| # | Item | Owner | Why |
|---|---|---|---|
| P2.0a | **Benchmarks are a separate lane.** C1 and C2 need seconds of frames to mean anything, which the "no test over a second" rule forbids in `tools/dev test`. Proposed: `tools/dev bench` runs them (each at most 5 s, the lane at most 30 s), headless, on both hosts. It gates merges that touch the WindowServer, and every phase exit. Unit and integration tests stay under a second. **Amended by the owner, 2026-11-30:** load tests on the shared Linux box don't make sense, so the lane is the jail's; and its gates should move to 2σ from a host's typical prior runs ([PHASE4](PHASE4.md) §11, S2.8). | owner | CLAUDE.md's fast-tests rule vs. C5 |
| P2.0b | **Where the metal run happens.** abyss-build has an AMD RX 6750 XT with `amdgpu` loaded and the owner logged in on `ttyv1`. A DRM session needs a monitor, `seatd`, a user in group `video`, and `/dev/dri` plus `/dev/input` devices. Either (1) on the host itself, as a dedicated user on a spare VT, or (2) inside a second jail with a devfs ruleset that exposes those devices. Both change the machine; (1) is simpler, and the CI jail stays as it is. | owner | Exit criteria 2, 5 and 7 |
| P2.0c | **Offer KDE's server-decoration protocol** (`org_kde_kwin_server_decoration`, through wlroots' `wlr_server_decoration_manager`) alongside `xdg_decoration`, and set `GTK_CSD=0` in the session's environment for foreign apps. | owner | Exit criterion 2 |

**Evidence for P2.0c** (2026-11-28, Fedora 44, headless sway as the test
compositor):

- `libgdk-3` and `libgtk-4` contain `org_kde_kwin_server_decoration_manager`
  and nothing for `zxdg_decoration_manager_v1`. Firefox (GTK 3) binds only
  the KDE manager. ADE found the same: GTK ignores `xdg_decoration`,
  `GTK_CSD=0` included (ADE PHASE9 P9.6), so ADE tested frames with its
  own client.
- By default Firefox asks for client-side frames (`request_mode(1)`)
  because its tabs sit in the title bar. With `browser.tabs.inTitlebar`
  set to 0 it asks for server-side frames (`request_mode(2)`).
  **Corrected 2026-11-28 (P2.13 fork):** `GTK_CSD=0` alone does *not* do
  it. The sway run that seemed to show it named a profile directory that
  was never created, so Firefox fell back to the profile of the run before,
  which had `inTitlebar` 0. Re-run with truly fresh profiles, Firefox asks
  for client-side frames with `GTK_CSD=0` under both sway and the
  WindowServer, maximized or not, on a first or second launch; with
  `inTitlebar` 0 and no `GTK_CSD` it asks for server-side frames under the
  WindowServer. `GTK_CSD=0` is still right for plain GTK 3 apps; Firefox
  needs its own default (P2.5).
- wlroots implements the protocol itself: `wlr_server_decoration.h` needs no
  generated code, so the KDE XML (LGPL) never enters the tree. It is a
  widely used protocol, not an Otorongo one (ADR-0004); WINDOWSERVER-AND-SHELL
  §4.1 gains it.
- geany's request is checked in P2.5 on FreeBSD (it isn't packaged on the
  Linux host).

**Deferred to Phase 4:** `gtk_shell1`. GTK's `gtk-shell.xml` is
LGPL-2.1-or-later and installed nowhere, so answering it means vendoring
LGPL XML. It is needed only for GTK's global menus, so the licence question
is settled with them (ADR-0002, `LICENSES.md`).
**Settled 2026-11-30:** a protocol is an interface; Otorongo writes its own
description (ADR-0002, amendments).

ADE's Swift code is already relicensed BSD-2-Clause (P1.0a), which covers
`undertow`, `anchor`, `cwlroots` and the test clients. The protocol XML
stays MIT.

## 4. Where the code comes from

From `e329b0c2^` (SALVAGE §4 commands). The Swift compositor last changed at
`381a0bc4`; use that commit for the Swift-era test scripts, which at
`e329b0c2^` already call Cargo.

| ADE | Lines | Use |
|---|---|---|
| `de/undertow`: Backend, Metronome, Output, FlightRecorder, Time, Synthetic | 1.9 k | Import as is |
| `de/undertow`: Scene | 579 | Adapt: drop the island slide, Shoals strip and Ebb branches; remove the per-frame `filter`/`sorted`/`compactMap` calls (below) |
| `de/undertow`: Seat, Compositor, Menus, KeyBindings | 3.4 k | Adapt heavily: islands, shoals, agents and jails are threaded through them |
| `de/undertow`: LayerShell, Popups, SessionLock, PointerConstraints, ExplicitSync, OutputManagement, Displays, SurfaceOutputs, TextInput, DisplaySleep, WindowPlaces | 2.0 k | Import, then fix |
| `de/undertow`: Decorations, CursorImages | 259 | Rewrite over `Appearance` + `CoreGraphics` |
| `de/undertow`: Islands, Shoals, SwitchLatency | 506 | Drop |
| `de/undertow`: Ebb | 257 | Not in Phase 2 (Exposé, Phase 6) |
| `de/undertowbin/main.swift` | 1 k | Adapt: the binary is also its own bench; drop the C6, island and jail lines |
| `de/cwlroots` (`cwlroots.c`, header, `menus.c`) | 0.8 k C | Keep the trampoline and helpers; split the privileged socket out of `menus.c`; drop `access.c` and the jail allowlist |
| `de/cwlrootssys`, `cpixman`, `cwaylandserver`, `cxkb`, `cabyssprotocols`, `callocprobe` | small | Keep: system libraries through pkg-config, our own xdg-shell tables (HANDOFF §2.68), the allocation probe |
| `de/anchor`: Policy, Supervisor, Session | 1 k | Adapt into `loginwindow` over `OtoPlatform` |
| `abyss/tests`: `adversary.c`, `present.c`, `vpointer.c`, `vkeyboard.c`, `lockclient.c` | 1.4 k C | Keep as test clients |
| `Tests/UndertowTests`, `DisplaysTests`, `AnchorTests` | 2 k | Keep what applies; every test under a second |

**Not taken from ADE:** `PoolConfig` (configuration moves to Foundation
preferences domains), `Install`, `AquaDraw` (replaced by `Appearance`),
`CurrentIPC`/`CProc`/`Spawn` (replaced by `OtoIPC`/`OtoPlatform`).

**Caveat on "zero allocations".** ADE's allocation bench measured only the
synthetic scene. The real `latchAndComposite` builds new arrays every frame
(`mappedLayers`, `mappedToplevels`, `mappedPopups`, IME popups). Phase 2
salvages the structure-of-arrays, not the claim, and measures the real
loop.

**PHASE6.md in ADE doesn't match its tree.** `Damage.swift`, `Reactor.swift`
and `TripleBuffer.swift` never landed, and `undertow` is single-threaded,
with the event loop serviced in the metronome's wait. Plan from the code.

## 5. Workstream A: package, shim and backends

### P2.1 `otorongo-windowserver` skeleton

- Package `otorongo-windowserver` (tools 6.2, Swift 6 mode) with:
  - `CWlrootsSys`, `CWaylandServer`, `CXkb`, `CPixman`: system libraries
    through pkg-config (`wlroots-0.20`, `wayland-server`, `xkbcommon`,
    `pixman-1`), as ADE did (HANDOFF §2.29, §2.83);
  - `CWlroots`: the C shim (listener trampoline, `wl_container_of`,
    variadic event senders) and generated protocol code;
  - `CAllocProbe`: the allocation probe;
  - `WindowServerCore`: everything testable, as a library target;
  - `WindowServer`: the executable (`run`, `headless`, `bench-*` modes);
  - test clients as executable targets.
- `Protocols/` at the root: vendored upstream XML (pinned to the
  wayland-protocols version in `packages.lock`) and Otorongo's own (MIT).
  `tools/gen-protocols.sh` runs `wayland-scanner`; the output is committed,
  so builds need no scanner.
- `tools/ci/packages.txt` gains `libinput`, `seatd`, `mesa-libs`,
  `mesa-dri`, `libdrm`, `hwdata`, `libdisplay-info`, `libliftoff`, plus
  `foot` and `geany` for tests. The metal host also needs `firefox` and
  `gtk4` (for `gtk4-widget-factory`). The jail is rebuilt with
  `make-jail.sh`.
- Kept rule: a listener's context is the object it was registered on; never
  trust signal data (wlroots 0.20 sends NULL, §2.94). Every destroy handler
  frees its own listener (§2.82).
- **Done when** an empty `WindowServerCore` links wlroots on both hosts.
- **Done 2026-11-28.** The package builds against wlroots 0.20.2 on both
  hosts; a headless backend comes up and goes away in a test. Protocol
  headers that wlroots' own headers include by name (layer shell, output
  management, screencopy, foreign toplevel) are generated from
  `Protocols/wlr` by `tools/gen-protocols.sh` and committed. The jail has
  the Phase 2 packages (`packages.lock`). The privileged-socket part of
  ADE's shim was left out, to be rewritten in P2.8.

### P2.2 Backends and outputs

- Import `Backend`, `Output`, `Time`, `Displays`, `SurfaceOutputs`.
- Backends: **headless** (pixman renderer; `WLR_RENDERER=gles2` with a
  render node when present), **nested Wayland** (development) and **DRM**
  through `wlr_backend_autocreate` with libseat.
- **Session pause** (§2.114): wlroots 0.20 destroys every DRM output on a VT
  switch. Per-output state (scene, metronome, layout) survives, and the
  `wlr_output` is swapped underneath. Retunes are queued outside the
  dispatch, to avoid Swift's exclusivity trap.
- Size and refresh come from the display (§2.48, §2.53); headless outputs
  take them from options.
- FreeBSD: no `XDG_RUNTIME_DIR` by default (§2.31), Mesa 26 needs
  `gbm/dri_gbm.so`, libinput needs its quirks data (PHASE4 §5.11).
- Tests (under a second each): a headless session comes up, an output is
  added and removed, a frame reaches the backend, a clockless backend still
  paces (at 1000 Hz, so it takes milliseconds, not ADE's second).
- **Done 2026-11-28** (Linux; FreeBSD with the merge). `Backend.swift`
  (`WlrootsSession`, `WlrootsOutput`), `Output.swift`, `Time.swift`,
  `Displays.swift` imported; `package` access throughout (the package's own
  executable and tests are the only callers). Changes from ADE: typed
  throws (`BackendError`); fixed `InlineArray` rings instead of preallocated
  `Array`s; the seat's cursor is gone from the output (it becomes a scene
  node in the `cursor` band); the stand-in VT is two methods
  (`standInVTAway`, `standInVTBack`) instead of a FIFO parsed as `String`;
  capture returns RGB bytes instead of writing a PPM; displays.ini parsing
  is not imported (configuration moves to a preferences domain in P2.7).
  Tests: a session comes up with its outputs, a zero-output backend is an
  error not an abort, frames reach the backend and feedback returns (1000
  Hz), a clockless output paces at its nominal rate (500 Hz, 0.12 s), and a
  **session pause** destroys the output, the `WlrootsOutput` survives
  detached and draws nothing, and is re-attached to the new `wlr_output` of
  the same name and draws again (§2.114).
  **Deferred:** `SurfaceOutputs` (enter/leave and preferred scale) needs
  toplevels and moves to P2.5; queuing retunes outside the dispatch belongs
  to the `run` loop (P2.5); the FreeBSD runtime notes (`XDG_RUNTIME_DIR`,
  `dri_gbm.so`, libinput quirks) wait for the first DRM or socket run.

### P2.3 Frame clock

- Import `Metronome` (vblank predictor, latch margin, `Conductor` for
  several outputs), `FlightRecorder`, `Synthetic`. Keep the input → vblank
  stamp (`FrameStats.inputAt`), generalised from ADE's island switch to any
  input event, for C6 in Phase 4.
- Keep ADE's metal fixes: a flip is late only past `target + period/2`; a
  refused commit counts as missed; never target the same vblank twice; round
  the poll timeout down and finish with `clock_nanosleep` (FreeBSD's timer
  slop, PHASE4 §5.13); real-time priority through `OtoPlatform`.
- Present on damage only; a 1 Hz clock for hidden and minimised windows
  (xdg `suspended`, §2.72).
- Tests: the predictor, the margin and the recorder are pure and fast; a
  synthetic output runs at a high nominal rate in tests.
- **Done 2026-11-28.** `Metronome.swift` (predictor, margin, `Metronome`,
  `Conductor`), `FlightRecorder.swift`, `Synthetic.swift` imported, plus
  `InputLatency.swift` (ADE's `SwitchLatency`, generalised): the frame clock
  follows `FrameStats.inputAt` to the flip that showed it, past refused
  flips, and records frames-to-display for C6. `FrameRecord` carries
  `inputAt`. `Conductor.serveNext` found the earliest deadline by sorting,
  an allocation every pass; it scans now. Every ADE metal fix is kept (late
  = past `target + period/2`, refused = missed and unlearned, never the same
  vblank twice, `done` = commit return, round-down waits with the FreeBSD
  slop). Tests: the pure logic as in ADE, plus the Conductor at 200/500 Hz
  for 150 ms (ADE ran 0.5 s). **Deferred:** real-time priority (the `run`
  loop, P2.5; ADE's `CPlatform` call is not imported) and the 1 Hz clock
  for hidden windows (needs toplevels, P2.5).

### P2.4 Scene

- `SurfaceScene`, structure-of-arrays, preallocated, single-threaded,
  rendering through wlroots' render pass (`add_rect`, `add_texture` with
  source box, transform, alpha and the explicit-sync wait point). No
  `wlr_scene`.
- The general node (transform, opacity, clip, buffer) is kept for the
  CoreAnimation seam (WINDOWSERVER-AND-SHELL §6). Nothing uses it yet.
- **No allocation on the frame path.** The mapped-window lists become
  preallocated arrays kept up to date on map, unmap and restack, not built
  per frame. `bench-alloc` runs the **real** scene, with a positive control
  first (the probe interposes `posix_memalign`, so it runs in the
  executable, not in an `.xctest`; HANDOFF §2.37).
- Paint order: background and bottom layers, desktop colour, shadows,
  toplevels with their subsurface trees, frames, top and overlay layers,
  popups, IME popups, the cursor. While locked, only lock surfaces.
- `wp_presentation` marks every surface that was shown (§2.74).
- Tests: the cull, the paint order and the damage signature are pure;
  a headless render of a known scene matches a golden.
- **Done 2026-11-28.** `Scene.swift` is new around ADE's latch, signature
  and render pass. The compositor feeds it **nodes** (a surface tree, a
  texture it drew, or a fill) in **bands** (background, bottom, windows,
  top, overlay, popups, inputPopups, cursor, lock) with `add`, `remove`,
  `move`, `resize`, `set`, `setVisible`, `setAlpha`, `raise`, `lower` and
  `place(_:above:)`. Paint order is kept in a preallocated array updated on
  those calls, never rebuilt per frame; the latch walks it. Shadows, frames
  and windows share the `windows` band in the order P2.5 stacks them.
  Locking is a flag: only the `lock` band, over the lock colour. Input
  events are noted on the scene (`noteInput`) and ride the next frame.
  Explicit sync is a hook (`acquire`) that P2.7 sets.
  **Measured:** `WindowServer bench-alloc` runs the real scene (200 nodes,
  a node moved every frame so each latch does the full signature and cull)
  behind a synthetic display: **0 allocations in 2000 frames**, with the
  positive control live. The render pass itself (wlroots, C) is outside the
  measurement. Tests: band and stacking order, a full scene refuses rather
  than grows, present on damage, input carried once, the lock band, and a
  headless capture checked by pixel probes (a texture under a fill over the
  desktop, then the lock colour alone) rather than a golden image.
  **Deferred:** the node's transform and clip for the CoreAnimation seam
  (only alpha exists; nothing needs more in Jaguar scope).

## 6. Workstream B: protocols and input

### P2.5 Compositor core and window management

- Globals of WINDOWSERVER-AND-SHELL §4.1: compositor v6 with
  `wlr_shm_create_with_renderer`, subcompositor, `xdg_shell` v6,
  `xdg_decoration`, KDE server-decoration (P2.0c), `xdg_activation`,
  presentation, viewporter, fractional scale, cursor shape, linux-dmabuf
  from the renderer (§2.73), data device, primary selection,
  `security_context_v1`. Not `gtk_shell1` (§3).
- `Toplevel` without islands, shoals or jails. **Application grouping**:
  toplevels group by client (by `xdg_activation` token, falling back to the
  connection). Clicking a window raises that window; activating an app
  raises all its windows (through `otorongo-shell-v1`, tested from a test
  client now, used by the Dock in Phase 4).
- Jaguar placement: new windows cascade from the top left below the menu
  bar's height; remembered places per app and title (`WindowPlaces`, stored
  in a preferences domain). No tiling and no snapping (§5): ADE's `Snap` is
  not imported.
- Move by the title bar. Resize: Jaguar only resizes from the grow box, so
  a server-framed window resizes from its bottom-right corner (the 15 × 15
  area the grow box occupies). Zoom toggles maximise within the usable
  area. Minimise hides (§2 Out).
- Focus follows click, with first-click pass-through only where Jaguar
  allowed it. Refocus when the focused window closes (§2.60).
- Anything that schedules a configure before the surface is initialised
  waits for its first commit (§2.98).
- Popups (`Popups.swift`), subsurfaces, frame callbacks and hit-testing
  walk the whole surface tree (§2.71, §2.62).
- **Done 2026-11-28** (Linux; FreeBSD with the merge). New:
  `Compositor.swift`, `Toplevel.swift`, `Popups.swift`, `Places.swift`,
  `Stage.swift`, `ArtTextures.swift`, `Server.swift`; the executable's
  `run` and `headless --socket` modes (loginwindow's command line), with
  `--frames` and `--capture FILE` (a PPM of the main display).
  - Every global above, plus xdg-output, pointer gestures and tablet v2
    (P2.7 wires the last two through the seat). Server decorations both
    ways: xdg-decoration is always answered server-side; KDE's manager's
    default is server, and a client's choice is honoured.
  - A **stage** mirrors nodes into every output's scene (a window may span
    two displays); a window is nine shadow pieces, its surface tree, and,
    server-framed, a title-bar texture and the grip, raised and lowered
    together. Nothing is listed per frame: frame callbacks walk the lists
    the compositor keeps. `bench-alloc` still reads 0 on the scene.
  - Art from P2.9–P2.11 is on screen: the title bar from `FrameArt` at the
    output scale (redrawn only when width, title, active state or lights
    change, with the slot's counter as witness), shared shadow pieces per
    (kind, scale), the grip, the Aqua pointers. **Found:** wlroots' pixman
    renderer copies `stride × height` bytes from the pointer it is given,
    so a nine-slice piece cut in place read past its bitmap; pieces are
    copied out tight.
  - Jaguar rules: cascade from (20, 8) below the 22-point menu bar in
    23-point steps, ten deep; remembered places (frame top-left) in the
    `org.otorongo.WindowServer` domain under `WindowPlaces`; move by the
    title bar (kept below the menu bar and on a display); resize from the
    grow box for server frames (a client's own `request_resize` from any
    edge); zoom fills the usable area, title bar included; minimise hides,
    says `suspended` and keeps a 1 Hz frame clock; `wm_capabilities` and
    `bounds` on the first commit; a zoom or fullscreen asked before then is
    answered by it.
  - **Applications** are clients: `applications`, `windows(of:)`,
    `activate(application:)` (all its windows forward, minimised ones
    back, its frontmost focused) and `cycleApplications`.
  - Surface outputs: enter and leave on the outputs a window overlaps, and
    the largest of their scales as preferred and fractional scale.
  - Output hotplug: the same name reattaches (§2.114, retuned after the
    frame, never in a dispatch); a new name joins the layout on the right.
  - **Found with Firefox:** GTK makes its first commit, and may ask to be
    zoomed, before it asks for a server frame; the zoom was fitted without
    a title bar and the frame then hung off the top. A window whose
    decoration changes while zoomed is fitted again (test included; it fails
    without the fix).
  - Tests (`CompositorTests`, 13, 0.29 s together): through a C test client
    (`CWaylandTestClient`, non-blocking, driven in turn with the server at
    1000 Hz) — mapping in a server frame at the cascade's start and the
    next step; decorations both ways and none; a title-bar click focusing
    and raising one window; the close light acting only on release inside
    it; the grow box resizing and the title bar moving; zoom and minimise
    (suspended) and activation bringing it back; a popup painting over its
    window (captured pixels); frame callbacks; application grouping and
    ⌘-Tab; the frame redrawn only when its key changes; a window reopening
    where it was left.
  - Smoke (2026-11-28, Linux): foot in a headless session gets a full Aqua
    frame, shadow, grip and pointer at the cascade's start; nested `run`
    comes up as a window in the host session (WL-1) and serves foot.
    Firefox asks for client-side frames by default even with `GTK_CSD=0`
    (here: a fresh profile, opened zoomed), and the WindowServer honours
    that; with `browser.tabs.inTitlebar` 0 it asks for, and gets, an Aqua
    frame.
  - **Firefox, settled (P2.13 fork, 2026-11-28):** this is Firefox's
    choice, not the WindowServer's. With truly fresh profiles, Firefox asks
    for client-side frames (`request_mode(1)`) under headless sway exactly
    as under the WindowServer, `GTK_CSD=0` or not, maximized or not, at
    1024 × 768 or 1920 × 1080, on a first or second launch: its tabs are in
    its title bar, and it draws that bar itself. The P2.0c sway run that
    seemed to show otherwise fell back to an older profile with
    `inTitlebar` 0 (§3). With `browser.tabs.inTitlebar` 0 and no `GTK_CSD`
    it asks for server-side frames (`request_mode(2)`), maximized
    included. The WindowServer offers server mode and honours a re-request
    for client mode; insisting would leave Firefox's own tab bar under an
    Aqua title bar. **So Firefox gets Aqua frames by default through a
    default pref, not through the compositor:** Otorongo's foreign-app
    integration ships `browser.tabs.inTitlebar = 0` as a default
    (`distribution/policies.json`, `Preferences` with `Status: default`, in
    Firefox's install directory), packaged with the session (FOREIGN-APPS,
    Phase 7). Until then, exit criterion 2 runs Firefox with that pref.
  - **Focus on map (checked in Phase 3):** a newly mapped window is
    focused, raised and given the keyboard at once, as Jaguar made a new
    window key; one mapped hidden or under the session lock is not.
    `aNewWindowHasTheKeyboardAtOnceExceptUnderTheLock` pins it.
  - **Deferred:** grouping by `xdg_activation` token (P2.8, with the
    shell's app list); minimise to the Dock (Phase 4); surface outputs for
    popups; a scene for an output whose name is new mirrors everything,
    but the old outputs' frame clocks restart with it.

### P2.6 Seat and input

- Import `Seat` without the island, shoal and agent actions: pointer,
  keyboard (a compiled keymap for libinput keyboards, §2.70; layout from
  the environment or a preferences domain), touch, `wlr_cursor`, grabs,
  data device and primary selection, virtual pointer and keyboard (for
  tests), cursor-shape.
- Key bindings are the compositor's own few: ⌥⌘-Esc (Force Quit, sent to
  the shell), ⌘-Tab (sent to the shell), VT switching. Everything else goes
  to the app.
- Tests: routing and focus with virtual input, headless.
- **Done 2026-11-28** (Linux; FreeBSD with the merge). `Seat.swift`:
  pointer, keyboard and touch from the backend (devices found at start
  adopted), virtual pointer and keyboard, and **stand-in** pointer and
  keyboard the WindowServer owns (shim: `tw_stand_in_pointer_*`), which
  the tests drive as libinput would. Hit-testing: popups, then windows
  front to back, each window's frame (lights, title bar, grow box) before
  its surface and before anything under it; a press on a frame goes to no
  client. The lights show their hover state together, are pressed one at a
  time, and act on release inside the light pressed. Focus follows click;
  the first window to map takes the keyboard; a window focused before any
  keyboard existed is told when one arrives. Keymaps: `XKB_DEFAULT_*`,
  else `XKBLayout`/`XKBVariant`/`XKBOptions` in the WindowServer's domain,
  else xkbcommon's default. Clipboard, primary selection, drag (with its
  icon on the stage), cursor-shape and client cursors (only from the client
  with the pointer). Key bindings: ⌥⌘-Esc → `onForceQuit` (the shell, P2.8;
  logged until then), ⌘-Tab/⌘-⇧-Tab → `onApplicationSwitch` (else the
  WindowServer cycles applications), Ctrl-Alt-F*n* → VT switch with a
  session; a consumed press's release is consumed too. Real-time priority
  (shim: `tw_request_realtime`, rtprio on FreeBSD, SCHED_FIFO with
  reset-on-fork on Linux) is asked for in `run`, and its refusal is said.
  **Not done:** `wlr_cursor`. The pointer is the WindowServer's own
  (layout points, clamped to the displays, drawn as a scene node), as ADE
  had it; wlr_cursor's output mapping is `DisplayLayout.clamp` here, and
  absolute devices span the layout. Revisit with tablets (P2.7).

### P2.7 The other standard protocols

Import and fix: layer shell (`arrange()` for exclusive zones,
`keyboard_interactivity`, §2.63), session lock (one lock, abandoned lock,
`locked` only after a frame, grabs broken, focus frozen; §2.101–§2.106),
pointer constraints and relative pointer (§2.83), explicit sync (offered
only when both renderer and backend support timelines; arm the release
point, §2.87), output management (test and apply, all or nothing),
text-input v3 and input-method v2, idle notify and idle inhibit, screencopy,
pointer gestures and tablet v2 (both implemented by wlroots; wired through
the seat).

Each gets one fast headless test with a test client, as ADE's live tests
did, cut to the frames needed to prove the claim.

- **Done 2026-11-28.** From ADE's `LayerShell`, `SessionLock`,
  `PointerConstraints`, `ExplicitSync`, `OutputManagement`, `TextInput` and
  `DisplaySleep`, adapted (`LayerShell.swift`, `SessionLock.swift`,
  `StandardProtocols.swift`):
  - **Layer shell:** ADE's pure `LayerArrange.place`; surfaces are stage
    nodes in their band (background, bottom, top, overlay). Exclusive
    surfaces are arranged first, top layers first; what they leave is each
    display's **usable area**, which placement and zoom now use. Until a
    layer surface reserves space on the main display, its top 22 points
    stay free for the menu bar. A click gives an `on_demand` surface the
    keyboard; an `exclusive` top or overlay surface takes it while mapped.
    Popups of layer surfaces are placed (the Phase 4 menus need it).
  - **Session lock:** ADE's rules: one lock, an abandoned lock stays locked
    until another client takes over, `locked` only after a frame (in
    `endFrame`), every scene's lock flag set, popups dismissed, moves and
    resizes ended, focus frozen, hit-testing reaches lock surfaces only,
    and lock surfaces get the frame clock.
  - **Pointer constraints and relative pointer:** sway's activation rules
    (pointer on the surface, surface in the active window, inside the
    region); every relative motion is sent as a delta first; a lock holds
    the pointer, a confinement pulls it to the nearest point of the region.
  - **Explicit sync:** offered only when renderer and backend both take
    timelines (never under pixman, tested); the stage hands each scene the
    acquire hook, and release points are armed per new buffer.
  - **Output management:** test and apply, whole or not at all, checked by
    `DisplaysConfig.problems`; an applied layout re-aims each scene
    (`SurfaceScene.show`), re-places layers and windows, and is published
    again. No displays.ini (preferences domains come with System
    Preferences).
  - **Text input v3 ↔ input method v2:** the relay (enter on focus, the
    enabled input on the focused surface is active, state to the method,
    commits back). Nothing logs text.
  - **Idle notify and idle inhibit:** every input is activity; a visible
    inhibitor (mapped, not minimised or hidden) holds idle off.
  - **Screencopy, foreign-toplevel lists:** wlroots' screencopy; every
    mapped window has a wlr-foreign-toplevel handle (activate, close,
    minimise, zoom act) and an ext-foreign-toplevel-list handle, kept up to
    date with its title, app id and state.
  - **xdg-activation:** a window activated with a token another
    application asked for, naming the window's own app id, joins that
    application (P2.5's deferral).
  - Tests: 13 new, all headless with the C test client (`ProtocolTests`),
    each in milliseconds; the package's 88 tests take 0.7 s. `bench-alloc`
    still reads 0.
  - **Deferred:** the input method's keyboard grab and candidate popups
    (ADE had them; no input method to test with yet); sleeping the
    displays (no Energy Saver preferences yet; ADE's `IdleClock` waits for
    them); gesture and tablet *events* (the globals are offered, but the
    seat routes no swipe, pinch or tablet-tool input yet; needs a device
    to test on, ADE never had it either); confinement and cursor-hint
    warps are written but only the lock is tested.

### P2.8 Privileged socket and `otorongo-shell-v1`

- A standalone privileged socket (mode 0600) and global filter in the shim,
  split out of ADE's `menus.c`: layer shell, foreign-toplevel list,
  screencopy, output management, session lock and `otorongo-shell-v1` are
  offered only there.
- `otorongo-shell-v1` (MIT, fresh v1, from `abyss_menubar_v1`): `focused`
  (app, app_id, menu address placeholder), `force_quit(app)`,
  `activate_app`, `hide_app`, `hide_others`, `show_all`, the app list, and
  the window list per app. No islands, shoals or jails.
- `loginwindow` passes the privileged socket's descriptor to shell
  children and never leaks its `WAYLAND_DISPLAY` to what they launch
  (§2.65).
- Tests: an ordinary client sees none of the privileged globals; a
  privileged one sees all; focus events arrive in order.
- **Done 2026-11-28.** `privileged.c` (C) and `Shell.swift`:
  - **The socket** is the WindowServer's own: it probes the path first and
    takes it only from nobody or a dead server (a live one keeps it:
    `EADDRINUSE`), binds under a 0177 umask so it is 0600 from the start,
    and accepts with `accept4(SOCK_CLOEXEC)`, calling `wl_client_create`
    itself: libwayland does not record which socket a client came
    through. The **global filter** offers layer shell, screencopy, both
    foreign-toplevel lists, output management, session lock and
    `otorongo_shell_v1` only to those clients; the shell protocol's bind
    also refuses anyone else who names it by number (tested: the
    connection dies).
  - **`otorongo-shell-v1`** (`Protocols/otorongo-shell-v1.xml`, MIT, v1):
    requests `list`, `activate_app`, `hide_app`, `hide_others`, `show_all`,
    `activate_window`, `force_quit`; events `focused(app, app_id,
    menu_address)`, `application`, `window`, `done`, `switch_applications`
    and `force_quit_requested`. An **application** is a number per group of
    windows: a connection's windows, joined by another connection's when
    it is activated with a token the first one asked for, carrying the
    window's app id. Hidden applications (⌘-H) are a state of their own,
    apart from minimise.
  - **Keys:** ⌥⌘-Esc sends `force_quit_requested` (with the application in
    front) to every bound shell; the Force Quit window answers with
    `force_quit`, which kills the application's processes, never the
    WindowServer's own. ⌘-Tab sends `switch_applications` when a shell
    listens, and cycles applications here when none does.
  - **loginwindow's contract** (Packages/otorongo-shell): `--socket` and
    `--privileged-socket` both accept; a shell child connects through
    `WAYLAND_SOCKET`, tested with a descriptor connected the same way.
  - Tests: who sees which globals, binding by number refused, the socket's
    mode, focus and list events, hide / hide others / show all / activate,
    the keys reaching the shell, Force Quit sparing the WindowServer, and
    token grouping.
  - **Deferred:** the menu address in `focused` is "" until
    `otorongo-menu-v1` (Phase 3).
  - **Peer check (2026-11-28, after review).** Mode 0600 keeps other users
    out, not the user's own applications, which could find the socket in
    `XDG_RUNTIME_DIR` and connect by path. A connection is now kept only if
    the process that made it is the WindowServer's parent (`loginwindow`,
    which connects for each shell process and hands the connection over)
    or the WindowServer itself (in-process tests); others are closed at
    once and counted (`tw_privileged_refused`). The peer is read with
    `SO_PEERCRED` on Linux and `LOCAL_PEERCRED`'s `cr_pid` on FreeBSD, and
    is the process that called `connect(2)`, so a connection loginwindow
    passes on stays loginwindow's. `PrivilegedPeerTests` (0.25 s): the
    parent is served on both sockets; an application started by it is
    served on the ordinary socket and refused on the privileged one
    (checked to fail with the check disabled). The real `loginwindow
    --autologin --headless` with a shell process still works. Running
    the WindowServer by hand with `--privileged-socket` means only the
    shell that started it can use that socket; there is no opt-out.

## 7. Workstream C: Aqua on screen

### P2.9 Server-side frames

- `Decorations` rewritten over `Appearance`: the frame (title bar, traffic
  lights, title text in the chrome role) is drawn into a `CGBitmapContext`
  (premultiplied BGRA = `DRM_FORMAT_ARGB8888`) and uploaded with
  `wlr_texture_from_pixels`. One texture per window, redrawn only when the
  size, title, active state or a button state changes, with a counter as
  the cache's witness.
- Drawn at the **output scale**, not at layout size (ADE drew at 1×).
- Geometry from `Themes/Aqua/METRICS.md`: the title-bar height, the 13 × 14
  traffic lights and their spacing, and the inactive title bar at 75 %.
- Traffic lights: hover, pressed and inactive states, and Jaguar's rule
  that hovering any one shows the symbols on all three. Close sends
  `xdg_toplevel.close`; minimise hides; zoom toggles maximise.
- The grow box is drawn in the bottom-right corner of server-framed
  windows. For windows that draw their own frame, nothing is added.
- `FrameMetrics` converts between frame and surface geometry for
  placement, hit-testing and resizing.
- Tests: frame textures for a set of sizes and states match goldens drawn
  through `Appearance` directly.
- **Rendering done 2026-11-28** (`WindowServerCore/Art`): `FrameArt`
  draws the title bar from `window.titlebar`, `gadget.close`/`.minimize`/
  `.zoom` and `window.title` (the scene recipes' order) at the output scale,
  and the grip from `window.grip`. `FrameMetrics` holds the geometry, the
  hit regions and the frame ↔ surface conversions, and `ArtSlot` is the
  per-window cache with its `renders` witness. Tests compare the art with
  the same parts drawn by hand, check METRICS.md's rows, and check that
  scale 2 doubles. **Waits for the compositor**: the texture upload,
  decoration negotiation, hit-testing on real pointers and the button
  actions. **Gap:** the Aqua `gadget.*` lists don't draw `hover` or
  `pressed` (no symbols ×, −, +; no darkened pressed light). `FrameArt`
  passes those states, so the art follows when the lists do; drawing them
  needs a no-reference part record (REFERENCE-SCREENS §5).

### P2.10 Window shadows

- Drawn by the compositor from the window geometry: 14 px at the sides,
  23 px below, none above (METRICS.md), and larger for the active window,
  as in Jaguar. The shadow is a nine-slice texture per (active, scale),
  blurred once with CoreGraphics' `_drawBlurred`, so a frame never blurs.
- Shadows for layer surfaces and popups: menus have Jaguar's menu shadow;
  the others none.
- Tests: the nine-slice reassembles to the same pixels as a direct blur at
  three sizes.
- **Rendering done 2026-11-28** (`ShadowArt`): the active shadow is a
  Gaussian of σ 6.1 px moved 7.8 px down at 78 % black, clipped above the
  window's top; it reproduces METRICS.md's four figures within 6 levels
  (`#9f` beside, `#51` under, near white at 14 and 23 px). Nine-slices per
  (kind, scale) reassemble to the direct blur within 1 level at five
  sizes, scale 2 included. **Unverified:** the inactive shadow (σ 4.5,
  5 px down, 50 %) and the menu shadow (σ 2, 1 px right and 2 px down,
  48 %) have no measurement yet and wait for P2.12's references. **Waits
  for the compositor:** drawing the nine pieces under each window.
- **Verified 2026-11-28 (P2.12).** Three references over white
  (`aboutgui`, `texteditor`, `menu-1`) give the same side and foot
  profiles to a level. A single moved Gaussian could not follow the top of
  the sides (16 levels off), so the shadow is now a blurred rectangle with
  a spread and its own top edge: σ 6.475, spread 0.5, 7.875 down, the top
  edge 2 above that, 76 % black. Every measured pixel (14 at the side, 23
  at the foot, the corner and the top of the sides) is within 5 levels; the
  live scenes pass unmasked (P2.12). The inactive and menu shadows take the
  REFERENCE-SCREENS §5 route (`refcheck/window-shadow-inactive.md`): no
  reference shows an inactive window over a plain background.
- **Menu shadow, 2026-11-28 (Phase 3):** every `xdg_popup` now has the
  menu shadow under it: nine nodes in the popups band, added before the
  popup's surface so they lie beneath it, laid out around the popup's window
  geometry on each commit (allocation-free, `ShadowLayout`). The shadow
  takes no clicks. `aPopupPaintsAboveItsWindow` checks it in the
  WindowServer's tests, and `anOpenMenuHasTheMenuShadow` on an AppKit menu
  in the integration package.

### P2.11 Pointer

- The arrow, I-beam, resize and busy pointers drawn from `Appearance`
  parts, rasterised per output scale, set by `cursor-shape` or by the
  surface under the pointer. They are unverified parts (no gallery
  reference shows a pointer large enough): REFERENCE-SCREENS §5 route,
  recorded as such.
- **Rendering done 2026-11-28** (`PointerArt`): twelve shapes by
  cursor-shape name (`default`, `text`, `pointer`, `wait`, `progress`,
  `move`, `crosshair`, `not-allowed` and the four resize arrows) from the
  theme's `cursor.*` lists, 24 points square at the output scale, with
  hotspots in device pixels. **Waits for the compositor:** `cursor-shape`,
  client cursors and the `wlr_cursor` image.
- **Hotspots from the theme, 2026-11-28:** `PointerArt` reads each hotspot
  through `Appearance.hotspot(of:size:)` (the theme's own `hotspot`
  expressions) and floors it at the output scale; the copied table is gone,
  and a test checks every shape against the SPI at scales 1 and 2.

### P2.12 Capture and live reference checks

- A capture path: `WindowServer headless --capture <file>` for tests, and
  screencopy on the privileged socket for a running session (Grab and
  `otorongo-capture-v1` come later).
- `otorongo-refcheck` gains a live-scene mode: start the WindowServer
  headless at the reference's size, run a test client that draws a known
  content area in a server-drawn frame, capture, and compare with the same
  machinery as Phase 1's scene recipes. Text and the content area stay
  masked; **the frame and its shadow are not**.
- Recipes: an active window over the desktop and an inactive one behind it,
  from references that show both (chosen in the P2.12 survey; `aboutgui`
  and `openfile` are candidates).
- **Done 2026-11-28** (exit criterion 4).
  - `oto-livescene` (in `otorongo-windowserver`) runs a headless
    WindowServer and the test client in one process: windows are placed
    through remembered places at the reference's frame, one is made
    active, the pointer is hidden, and the display is written as a PNG.
    The display is a menu bar taller than the canvas and cropped back,
    because no frame may go under the menu bar. A run takes about 0.1 s.
  - A scene recipe with a `live` section (windows, active, the background
    as the desktop colour) is made by it instead of drawn from parts:
    `otorongo-refcheck scene refcheck/scenes/texteditor-live.plist`.
  - The survey: every gallery window shot shows one active window over
    white, which is what a shadow check needs; inactive windows appear only
    over the wallpaper or other windows (`full`, `filemanager-*`). So the
    live scenes are `texteditor-live` and `aboutgui-live`, both **PASS**
    with the frame and the shadow unmasked (acceptances only inside the
    lights and the grow box, citing `gadget.*-active` and
    `live-window-state`: the reference windows' own state, a modified
    document's dot, About This Mac's grey lights, which a foreign window
    cannot express). The inactive shadow is §5 (above).
  - Tests: `RefCheckTests` parse live recipes and their arguments;
    `LiveSceneTests` runs `oto-livescene` on two windows (0.1 s) and checks
    the desktop, the active foot shadow (`#51`), the inactive shadow and
    the active and inactive lights.
  - **Found:** a narrow window's centred title runs over the lights
    (`FrameArt` centres it on the whole bar). Jaguar moves it right of
    the lights and truncates it. **Fixed:** `FrameArt.titleLayout`
    measures the title with the shaper, keeps it centred when it clears
    the lights, otherwise moves it right of them (8 pt gap), and cuts it
    with an ellipsis before the right margin; `TitleLayoutTests`.
  - The running session's capture (screencopy on the privileged socket)
    waits for P2.8.

## 8. Workstream D: the frame contract

### P2.13 Benchmarks and the bench lane

- `tools/dev bench` (P2.0a) runs, headless, on both hosts:
  - **C1**: `bench-metronome` at a high nominal rate with hundreds of
    surfaces; at most 5 ‰ missed, composite p99 under 2 ms;
  - **C2**: the adversary (flooders, a zombie, a deaf spinner, churn) next
    to a healthy presenter; at most 3 missed in the run, the load really
    arrived, the healthy client keeps its rate;
  - **allocation**: the probe's positive control, then zero allocations on
    the real frame path.
- Each bench is cut to at most 5 s; the lane fails on any regression and
  writes its numbers to `bench/` for the record.
- **Metal**: the same C1 and C2 runs on abyss-build's DRM output, recorded
  in §12. ADE found C2 doesn't hold on amdgpu under floods (page-flip
  events delayed in the LinuxKPI path, HANDOFF §2.118–§2.120). If that is
  still true, it is recorded as a known deviation with its numbers, not
  hidden.
- **Groundwork done 2026-11-28** (Linux; FreeBSD with the next jail run):
  - `tools/dev bench [package…]` runs `tools/bench/<package>.sh` on each
    package's debug build. Each bench is capped at 5 s by its script, and
    the lane at 30 s of bench time (builds excluded). Results go to
    `bench/<host>-<date>.txt`, which is not committed; any failure exits
    non-zero.
  - `tools/bench/otorongo-windowserver.sh` runs C1 twice (the synthetic
    `bench-metronome` at 240 Hz with 512 surfaces, and `headless`, the real
    wlroots path, at 240 Hz), then `bench-alloc` (positive control, then 0
    allocations over 5000 frames), then C2. On Linux: C1 0 of 600 missed,
    composite p99 48 µs (synthetic) and 36 µs (headless); 0 allocations;
    the lane took 6 s.
  - **C2 is written and waits for P2.5.** It starts `WindowServer headless
    --socket PATH` (the option name loginwindow already uses), waits until
    the socket accepts a client (`oto-present --probe`), runs six flooders,
    a hard flooder, a zombie, a deaf spinner and churn next to
    `oto-present 480`, then asserts: at most 3 missed flips, at least 1000
    commits from clients (the load arrived), and the healthy client saw all
    480 frames with a median interval within 10 % of the period. Until the
    headless mode accepts clients it **skips, saying so**. P2.5 owes it two
    things: the `--socket` option, and a `client commits    N` line in the
    headless report.
  - ADE's test clients are executable targets in C: `oto-present` (with a
    frame count and `--probe`), `oto-adversary` (flood, hard, zombie,
    decorated, churn, deaf, move), `oto-vpointer`, `oto-vkeyboard` and
    `oto-lockclient`. Their protocol code is generated from
    `Protocols/clients` (xdg-shell, presentation-time, xdg-decoration,
    ext-session-lock, wlr virtual pointer, virtual keyboard; all MIT) into
    the `COtoTestProtocols` target by `tools/gen-protocols.sh`, which now
    also writes client code. A test checks that each answers `--help`
    (0.07 s).
- **C2 passes, and the serving path is allocation-free, 2026-11-28**
  (Linux; FreeBSD with the next jail run):
  - The lane now **builds and runs release binaries**: the frame contract
    is about the code that ships, and a debug build's wake-to-commit time
    eats the latch margin.
  - The serving WindowServer (`headless --socket … --warmup N --frames M`)
    reports what C2 reads, over the measured frames only (after the
    warm-up, while the margin learns the display and clients connect):
    `missed flips`, `client commits` and `display period` (a headless
    output's presentation feedback says refresh 0). Commits are counted on
    every client surface, roles or not: the flooders commit bare surfaces.
  - **C2**: 120 warm-up frames, then 600 measured at 240 Hz with six
    flooders, a hard flooder, a zombie, a deaf spinner and churn: 0 missed
    in each of eight runs, about 2 million client commits arriving, and the
    healthy `oto-present` saw all 480 frames at a median of 4.167 ms against
    a 4.167 ms period. A misbehaving client is drawn late, alone; the
    compositor needed no change for that.
  - **`bench-alloc --socket`** measures the whole serving frame path
    (dispatch, commits, latch, composite, submit, frame callbacks,
    presentation feedback, the stage) with a healthy client and a
    server-framed window attached. The probe now attributes each
    allocation to the object that called the allocator (`dladdr`), so the
    gate is **the WindowServer's own code** (the executable, the Swift
    runtime, Foundation, Dispatch; an unplaceable caller counts as ours):
    **0**. libwayland (16 a frame: a closure per marshalled event), pixman
    (12: the headless software renderer's pass) and wlroots (5) allocate
    on every frame by design; they are reported, not gated.
  - That measurement found **7 Swift allocations a frame on every commit
    of a framed window**: the shadow layout's arrays (now `InlineArray`),
    the surface-outputs list (now a scratch array kept on the window), two
    job objects per surface walk (now stack values) and a `String` per
    output looked up by name (now `strcmp`). All gone.
  - C1 has margin on Linux in release (0 of 600 in every quiet run; 2–3 of
    600 right after a release build, while the machine was still busy).
    The pacing path already carries ADE's FreeBSD fixes (timeout rounded
    down with a sixteenth for slop, a precise `clock_nanosleep` finish, the
    `vblankHigh` margin term, never the same vblank twice); the FreeBSD
    jail's 3 of 600 on the debug headless bench should be re-measured on
    the release lane.
  - **FreeBSD's headless misses, found and fixed (damage-limited
    drawing).** In release, the jail still missed 1–9 of 600 at 240 Hz
    (Linux: 0). A miss trace showed our own stages on time (woken 5–17 µs
    after the deadline, composite done about 3.1 ms before the target) but
    the commit landing 0.7–2.6 ms *after* the target. Timing `submit` by
    stage put all of it in recording the render pass, which pixman executes
    as it goes: 2.0 ms at the median on FreeBSD (0.6 ms on Linux) for a
    full 1024 × 768 redraw, with spikes to 4–6 ms that outran the 3.1 ms
    margin. The cause was ours: every frame redrew the whole output.
    Now the scene compares each latched entry with the last frame's (place,
    texture, commit count, a node's content generation, crop, transform,
    alpha, fill) and damages old and new rectangles; the output feeds that
    to wlroots' damage ring, draws into the swapchain buffer it acquires
    itself, clipped to what that buffer lacks (buffer age), and sets the
    commit's damage. The latch keeps damage as a fixed list of 64 boxes, so
    it still allocates nothing; more means the whole output. Result: 0 of
    600 in 10 consecutive release runs on each host. `DamageTests` checks a
    clipped redraw over the previous frame equals a whole redraw (and fails
    without the old rectangles). On metal the GPU redraws fast, but the
    same damage saves power and bandwidth there too.
  - **SIGTERM** (P2.14's Log Out) now ends a serving WindowServer through
    its loop: the signal sources are registered before any socket exists,
    the signals are blocked before any thread starts, and the server is
    released before `exit`, after disconnecting its clients, so both
    sockets and the lock file go. `ShutdownTests` (0.1 s).
  - **What is presented, checked (after review).** The scene's damage
    arithmetic was tested, but every capture drew its own whole frame, so
    nothing had shown what damage-limited frames leave on screen. An
    output can now keep its last committed buffer (`keepPresented`) and
    read it back; `PresentedDamageTests` drives the real server through a
    subsurface-only commit, hover and press on the lights, pointer moves,
    a move and a resize, unmapping a window, a popup and a layer surface,
    a retitle and a focus change, and after each compares the presented
    buffer with the same scene drawn whole. All match (pixman and GLES);
    with the scene's per-entry damage switched off they fail. One bug
    found on the way: a capture's fresh latch reset the scene's
    frame-to-frame comparison, so what changed between the last frame and
    the capture would never have reached the screen; the frame after a
    capture is now whole.
  - **GLES (after review).** Everything had run on pixman; hardware will
    run GLES. With `WLR_RENDERER=gles2` on the Linux host (a render node,
    no display): the WindowServer tests pass (107, the slowest 0.43 s),
    the live scenes pass with the same accepted counts, and `--capture`
    works (buffers that aren't CPU-readable are read back through a
    texture). Reports name the renderer. But **C2 failed: 216–252 of 600
    flips missed, the healthy client starved.** Given a renderer, wlroots
    uploads every committed shm buffer during dispatch, and the flooders
    commit as fast as they can on surfaces nobody draws; with the
    compositor's renderer removed, C2 missed none, which pinned it. Now
    the compositor has no renderer: each surface's `SurfaceRecord` locks
    its buffer during the commit event, releases the previous one, and
    gathers damage; the scene asks it for the texture as it latches, so a
    surface is uploaded at most once a frame, only where it changed, and
    only if drawn. GLES2 C2: 0–1 missed of 600 with ~2.8 M hostile commits
    over three runs; pixman: 0 missed, ~3.0 M commits (was ~2.1 M). The
    allocation gates stay at 0; foot updates line by line under both.
    Buffers now go back to clients when the next one replaces them, not
    straight after an upload; every client tried double-buffers.

## 9. Workstream E: `loginwindow`

### P2.14 Session leader

- Package `otorongo-shell`, holding only `loginwindow` for now.
- From `anchor`: the restart `Policy` (five consecutive failures; a 5 s run
  counts as healthy) and the `Supervisor` loop, rebuilt on `OtoPlatform`
  (`Spawn.supervised`, the signal pipe) and `OtoIPC`.
- Order: the WindowServer first; readiness is a `connect` that succeeds on
  its socket (§2.42), never "the file exists". Then the shell children with
  the privileged descriptor (none exist yet except the test client), then
  login items.
- Owns Log Out (tells the WindowServer to close every client, waits, exits)
  and the Force Quit request from the WindowServer's ⌥⌘-Esc.
- Development autologin: `loginwindow --autologin` started on a VT by the
  logged-in user, with seatd giving it the seat. The greeter and PAM are
  Phase 6.
- Tests: the policy is pure; the supervisor restarts a crashing child
  within its budget and stops restarting when the WindowServer exits
  (§2.97). Each test runs in milliseconds with `true`/`false` children.
- **Done 2026-11-28** (Linux; FreeBSD with the next jail run).
  `Packages/otorongo-shell`: `LoginWindowCore` (`RestartPolicy`,
  `SessionLayout`, `Supervisor`, `LoginItems`), the `loginwindow`
  executable (`--autologin [--windowserver PATH] [--headless] [--shell PATH
  …] [--login-items PLIST]`) and `FakeWindowServer` for tests. 15 tests,
  31 ms in all.
  - **Contract for P2.8.** loginwindow starts the WindowServer as
    `WindowServer run|headless --socket <path> --privileged-socket <path>`,
    with both sockets in `$XDG_RUNTIME_DIR/otorongo/` (`wayland-0`,
    `wayland-privileged`), and waits until both accept a connection. The
    WindowServer keeps loginwindow's own `WAYLAND_DISPLAY`, if any, so it
    can run nested.
  - **How a shell process gets the privileged socket.** loginwindow
    connects to it once per start of that process and passes the
    connection as descriptor 3 with `WAYLAND_SOCKET=3`. libwayland connects
    through it and unsets the variable, so nothing the shell launches
    inherits it; those get `WAYLAND_DISPLAY`, the ordinary socket. The
    privileged path is in nobody's environment. This needed one addition
    to OtoPlatform: `Spawn.supervised(…, passing:)` hands one descriptor to
    the child as 3 (every other one above 2 is still closed).
  - Every session process gets `XDG_RUNTIME_DIR` (and, since the owner's
    revision of P2.0c, no `GTK_CSD`);
    when the system sets none, loginwindow makes
    `$TMPDIR/otorongo-runtime-<uid>` (0700, ours, not a link).
  - The control socket (`loginwindow.sock`, 0600) answers `status`,
    `logout` and `force-quit`; Force Quit calls a hook, which refuses
    everything until the Force Quit window exists. SIGTERM, SIGINT and
    SIGHUP log out. Log Out stops the shell in reverse order, then the
    WindowServer: SIGTERM, up to 2 s, then SIGKILL.
  - Login items: executables listed under `AutoLaunchedApplicationDictionary`
    in `~/Library/Preferences/loginwindow.plist` open once, after the shell;
    `.app` bundles wait for Launch Services (Phase 4).

## 10. Dependency order and rough size

```
P2.0 (owner) ─► P2.1 ─► P2.2 ─► P2.3 ─► P2.4 ─┬─► P2.5 ─► P2.6 ─► P2.7
                                               │        └─► P2.8 ─► P2.14
                                               ├─► P2.9 ─► P2.10, P2.11
                                               └─► P2.13 (C1 early; C2 after P2.5)
P2.12 (needs P2.5, P2.9, P2.10) ─► exit
```

| Workstream | Size | Notes |
|---|---|---|
| A: package, shim, backends, clock, scene | **large** | Mostly import; the scene's allocation fix is new work |
| B: protocols and input | **large** | The heaviest extraction: islands are woven through `Compositor` and `Seat` |
| C: frames, shadows, pointer, capture | medium | New drawing over Phase 1's kits; verification loop as in Phase 1 |
| D: benchmarks | small to medium | Import; the metal run is by hand |
| E: loginwindow | small | Adapt `anchor` |

## 11. Risks

| Risk | Mitigation |
|---|---|
| C2 doesn't hold on amdgpu under floods (ADE §2.118–§2.120) | Measure early on metal (P2.13). Record a known deviation with numbers if it persists; it lies outside the WindowServer's own stages per ADE's DTrace. |
| GTK picks client-side decorations anyway | P2.0c. Exit uses geany (no header bar); header-bar apps keep their own frames by design. |
| The real frame path allocates | P2.4 rebuilds the mapped lists as preallocated arrays; `bench-alloc` measures the real loop. |
| Extracting islands breaks behaviour ADE's tests covered | Port the tests first, delete the island branches second, run the tests between. |
| wlroots behaviour differs between the Fedora and FreeBSD 0.20.2 builds | Same version on both hosts; both run the headless suite. |
| The metal host isn't available | Headless and nested cover everything but exit criteria 2, 5 (metal half) and 7, which wait for it. |

## 12. Exit checklist (2026-11-28)

Final runs on `25c3468`: every test, `tools/check-library-evolution.sh` and
`tools/dev bench` pass on Linux (Fedora 44, Swift 6.3.1) and in the
`otorongo-ci` jail (FreeBSD 15.1 amd64, Swift 6.4.0); all eleven scenes
pass `otorongo-refcheck`.

| # | Criterion (§1.1) | Result |
|---|---|---|
| 1 | `otorongo-windowserver` and `otorongo-shell` build and test on both hosts; every test under a second | **Done.** 97 WindowServer tests (0.72 s for the whole suite on Linux, 0.91 s in the jail) and 15 `loginwindow` tests (0.03–0.05 s). |
| 2 | Firefox and a GTK 3 app run with server-drawn Aqua frames on FreeBSD hardware; a GTK 4 header-bar app keeps its own frame | **Open: metal deferred** (P2.0b). Without hardware: geany (GTK 3) runs in a server-drawn Aqua frame under the headless WindowServer **in the FreeBSD jail** (frame, lights, title, shadow, grow box, Aqua pointer; checked by eye on the capture). foot runs headless and nested; Firefox (fresh profile) runs headless on Linux under the final code and opens zoomed in an Aqua frame below the menu-bar strip with `browser.tabs.inTitlebar` = 0 (checked by eye on the capture, pixman and GLES2 builds both pass the suite), which Otorongo will ship as a Firefox default policy (P2.5; `GTK_CSD=0` alone doesn't do it, §3). The GTK 4 header-bar case was not run (no `gtk4-widget-factory` on either host); the WindowServer honours a client-side request by design (tested with the test client). |
| 3 | The same session runs headless on both hosts and nested on Linux | **Done.** Headless in tests and benches on both hosts; nested `run` served foot inside the Linux Wayland session. `loginwindow --autologin --headless` starts the real WindowServer, waits for both sockets, runs a shell process over the privileged connection, restarts it within its budget, and logs out on SIGTERM leaving no sockets. |
| 4 | A captured screen with server frames, active and inactive, passes against the references with the frame and shadow unmasked | **Done.** `texteditor-live` and `aboutgui-live` pass (`refcheck/scenes.md`), accepted differences only in the lights and grow box, citing part records. The active shadow was measured on three references and `ShadowArt` refitted (within 5 levels); the inactive and menu shadows take the REFERENCE-SCREENS §5 route (no reference shows them on a plain background). |
| 5 | Frame-time benchmarks gate the build: C1 and C2 headless on both hosts, once on DRM; no allocation on the frame path | **Headless done; metal open.** `tools/dev bench` (12 s of 30) passes on both hosts: C1 synthetic and headless (0–1 missed of 600), allocations 0 in the scene and 0 by the WindowServer's own code while serving clients (libwayland, pixman and wlroots allocate by design, reported not gated), C2 0 missed with ~0.8–2.1 M hostile commits. **Also under GLES2 on Linux** (the renderer hardware will use): C2 failed (216–252 missed) until client textures were made at draw time rather than on commit; now 0–1 missed with ~2.8 M commits (P2.13). What is presented after damage-limited drawing equals a whole redraw after every kind of event, on both renderers. The DRM run waits for the machine. C6 moves to Phase 4. |
| 6 | Only `loginwindow`'s shell children get the privileged socket; ordinary clients can't bind the privileged globals | **Done.** Tested: ordinary clients see none of them and are disconnected for binding `otorongo_shell_v1` by number; a privileged connection sees them all. Until the review, any of the user's own applications could connect to the privileged socket by path (0600 stops only other users); now only connections made by the WindowServer's parent (`loginwindow`) or itself are kept, checked by peer credentials and tested from a separate process (P2.8). |
| 7 | A VT switch on DRM keeps every window and output | **Open: metal deferred.** The output object survives detach and reattach in a headless test (§2.114's mechanism); the real VT switch waits for the machine. |

### What Phase 2 learned that later phases need

- **Firefox** asks for client-side frames unless `browser.tabs.inTitlebar`
  is 0, whatever `GTK_CSD` says; GTK and Firefox ask for server frames only
  through KDE's server-decoration protocol (§3).
- **Damage-limited drawing is required, not an optimisation:** a full
  1024×768 pixman redraw took 2 ms at the median on FreeBSD with 4–6 ms
  spikes, enough to miss 240 Hz frames (P2.13).
- **Under GLES, never let the compositor upload on commit:** wlroots'
  per-commit texture upload during dispatch let flooding clients make the
  screen miss frames; textures are made when a frame draws a surface
  (P2.13). Test on the GPU renderer, not only pixman.
- **A peer-credential check is what makes a privileged socket
  privileged:** file mode only stops other users (P2.8).
- **Allocation gating needs attribution:** libwayland, pixman and wlroots
  allocate every frame by design; the gate is our own code (P2.13).
- **Unix socket paths are limited to about 108 bytes;** test and session
  runtime directories must be short.
- **A serving process must register its signal handling before it creates
  sockets,** or SIGTERM leaves them behind (P2.13).
- **Unverified for want of a reference:** the traffic lights' hover and
  pressed symbols, the inactive and menu shadows, and the pointers.
- **For Phase 3:** `otorongo-shell-v1`'s `focused` carries an empty menu
  address until `otorongo-menu-v1`; the input method's keyboard grab and
  candidate popups, gesture and tablet routing, and display sleep are
  deferred (P2.7).
