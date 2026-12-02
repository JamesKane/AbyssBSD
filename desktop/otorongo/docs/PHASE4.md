# Phase 4: the shell

- Status: **Decisions settled by the owner, 2026-11-29 (§3). Stages S1 (§10) and S2 (§11) done.**
- Date: 2026-11-29
- Roadmap entry: [ROADMAP.md](ROADMAP.md) Phase 4
- Depends on: [PHASE3.md](PHASE3.md) (AppKit core, MenuWire, `bootstrapd`),
  [WINDOWSERVER-AND-SHELL](design/WINDOWSERVER-AND-SHELL.md),
  [SERVICES-IPC-BUNDLES](design/SERVICES-IPC-BUNDLES.md),
  [FOREIGN-APPS](design/FOREIGN-APPS.md)

**Evidence marks.** Claims about the current tree are marked **[V]** (checked
for this draft by reading the code, protocol or record), **[R]** (reported by
a read-only inventory agent, not re-checked) or **[I]** (inferred). Nothing
here was established by running the behaviour. Treat every **[R]** and
**[I]** as something to confirm before building on it.

## 1. Goal

The roadmap's exit: **a full Jaguar session: log in, launch from the Dock,
browse in Finder, copy and paste between a native and a GTK app, with GTK
menus in the bar.** "Log in" means `loginwindow --autologin`; the greeter is
Phase 6.

Every new screen passes its reference check, or takes the
[REFERENCE-SCREENS §5](REFERENCE-SCREENS.md) route with its own record.

## 2. Scope and size

Phase 4 is larger than any phase so far, so it is cut into six stages. Each
ends in something a person can run and has its own exit.

| Stage | Contents | Ends when | Size [I] |
|---|---|---|---|
| **S1. Groundwork** | Inherited debt (§4); several descriptors per child; `loginwindow` starts services, with a failure policy | A real session starts a process that is both shell client and service | M |
| **S2. Menu bar** | Layer shell in `WaylandClient`; layer-backed windows; an `otorongo-shell-v1` client; SystemUIServer with the Apple menu, application menus, clock and volume | In a session, a native app's menus show and work in the bar; C6 gates menu open | L |
| **S3. Dock and launching** | `.desktop` → `.app`, `lsd`, `open`, shell protocol v2, Dock, ⌘-Tab, Force Quit | **Launch from the Dock**, native and GTK apps | L |
| **S4. Pasteboard and services** | `NSPasteboard`, `pbs`, `notifyd`, on-demand start | **Copy and paste between a native and a GTK app** | L |
| **S5. Finder** | The AppKit classes in P4.0b; desktop; browser windows in icon then list view | **Browse in Finder** | XL |
| **S6. Foreign menus** | `dbus-bridge` (GTK menus), the in-window menu strip | **GTK menus in the bar** (P4.0a, decided) | M–L |

S1 comes first, then S2, then S3. S4 can run beside S2 and S3 once S1 is in.
S5 needs S3 (`lsd`, workspace) and S4 (file pasteboard types). S6 needs S2;
its D-Bus codec needs no licence decision and can start early. The in-window
strip belongs with S2 if P4.0a drops foreign menus.

**Out:** the login greeter, System Preferences, Exposé, genie and screen lock
(Phase 6); column view and `NSBrowser`, `NSTextView`, documents, open and save
panels, Services (Phase 5); the desktop portal beyond what S6 needs.

## 3. Decisions

**Settled by the owner on 2026-11-29:** every recommendation and proposal
below, and all the defaults in §3.2. In short:

| | Outcome |
|---|---|
| P4.0a | **Decided 2026-11-30:** a protocol is an interface. GTK menus stay in the exit; Otorongo writes its own BSD-2-Clause `gtk_shell1` description from the interface's facts ([ADR-0002](adr/0002-licence.md), amendments) |
| P4.0b | (a): the AppKit classes are pulled forward |
| P4.0c | (a): `pbs` is an `ext-data-control` client |
| P4.0d | (a): extras send image, title and menu; the bar draws them |
| P4.0e | As proposed |
| P4.0f | (a): CLAUDE.md's rule holds, and records Phase 4 relies on are looked at again |

The options as put to the owner:

### 3.1 Structural

**P4.0a: GTK menus and the licence rule** (as it was asked; the table above
has the decision). The roadmap exit needs GTK menus in
the bar. GTK hands over its menu addresses only through `gtk_shell1`, whose
XML is LGPL-2.1-or-later ([PHASE2 §3](PHASE2.md)) **[V]**, and `app_id`
cannot stand in for it ([FOREIGN-APPS §2](design/FOREIGN-APPS.md)). wlroots
0.20 ships a ready implementation of KDE's server decoration but has no header
for `gtk_shell1` or an app-menu protocol **[V]**, so the route used for
decorations in Phase 2 doesn't exist here. Qt's menus need a KDE protocol,
reported LGPL too **[R]**. ADE's compositor handlers are presumably derived
from that XML **[I]**, so importing them is part of this decision.

- (a) Amend ADR-0002 to allow vendoring this XML. The question for you is
  what generated code in the tree means for BSD-2-Clause and for
  AbyssBSD-Rust adopting it.
- (b) Write our own protocol description from observing the wire. Its legal
  standing has not been assessed.
- (c) No foreign global menus: GTK apps keep in-window menus. This drops "with
  GTK menus in the bar" from the exit.

*Recommendation:* don't settle it yet. It blocks only S6, and no one reads the
XML meanwhile. Decide before S6 starts; (c) is the fallback. Qt waits on the
same answer.

**P4.0b: AppKit pulled forward for the Finder.** The Finder needs classes the
roadmap puts in Phase 5. Jaguar's list view is an outline: `filemanager-3`
shows disclosure triangles, a sortable column header and both scrollers
**[V]**.

- (a) **Pull forward** `NSScrollView`, `NSClipView`, `NSScroller`,
  `NSTableView` (columns, header), `NSOutlineView`, `NSToolbar`, a
  `NSWorkspace` subset and dragging of file URLs. Icon view is a Finder-private
  view. `NSBrowser` and `NSTextView` stay in Phase 5; renaming uses the Phase 3
  field editor.
- (b) Smaller: public scroll view, private icon view and a flat list. No
  outline or drag and drop. The list view can't pass its reference without
  recorded deviations, and the list code is thrown away in Phase 5.

**This list is not yet checked** against Apple's documentation (§7). Approving it approves the scope, not each spelling; dragging
and the pasteboard are where a spelling valid in both is least certain **[I]**.

*Recommendation:* (a). The classes are needed in Phase 5 anyway. The exit
sentence stays as it is, and S1–S4 give usable results before S5 lands.

**P4.0c: who bridges the Wayland selection.**
[SERVICES §4](design/SERVICES-IPC-BUNDLES.md) says the WindowServer talks to
`pbs` for foreign apps. Today it offers only the data-device and primary
selection managers **[V]**.

- (a) `pbs` is a client of the standard `ext-data-control` protocol (wlroots
  has the header on Linux and in the jail **[V]**), offered only on the privileged socket.
- (b) As designed: the WindowServer bridges to `pbs`.

*Recommendation:* (a), amending SERVICES §4. It follows ADR-0004 and keeps
service IPC and slow client pipes out of the compositor.

**P4.0d: menu extras.** [WINDOWSERVER-AND-SHELL §7.1](design/WINDOWSERVER-AND-SHELL.md)
says extras run out of process, but not how. Wayland cannot embed one
process's surface in another's.

- (a) The helper sends its image, title and menu over IPC; SystemUIServer
  draws them.
- (b) Each helper owns its own layer surface, positioned by the bar.
- (c) In process, as Jaguar did.

*Recommendation:* (a). Phase 4 ships the clock and volume only. Battery,
network, displays and eject follow with Phase 6's panes.

**P4.0e: our mark and the shipped names.** Phase 4 puts a system menu and
named apps on screen. The Apple menu title is deliberately unverified: it is
Apple's logo **[V]** (`refcheck/parts-chrome.md`).

*Proposed:* Otorongo's own mark in the system-menu slot (you supply it or
approve one before S2 ends; a placeholder until then), and the working names
Finder, Dock, SystemUIServer. The trademark question in ROADMAP §5 stays open
and must be settled before 1.0.

**P4.0f: what a reference scene may cite.** The two documents differ.
CLAUDE.md: an accepted region "cites an existing part record; never accept to
get a PASS without a recorded part deviation". HANDOFF §6: "Accepted
differences must cite a passing record that documents a deviation". The
recipes in `refcheck/scenes/` cite 20 records, and **11 of them have verdict
FAIL**, each with a written Deviations section **[V]**: the three traffic
lights, `gadget.pill`, `tabs`, both scrollers, three slider records and
`radio-on@appearance-1`. This matters for S2 and S5, which build on `menubar`
and `finder-toolbar`.

- (a) CLAUDE.md's rule holds: a recorded deviation is enough. Reword HANDOFF.
- (b) HANDOFF's rule holds: the 11 records become debt, each to be fixed or
  given a way to pass with its deviation.

*Recommendation:* (a), because the strict check marks any recorded deviation
FAIL. But in Phase 3 a FAIL checkbox record turned out to be a wrong part, so
each such record that Phase 4 relies on gets looked at again against a second
reference where one exists.

### 3.2 Defaults (accepted)

| # | Default |
|---|---|
| D1 | Only core processes (`bootstrapd`, WindowServer) end the session when supervision gives up; others are disabled with a logged reason |
| D2 | Preferences follow ADR-0006 (`$XDG_CONFIG_HOME`); `loginwindow` is fixed to match. Service names use `com.otorongo.*` as SERVICES §4 does; preference domains stay `org.otorongo.*` |
| D3 | The Dock is a TOP-layer surface at the bottom edge with an input region, above windows. WINDOWSERVER-AND-SHELL §7.2 says "BOTTOM", which in Scene's bands is under windows **[V]**; the doc is corrected. Side positions wait for Phase 6 |
| D4 | The desktop and Finder windows are one process; the Dock draws ⌘-Tab and Force Quit |
| D5 | Minimised windows are icon tiles; live thumbnails and genie are Phase 6 |
| D6 | `otorongo-shell-v1` version 2 gains pushed application and window changes, and lets an application with no windows be in front (§5), rather than mixing in wlr foreign-toplevel, which lacks our application numbers |
| D7 | `lsd` is the one launcher; launched apps never inherit the privileged display or a service grant |
| D8 | Clipboard: `pbs` keeps lazy data, caches foreign data up to a size cap, and resolves native promises when the owner quits. Primary selection stays separate |
| D9 | `notifyd` serves `NSDistributedNotificationCenter` only. No notification banners |
| D10 | Hand-written typed codecs and a shared-memory helper now; the IDL of SERVICES §3 waits |
| D11 | Foreign icons: PNG first. An external SVG converter only after its licence is checked |
| D12 | `/Applications` stays at the root (Mac-like). Finder metadata uses extended attributes with the fallback file. XDG and per-volume Trash are in S5 |
| D13 | Apple menu items that can't work yet are shown disabled. Column view's button is shown disabled |
| D14 | Spatial Finder windows have no gallery reference (every `filemanager-*` has a toolbar **[R]**); Phase 4 ships browser windows, and spatial mode waits for a reference |
| D15 | Foreign shortcuts are shown with the keys that really work (Ctrl), not remapped to ⌘ |

## 4. Inherited debt

Found by this inventory. Each **[R]** or suspected item starts with a failing
test; one that can't be made to fail is struck rather than "fixed". The
**Stage** column says where it is paid: S1 keeps what its exit or S2's start
needs, and what can only be tested with a bar waits for S2.

| Item | Stage | Detail |
|---|---|---|
| **Missing Phase 3 classes** | S1.3 | [PHASE3](PHASE3.md) §2 and §7 list `NSImage` and `NSBezierPath`. Neither is in `otorongo-appkit` **[V]**. No exit criterion named them, and §12 didn't record the gap. `NSAffineTransform`, listed with them, comes from Foundation (compiled and run on Linux and in the jail **[V]**), but AppKit's drawing additions to it (applying it to the current context or a path) are not there **[I]** |
| **C6 can pass falsely** | hook S1.5; gate S2 | A frame with nothing changed records a pending input as shown (`Metronome.swift:276`) **[V]**. Otherwise the next changed frame counts, whatever changed it **[R]**. C6 needs the input tied to the shell surface's reply and that frame's flip, per scenario (menu open, ⌘-Tab, Dock magnification) |
| **Submenu unconstrain (suspected)** | S1.5 | wlroots wants the box in the *root* toplevel's surface coordinates (`wlr_xdg_shell.h`) **[V]**; `Popups.swift` computes it from the immediate parent's frame and geometry **[V]**. Not reproduced |
| **Keyboard after a menu (suspected)** | S2 | `popupUnmapped` does nothing about keyboard focus **[V]**; a click on the bar gives it the keyboard. Whether another path returns it is not tested. ADE needed a delayed hand-back (ADE HANDOFF §2.63) **[R]** |
| **Large menus fail silently** | S1.4 | Records are capped at 64 KiB and `MenuService` sends replies with `try?` before closing **[V]**. Chunk, pass a descriptor, or make submenus lazy |
| **Menu model** | S1.4 | No checked or mixed state; verbs are positional, so a changed Window menu could fire the wrong item; validation updates the menu per command; `MenuClient` is synchronous with 2 s timeouts **[R]** |
| **Preferences path** | S1.2 | `LoginItems` reads `~/Library/Preferences` (`Session.swift:122`) against ADR-0006's amendment **[V]** |
| **One descriptor per child** | S1.1 | `Spawn.supervised` passes one; `loginwindow` refuses a child that is both privileged and a service **[V]**. Pass an array, remapped without collisions using only async-signal-safe calls in the child |
| **No services from `loginwindow`** | S1.2 | The real binary builds only privileged `--shell` components (`loginwindow/main.swift`) **[V]** |
| **Hide is split** | S2 | `NSApp.hide` is client-side; the shell's hide is server-side **[R]**. Reproduced and fixed in S2.7 (§11) |
| **Reference records** | S2, S5 | The `menubar` and `finder-toolbar` records have verdict FAIL **[V]**. What a scene may cite is P4.0f |

## 5. Protocol and platform gaps

- `WaylandClient` has no layer shell **[V]**. `NSWindow` is always an
  `xdg_toplevel`, with no window levels and no `NSStatusItem` **[R]**. The
  shell apps get a private SPI for layer-backed windows and layer-parented
  popups; AppKit's public API doesn't change.
- `otorongo-shell-v1` version 1 sends `application` and `window` only in
  answer to `list` **[V]**. It has no icon, bundle path, polite quit,
  attention state or minimise target **[V]**. Its `menu_address` is a bare
  string with no kind **[V]**.
- **The front application is the focused window's** (`Shell.swift`,
  `frontApplication` and `frontMenuAddress`) **[V]**: with no focused window it
  is none. Jaguar keeps an application in front with no windows, and the S2
  reference `empty` shows the Finder's menus with no window open. The shell
  protocol needs that state, and a way to make the Finder front when the
  desktop is clicked.
- AppKit has no pasteboard, workspace, scrolling, table, toolbar, image or
  dragging classes **[V]**. The text clipboard is in-process **[V]**
  (PHASE3 §12). `WaylandClient`'s clipboard reads and writes block, and drags
  are refused **[R]**.
- The existing selection may already carry text between a native and a GTK app
  once AppKit uses `WaylandClient`'s clipboard **[I]**. Try that first in S4:
  it could meet the copy-and-paste exit before `pbs` is complete.
- `bootstrapd` has no on-demand start **[R]**. The no-`bootstrapd` fallback
  won't get activation. (On demand: built in S4.4, §12.)
- File watching differs between inotify and kqueue. ADE's `cpoolwatch` has
  gaps in both (missed events on Linux; silent caps and no in-place edits on
  FreeBSD) **[R]**; `lsd` and the Finder need per-directory watches with
  rescans.
- Icons: `finder.dl` lacks the toolbar and network art **[R]**. Icon view's
  size needs measuring again (32 px recorded, about 48 px by eye) **[R]**.

## 6. Where the code comes from

ADE at `381a0bc4`, as in Phase 3. SALVAGE cites `e329b0c2^`; between the two,
the only Swift source that differs is `vents/Hardware.swift` (the rest are
Rust-port fixture tests and C files) **[V]**. All verdicts below are **[R]**.

| ADE | Verdict |
|---|---|
| `aqua` MenuBar, MenuBarStatus, ContextMenu, Dock, Finder*, DesktopIcons, Wallpaper, AppLibrary, Launcher, RecentItems | **Behaviour spec only.** Looks, metrics and INI settings are dropped, with islands, jails and agents |
| `surface/LayerSurface` | Adapt into `WaylandClient` |
| `appbundles`, `appgen` | Salvage the rules; rewrite the parser on bytes; write `Info.plist`; add `MimeType`; fix CRLF (`AppBundles.swift:43`, not on the SALVAGE list) |
| `dbus`, `dbusmenus`, `dbusbridge` | Adapt with heavy fixes, using the Rust crates at HEAD as the corrected reference (S6) |
| `dbusportal`, `abyssopen` (a portal demo, not `open`) | Later |
| `abyssclip`, `abyssnotify` (toasts, not distributed notifications), `poolconfig` | Not imported |
| `cpoolwatch` | Adapt, fixing the gaps in §5 |
| `anchor` | Already imported where needed; its readiness ordering is a reference |
| Qt dbusmenu (`894c55a9^`) | Only after P4.0a |

**D-Bus bugs to re-apply (S6)** (SALVAGE §3, detail **[R]**): descriptor
passing treats a byte count as failure; the reader has no nesting limit, loops
on an array of `()`, accepts bad signatures and traps on long ones; the
client's frame length is unbounded; decoded descriptors must not be sent
twice. D-Bus parsing is on bytes.

**Lessons to carry [R]:** advertise the global-menu capability only while a
bar runs; handle a drag dropped on its own source without the pipe (§2.55);
route input by surface when one process owns the desktop and windows
(§2.22, §2.24); rescan applications because bundle generation can finish after
the Dock starts; test layer surfaces on our WindowServer, not only sway.

## 7. Rules for the work

- **Clean room**, as in Phase 3: AppKit's shape comes from Apple's public
  documentation only. Each stage checks a class's spelling there before
  writing it. API versions aren't limited; the Jaguar line is visual
  ([ADR-0003](adr/0003-framework-api-shape.md), amendment of 2026-11-29). **No
  new class here has been checked yet.**
- GTK's `gtk-shell` XML only for the interface's facts, into our own file, as
  ADR-0002's amendments say (S6). **Never** the KDE app-menu XML or bindings generated
  from it, including ADE's.
- Parallel work follows CLAUDE.md. The jail has one user at a time.
- Tests stay under a second. The slowest was 0.94 s in the jail at the end of
  Phase 3, so new integration tests need care.
- Frame-path changes run `tools/dev bench` in the jail (owner, 2026-11-30:
  not on the shared Linux box).

## 8. References per screen

| Screen | Reference | Notes |
|---|---|---|
| Menu bar, open menu | `empty`, `full` | Parts exist. The only open menu is in `full` |
| Apple menu, extras' menus | none | §5 route; composed from verified menu parts |
| Desktop | `empty` | Disk icon. Selection and desktop menus have no reference |
| Dock | `applicationmanager-1`, `-2`, `empty`, `full` | Running triangles, separator, shrink-to-fit. Magnification, labels, Dock menu, side Dock: none |
| ⌘-Tab, Force Quit | none | §5 route |
| Finder | `filemanager-1`–`4`, `trashcan` | `-5`–`7` are column view (Phase 5). Rename, selected icon and spatial: none |

## 9. Risks

| Risk | Mitigation |
|---|---|
| S5 dominates the phase and blocks the Finder | S1–S4 end in usable results without it; icon view before the outline |
| S6 can't start for licence reasons | P4.0a (c); the rest of the phase doesn't depend on it |
| Dock magnification misses C6 on cairo | Benchmark icon scaling early in S3 |
| Hostile or stalled clipboard and IPC peers freeze the shell | Non-blocking transfers with limits; an asynchronous menu client |
| Launched apps die with their launcher (closing a FreeBSD process descriptor kills the child) or inherit privilege | `lsd` detaches them deliberately; a test checks the environment and descriptors |
| Large directories stall the Finder | Lazy listing and icons |
| FreeBSD file-watch limits | Per-directory watches, explicit limits, rescan |

## 10. Stage S1: groundwork

Baseline before any S1 code (2026-11-29, `daffc3a`): every package's tests
pass in the jail and `tools/dev bench` passes on Linux and in the jail
(Linux tests ran earlier the same day, the sample and integration packages
again after `daffc3a`'s change).

S1 is committed on branches and merged to `main`, as in Phase 3. S1.1 and S1.2
are done in order by the lead, who also holds the jail. S1.3 and S1.4 run
beside them in worktrees, on Linux only. S1.5 follows, because it touches the
frame path and its benches need a quiet host.

| # | Item | Owns | Done when |
|---|---|---|---|
| S1.1 | **Several descriptors per child.** `Spawn.supervised` passes a list, which the child gets as 3, 4, …; the C child moves the sources above that range first, so no `dup2` overwrites one still needed, with async-signal-safe calls only | `otorongo-platform` | Tests pass descriptors in an order that would collide, on both hosts |
| S1.2 | **Services from `loginwindow`.** A component can be a shell process, a service or both (the privileged connection is 3; the grant is 3, or 4 beside it). The binary can start services. D1: a component that gives up or can't start is disabled with a logged reason, and only `bootstrapd` and the WindowServer end the session. Login items are read from `$XDG_CONFIG_HOME/org.otorongo.loginwindow.plist` (D2) | `otorongo-shell`, `tools/smoke` | Tests with the fakes; the S1 exit below |
| S1.3 | **`NSImage`, `NSBezierPath`**, and AppKit's drawing additions to `NSAffineTransform`. `NSImage` from PNG and drawn offscreen, with what S2 and S3 need to show an icon. Each class and method checked against Apple's public documentation, or marked unverified; `@MainActor` written out | New files in `otorongo-appkit` | Drawing tests against `CoreGraphics` pixels |
| S1.4 | **Menu wire.** Describe survives a menu over 64 KiB; checked and mixed state; verbs that stay on their item when a menu changes; validation without updating the menu once per command; a client call that doesn't block the caller's run loop. A wire change regenerates the fixture corpus on purpose | `otorongo-ipc` (menu files and their tests), `AppKit/MenuExport.swift`, `otomenu` | Each fix has a test that failed first |
| S1.5 | **WindowServer.** A test for a nested popup at a display edge, and the fix if it fails. The C6 hook: an input is tied to a named surface's next commit and that frame's flip | `otorongo-windowserver` | Tests; `tools/dev bench` on both hosts |

**S1.1 and S1.2 done (2026-11-29).** The platform, IPC, services,
WindowServer and shell tests pass on Linux and in the jail; the collision test
fails when the sources aren't
first moved above the target range. `tools/smoke/session.sh` passes on Linux
and in the jail, with `oto-shellprobe` as the process that binds
`otorongo-shell-v1` and claims `com.otorongo.shellprobe`.

**S1 exit:** a real session (`loginwindow --autologin --headless`, real
`bootstrapd` and WindowServer) starts one process that binds
`otorongo-shell-v1` and claims a system name, shown by a smoke run on both
hosts; S1.1–S1.5 are merged; every package's tests, the library-evolution
check and the benches pass on both hosts.

### S1 results (2026-11-29)

**S1 is done.** On the final code, on Linux (Fedora 44, Swift 6.3.1) and in the
`otorongo-ci` jail (FreeBSD 15.1 amd64, Swift 6.4.0): every package's tests,
`tools/smoke/session.sh`, `tools/check-library-evolution.sh` and
`tools/dev bench` pass. The reference scenes were not re-run; the Appearance
and AppKit goldens pass unchanged.

| # | Result |
|---|---|
| S1.1 | Done. The collision test fails when the sources aren't first moved above the target range |
| S1.2 | Done. The smoke run's `oto-shellprobe` binds `otorongo-shell-v1` and claims `com.otorongo.shellprobe` |
| S1.3 | Done. The jail found that CoreGraphics' tangent arc drew its first line twice, from two roundings of one point; fixed in CoreGraphics. Introduction versions Apple's pages didn't show are unverified, as are the raw values in `CAppKitDrawing.h` |
| S1.4 | Done. All five faults were reproduced. **Differs from SERVICES §3:** a large reply travels as an unlinked, unsealed file (runtime directory, else `/tmp`), copied by the reader, not as sealed shared memory. A host of `MenuService` must watch `waitingConnections` as well as `fd` |
| S1.5 | Done. The submenu bug was real and is fixed. The C6 hook is `Stage.expectReply`: the watched surface's next commit **with a new buffer**, to that frame's flip. It ignores whether other windows cover the surface. No bench gates it until S2 |

**Open after S1:**

- **The large-reply payload** (S1.4 against SERVICES §3 and D10). The reader
  accepts only a regular file of the stated size, at most 4 MiB, and copies
  it. But a hostile app could pass a file on a filesystem it controls whose
  reads never return, leaving a thread stuck in what will be the menu bar.
  **The owner chose sealed shared memory** (2026-11-29): S2.1.
- **S2 entry notes for the C6 hook:** `expectReply` takes an existing surface,
  but a menu is a popup made after the click, so S2 must arm it when the popup
  appears, with the click's time; only the main display's reply samples are
  read (`Server.replyLatency`); the allocation bench never runs with the watch
  armed.
- **Layer-surface popups:** the unconstrain fix covers a layer-surface root,
  the bar's own case, but no test uses one. S2.

- **`NSAffineTransform` order.** On Linux's Foundation, `translateX(by:10,
  yBy:2)` then `scale(by:2)` maps (3,3) to (26,10), applying the translation to
  the point first. Whether Apple's does is unverified; if it gives (16,8),
  ported drawing code that composes transforms draws elsewhere. Waits for a
  Mac run.
- **`NSImage(cgImage:size:)`** is SPI; Apple dates it 10.6.
- **If `bootstrapd` dies**, `MenuService.serviceReadable` ignores the closed
  connection, so a watch on it would probably spin (reported, not tested). S2.
- **Test headroom:** two integration tests took 0.96–0.99 s in the jail
  against the one-second rule (`hoveringAnyLightShowsAllThreeSymbols`,
  `aPressedLightIsDarker`). Split them before S2 adds integration tests.

## 11. Stage S2: the menu bar

The owner started S2 on 2026-11-29, with S1's recommendation (sealed shared
memory). The other choices marked **Proposed** below are the lead's and are
reported at the stage boundary.

| # | Item | Done when |
|---|---|---|
| S2.0 | **Test headroom.** Split `hoveringAnyLightShowsAllThreeSymbols` and `aPressedLightIsDarker` | Every test in the jail well under a second |
| S2.1 | **Sealed payload.** A large menu reply is a sealed anonymous memory object. The reader requires the seals (`F_GET_SEALS`: no write, grow or shrink) and refuses anything else, with no fallback to a file. SERVICES §3 describes the result | The probe shows create, seal, pass and check on both hosts; tests refuse an unsealed object and a regular file |
| S2.2 | **A thin slice** (lead): one AppKit window as a layer surface on the privileged connection, with one grabbed popup. It fixes the seam: a private layer-window SPI on `NSWindow`, and a menu anchor on a layer window | A test under our WindowServer on both hosts maps both and clicks in the popup |
| S2.3 | **Client pieces:** an `otorongo-shell-v1` client in `WaylandClient`; bar menu tracking, offscreen | Unit tests; the live tests rerun by the lead after merging |
| S2.4 | **WindowServer** (lead). Keyboard back after a bar menu (failing test first); a popup on a layer-surface root slides to the display edge; **front application with no window** (D6's front half) | Tests |
| S2.5 | **SystemUIServer**: a new product of `otorongo-shell`, an AppKit app, both shell client and service | In a session, the front app's menus show, open and act |
| S2.6 | **Extras**: clock and volume, out of process (P4.0d) | Both drawn by the bar from a helper's messages; a dead helper removes only its item |
| S2.7 | **Hide.** Reproduce the split between `NSApp.hide` and the shell's hide first. If real, an app asks the server (⌘H is handled in the app, and `otorongo-shell-v1` is privileged) | A failing test, then the fix; or the item is struck |
| S2.8 | **C6 gate** for menu open, and the benches' 2σ gates (below) | `tools/dev bench` in the jail fails when it is broken |
| S2.9 | **References** | §8's records for the bar and an open menu |

**S2.0 and S2.1 done (2026-11-29).** Every package's tests pass in the jail;
the slowest test there takes 0.72 s. The payload, platform, IPC, services,
AppKit and integration tests also pass on Linux. A probe on both hosts showed
that sealed memory can't be written, shrunk or grown, and that the check holds
after the descriptor is passed. An ordinary file fails it on both: Linux
reports only `F_SEAL_SEAL`, FreeBSD an error. S1's descriptor collision test
turned out to depend on which numbers other tests held, and now runs in its
own helper process.

**S2.2 done (2026-11-29).** `LayerWindow` in `WaylandClient`, popups on a
window or a layer surface, and the private `NSWindow._layerPlacement`. A test
app on the shell's connection (`WAYLAND_SOCKET`) shows a strip across the top
of the screen; a press opens a menu below it, and a click in the menu chooses.
Every package's tests pass on Linux and in the jail, as do the session smoke
run (both) and the library-evolution check (jail). The benches weren't run:
the WindowServer is unchanged since S1. For S2.5:

- The bar's views must accept first clicks: a borderless window can't be key,
  and AppKit drops other presses on such a window. That Cocoa does the same is
  from memory, **unverified**.
- A shell app's `NSScreen` still reports the 1024×768 fallback.
- A layer-surface window ignores `setFrame`'s size changes after it is made.
- **Sliding between titles works** (tested): the strip hears the pointer under
  a popup's grab, and a second popup opens and grabs with no new press.
- **Press, drag and release works** (fixed after S2.2). The release was
  lost in our WindowServer: wlroots forgets the held buttons when
  `wlr_seat_pointer_notify_enter` moves the focus (read in 0.20.2's
  `wlr_seat_pointer.c`, MIT), then ignores their release. We also kept no
  implicit grab. Now, while a button is down, the pressed surface keeps the
  pointer. Under a popup's grab the focus moves among that client's surfaces
  without losing the button. Every button goes to that client, over a frame
  or nothing too, which fixes a release lost over a window frame. Tested in
  the WindowServer and with the strip: drag to an item, across two titles, off
  the menu to dismiss it, and off the strip with no menu.
- **Marks:** `MenuTracker` draws a check for `.on` and for its one `checked`
  item, and **nothing for `.mixed`**. That is S2.3's menu work; `full` shows no
  marks, so they take the §5 route.
- `LayerWindow` can't publish a menu address, which the desktop's menus will
  need (ADE's layer surface could).

**The shell protocol stays at version 1 in S2** (settled before S2.4).

- A front application with no window needs no new message: `focused` already
  carries the number, the app id and the menu address. The WindowServer
  remembers the last two for each application. The application's name comes
  from the menu model (`MenuBarModel.appName`); with no menus the bar derives
  it from the app id.
- **Proposed change to D6:** version 2 arrives in S3 with the pushed
  application and window changes, designed alongside the Dock that reads them.
- **Proposed:** only an application with a menu address stays in front when
  it has no window on screen. Others give way to the next window, as before.
  Keys go nowhere in that state, so ⌘Q doesn't work there (open). Listing
  such applications, and bringing the Finder front from the desktop, wait for
  the Dock (S3) and the desktop (S5).
- **Found by reading:** `appNumbers` and `hiddenApps` are never cleared, so a
  new client could inherit a dead one's number and hidden state. Fixed with
  the front-application work.
- **S2.7 is real, by reading** (since reproduced and fixed, below): `NSApp.hide` orders the windows out, so the
  WindowServer can't tell a hidden application from one with no windows. It
  drops out of the shell's list, and Show All can't bring it back. The fix
  is an ordinary client's request, since the shell protocol is privileged.
- **S2.3 is done by the lead, in order**, not by two forks: both pieces are
  small, and neither now waits on a protocol change.

**S2.4 done (2026-11-29).** Every package's tests, the session smoke run and
the benches pass on both hosts (one jail run of C2 missed 1 flip in 600,
within its gate; two reruns missed none), as does library evolution (jail).

- **Keys:** a layer surface with a grabbing popup has the keyboard while one
  is open, then the active window has it again. So the bar asks for no
  keyboard of its own (`.never`), and a press on it takes none from the
  application. Keys from a keyboard attached while a menu is open reach it.
- **Dismissal:** a press on a window frame while a menu is open only
  dismisses the menu. Before, the popup never heard of it.
- A menu near the right edge slides onto the display (S1's fix, now tested).
- A press on another application's content only dismisses too; before the
  fix it raised and activated that window, which never got the click. That
  Jaguar eats such a click is from memory, **unverified**.
- A lock that closes an open menu no longer leaves the bar the keyboard.
- **The front application** follows the rules above. The application's own
  next window comes first when its active one closes or is minimised.
  Hiding still moves on to another application.
- **Regression, fixed by S2.7:** an AppKit app's ⌘H left the hidden
  application in front with no window. Before, the next application came
  forward. The owner had S2 so far merged to `main` with it (2026-11-30).
- **For S2.7:** besides the request, the app needs an event, or Show All
  and the Dock would unhide it while `NSApp.isHidden` stays true.
- **Settle before S2.5:** the bar's own panels (About, Log Out) are windows
  of a shell client. Opening one ends a windowless app's turn in front, and
  closing it hands the front to the top window. **Proposed:** a shell
  client's window never takes the front from an application.
- A windowless application can't be Force Quit: that uses its windows'
  processes (S3, with the Force Quit window).

**S2.7 done (2026-11-30).** Every package's tests, the session smoke run and
the benches pass on both hosts, as does library evolution (jail). In the
jail's first bench run C1-metronome missed 2 flips of 600 and C2 missed 1,
within their gates; two reruns missed none.

- **Reproduced first,** with Currency Converter under the real WindowServer:
  after ⌘H the watcher's last event was still `focused 1
  menus.currencyconverter.…`, and its list had no applications.
- **A new protocol, `otorongo-application-v1`** (**Proposed**), offered to
  every client. It names no application: it acts on the sender's own. Binding
  it, each request (`hide`, `unhide(activate)`) and each change made by the
  shell are answered with a `hidden` event. A new interface, not a version of
  `otorongo-menu-v1`: hiding isn't about menus.
- **The WindowServer keeps the state.** The windows stay mapped. AppKit asks
  where the protocol exists, and orders its windows out elsewhere, as before.
  A joined connection is told its application's state.
- **A second bug,** found by the same test: Show All with everything hidden
  focused nothing. It now focuses the top window when nothing is in front.
- **AppKit:** `unhideWithoutActivation()` and the will/did hide and unhide
  notifications are added, spelled as Apple's pages have them. A hidden app's
  windows report `isVisible` false; Apple's page says only "visible
  onscreen", so this is **unverified** against a Mac. For a change made by
  the shell, the "will" notifications arrive after the fact.
- **Where the system can't hide,** `unhideWithoutActivation()` maps the
  windows anew, and the compositor may focus them.
- **Not done:** AppKit's `hideOtherApplications(_:)` and
  `unhideAllApplications(_:)`. They need requests that act on other
  applications, and so a rule for who may send them. The bar can do both
  through the shell protocol.
- `unhide(_:)` doesn't bring forward an application with no window on
  screen: the server focuses a window.

**S2.3 done (2026-11-30).** Every package's tests and the session smoke run
pass on both hosts, as does library evolution (jail). The benches weren't run:
the WindowServer is unchanged since S2.7.

- **The shell client** (`WaylandClient.ShellClient`) speaks version 1. A
  caller asks for it (`Display.bindShell()`), because the WindowServer leaves
  ⌘-Tab and Force Quit to any client that has bound the protocol. Tested live.
- **Generic menu pieces** (AppKit, SPI): an arrow with nowhere to go in a
  menu is handed on (`onSideways`), an open menu can be told its items changed
  (`itemsChanged()`), and a mixed item shows a dash. No reference shows one
  (`menu.mixed` in `refcheck/parts-chrome.md`).
- **`MenuBarCore`** (a new target of `otorongo-shell`, which now depends on
  AppKit): the mirror, one application's menus (`AppMenus`) and the title
  tracker (`MenuBarTracker`). The mirror lives here, not beside `MenuExport`,
  so that AppKit's interface doesn't name `OtoIPC`'s types.
- **Changes** update a menu in place while its rows are the same. A menu whose
  rows change is a new object, and if it was open it closes. Other menus,
  open or not, are left alone.
- **Not yet seen under Wayland:** the title tracker is tested offscreen only.
  S2.5 must try, live: a second popup opened by an arrow key after the button
  is up; a press on the open menu's own title while its popup has the grab;
  and press-drag-release with the tracker in place of the test strip.
- **A title that grows while its menu is open** has no more room: the menu
  keeps the size it opened with (from the code; not rendered). It happens when
  an application retitles an item as it validates (Undo), because the new
  title arrives with `changed`, just after the menu opens. For S2.5.
- **A race in an S1 test, fixed:** two login components run at once and may
  report in either order. It failed 1 run in 10, then 2 in 30, of the whole
  shell package on Linux, then none in 30. That the new tests' load brought it
  out is inferred. Start order is now checked in the supervisor's journal.
- **Unverified against Jaguar:** the arrows going round the ends, a menu
  opened by one having nothing highlighted, a press on the open title closing
  it, and → on a plain row of a submenu doing nothing (it may go to the next
  title).
- **Silent failures:** a refused or failed choice does nothing, with no beep.
  After a failed description the bar asks again only when a menu opens with
  none known, or on the next change. A subscription that fails means changes
  go unheard until another application comes to the front.
- **A dead application's subscription** is cancelled when it ends. On Linux,
  libdispatch reported the ended connection once even when it stayed watched,
  so the test asks for the cancel rather than counting wake-ups.
- **S2.5 must handle ⌘-Tab.** Once the bar binds the shell protocol, the
  WindowServer stops cycling applications itself and sends
  `switch_applications`. The switcher is S3's. **Proposed:** until then the
  bar activates the next application in `list` (front to back) itself;
  otherwise ⌘-Tab does nothing in a session with a bar.

**The benches' gates (owner, 2026-11-30), for S2.8** (built; below). Load tests don't run on
the shared Linux box. "We should gate tests like this on being 2 standard
deviations off typical prior runs."

- **History:** until now there was none from the jail: each `tools/dev
  freebsd` sync overwrote its `bench/` with the Linux box's files. The sync
  now excludes `bench/*.txt`, and a jail result survived the next sync. Every
  valid jail run counts, misses included; no rerunning until clean.
- **To settle (the owner's), with recommendations.** *Add or replace* the
  absolute limits of P2.0a: add 2σ and keep them as a backstop, allocations
  staying at exactly 0. *Counts:* missed flips are nearly always 0, so their
  spread is about 0 and one miss would fail: require a minimum history and
  treat the spread as at least 1 flip; the rule suits composite cost and the
  C6 time better. *False alarms:* a one-sided 2σ gate fails a healthy build
  about once in 40 runs per figure (for normally spread figures): rerun once
  before failing.

**S2.5 done (2026-11-30).** On both hosts every package's tests and the
session smoke run pass, as does library evolution (jail). Benches: all three
jail runs on the final WindowServer passed (C2 missed none; one C1-metronome
run missed 2 of 600). On the Linux box one run passed, then one failed C2
with an empty WindowServer report though it exited 0, one left no result, and
one passed. **Those two aren't explained**; the kernel log, as far as an
ordinary user sees it, shows nothing then. The box was out of swap and shared
with other work, and the owner ruled that load tests there don't make sense.
A later jail run also passed with no misses.

- **What it is:** `SystemUIServer` (a new product of `otorongo-shell`) over
  `MenuBarCore`. It exits if it can't be the bar. It claims
  `com.otorongo.SystemUIServer` and serves nothing on it yet (S2.6; the watch
  on a dead `bootstrapd` connection is S2.6's too). The smoke run starts it
  under `loginwindow`, hides the application from the bar, and logs out
  through the bar.
- **Live,** over Currency Converter: S2.3's three untried behaviours work (an
  arrow's popup with the button up, a press on the open title, and
  press-drag-release).
- **A bug found live, fixed:** between two of the bar's menus the keyboard
  went back to the application, so keys typed then landed in it. The
  WindowServer now decides after handling every request received, and
  WaylandClient sends a popup's end together with what follows.
- **Shell windows and the front** (**Proposed**): a shell client's window has
  the keyboard but is never the front application; the one behind stays,
  windowless or not. Hide Others leaves it alone.
- **⌘-Tab** (**Proposed**): the bar brings the next listed application
  forward until S3 (tested live). ⌥⌘-Esc does nothing until S3's Force Quit window.
- **System menu:** the mark is the theme's placeholder (P4.0e). Only About
  This Computer and Log Out are enabled. Its items and the Log Out wording
  are from memory, **unverified**.
- **Title geometry** is measured from `empty` and `full` (METRICS.md) and not
  yet judged (S2.9). The bar has been seen only in drawing tests: no
  screenshot has been compared.
- **Seen, not changed:** AppKit calls a new window key as it orders it in,
  then not, then key again when the WindowServer gives it the keyboard. A key
  typed before that goes to the previous window.
- **Test time:** the slowest live bar test took 0.89 s in five full jail runs
  (up to 1.03 s before the two processes were started together), so there is
  little headroom.
- A shell app's `NSScreen` still reports the 1024×768 fallback, and
  `LayerWindow` still publishes no menu address. The bar needs neither.

**S2.6 done (2026-11-30),** on `phase4/s2-extras`. Every package's tests
(621 in the jail) and the session smoke run pass on both hosts, as does
library evolution (jail). The WindowServer didn't change.

- **Protocol** (`OtoIPC.MenuExtraWire`): a helper sends its item whole (order,
  title or pictures, MenuWire menu) on a connection it holds to the bar's
  service; the bar sends back the chosen verb. The item goes with the
  connection. Any process of the same user may add one (at most 16).
- **Helpers:** `oto-menuextra-clock` and `-volume`, which `SystemUIServer`
  starts from beside itself (`OTO_MENUBAR_EXTRAS` overrides). A dead one is
  not restarted (S3, `lsd`).
- **A dead name service** is no longer watched. It can end as a reset as well
  as a close, which a test showed.
- **Volume:** read through `/dev/mixer`'s OSS request, not libmixer. **Not run
  against a real mixer:** the jail has none, so on FreeBSD it is compiled
  only, and on Linux there is no item.
- **Deviations:** the volume menu offers five steps where Jaguar has a slider
  (an item's menu can't hold one). The pictures are at 1× only. The clock
  menu's items are from memory, **unverified**, and only the date is real.
- Position and spacing are measured from `empty` (S2.9 judges them).

**S2.8 done (2026-11-30).** In the jail on `433d505`: every package's tests
(632), the session smoke run, library evolution and the benches pass. On
Linux every test passes (no benches there, by the owner's ruling).

- **C6** (bench `otorongo-shell`): the real bar in a real session at 60 Hz
  under C2's load, 14 opens of the system menu. Gated: every press gives a
  sample, p99 (here the worst) at most 2 frames, and 2σ on the p99 in ms.
  Two passing runs on committed code: p99 2 frames, 20.1 and 19.7 ms (median
  10.6 and 11.8). **Shown to fail:** a 40 ms sleep in the bar gave 4 frames,
  61 ms; with arming removed, no menu was timed.
- **The watch** is armed on a bar popup's first commit with the press or key
  the seat saw, once: a menu reached by pointing gives no sample (tested). The
  alloc bench runs once with it armed: 0 allocations of our own.
- **2σ** (`tools/bench/gate.sh`; the three choices in it are **Proposed**, as
  put above): added beside P2.0a's limits; at least 8 earlier runs from
  committed trees, spread at least 1 flip (or 5–10 % for times), one rerun.
  **It gates nothing yet:** the jail has under 8 runs.
- **What C6 found,** in the order found:
  1. **The WindowServer sent replies and input only at the end of a frame.**
     While it waited for the next frame it handled requests and queued the
     answers, so each round trip could cost a frame. It now flushes after
     every dispatch (a test without frames fails otherwise). This took the
     first sample from 41 ms and the median to about 14 ms.
  2. **On FreeBSD, Foundation's waiting run loop spins.** Measured with `ps`
     on swift6 6.4.0, FreeBSD 15.1: a Foundation program with one repeating
     timer in `run(mode:before:)` uses a whole processor; `truss` shows one
     thread calling `ppoll` and `kevent` with zero timeouts. So every idle
     AppKit app used a processor (the bar and Currency Converter measured so;
     probably since Phase 3, **not checked** on older commits). Linux idles.
     The spinning loop also took up to 30 ms (once 202) to run work another
     thread handed it, which was the rest of C6's tail.
  3. **libdispatch timers spin there too.** A C program shows that FreeBSD
     measures `kqueue`'s `NOTE_ABSTIME` against the time of day: an
     uptime-based deadline fires at once. The apps' `truss` showed an uptime
     deadline armed that way. That libdispatch's is the call, and that this is
     the whole cause for its timers, is **inferred**.
- **Fixed in AppKit** (**Proposed**, an amendment to P3.1's run-loop
  decision): on FreeBSD `NSApplication` waits in `poll(2)` on the Wayland
  descriptor, at most 10 ms, and gives the run loop only non-blocking passes
  (`RunLoopWait.swift`). Timers, main-queue blocks and main-actor tasks run
  (spiked first, then tested). Linux is unchanged. `MenuClient`'s deadline no
  longer uses `asyncAfter`. A live test fails if the idle bar spins.
- **Left:** an application's own `DispatchQueue.asyncAfter` or timer source
  still keeps a processor busy on FreeBSD until it fires, as does a test or
  tool that waits in Foundation's loop. **The toolchain bugs are not reported
  upstream** (that is the owner's to decide).
- **Mistake worth keeping:** several probes reported "no CPU used" because
  `Timer(timeInterval:repeats:block:)` fires at once on this Foundation, as
  HANDOFF §6 already said. Only figures from `ps` were used above.

**Cocoa compatibility (the Fable review, `reviews/2026-11-30-cocoa-compatibility.md`),
2026-11-30.** Done, each declaration checked again on Apple's page: `NSWindow`'s
`becomeKey()` family and `NSView.isMousePoint`; `NSMenu.index(of:) -> Int`;
`NSWindow.backgroundColor: NSColor!` (unset reads as a grey stand-in and still
draws pinstripe); settable `NSMenu.items`, `NSView.subviews` and
`NSMenuItem.menu`; non-Apple names made SPI; a window closed but not released
works again; `@MainActor` on the delegate protocols' methods, except
`NSApplicationDelegate`'s. **Left of its "must change now":** raise and
activate for a window already on screen; the activation API with an `active`
event and `activate` request in `otorongo-application-v1`;
`NSApplicationDelegate.main()` and that protocol's isolation; Hide Others and
Show All from an app; the extras wire's click, about-to-open and length;
MenuWire's item image and about-to-open with `NSMenu.delegate`.

**S2.9 done (2026-11-30).** `oto-barshot` draws the real bar and
`MenuTracker`, offscreen, with a reference's menus.

- **Pass,** text in the substitute font masked: `menubar-live@empty`,
  `menubar-title-live@full`, `menu-open-live@full`. Each record lists its
  other masks. These are offscreen renders of the bar's own code, **not
  captures of a running session**.
- **Fitted to the references:** titles 9 px before and 11 after their text
  (each title's ink starts within 2 px of `empty`); 12 px, not 24, between a
  menu's longest title and its key column, which makes `full`'s menu 205 px.
- **The `menubar` record** was re-examined: `empty` and `full` agree on screen
  corners of 6 px, so the part was wrong at 4. It now passes both.
- The 23 saved scenes that need no WindowServer pass.
- **The system menu:** `refcheck/system-menu.md`, composed (§5 step 3). Step 1,
  a second Jaguar source, **was not searched**.

**S2 exit (2026-11-30):** met. In a real session on both hosts (the smoke
run) `SystemUIServer` shows the front application's menus, a menu opens and
its command acts, and the clock shows; C6 passes in the jail (on Linux no
benches run, by the owner's ruling); the bar and an open menu pass their
reference checks; the system menu has its §5 record. Final state: 632 tests
in the jail, the slowest 0.87 s but for the idle-bar test, which one run took
1.02 s before it was shortened (then at most 0.84 s in four); the smoke run
on both; library evolution and the benches in the jail. **Open at exit:** the
owner's system menu mark (P4.0e); every item marked **Proposed** above.

**How the bar works.**

- *Bridging.* MenuWire gives models; `MenuTracker` takes an `NSMenu`. The bar
  mirrors each model into an `NSMenu` with `autoenablesItems` off, whose
  items send their verb back. Marks and enablement are item properties the
  tracker reads when it draws, so a late validation needs only a redraw; a
  changed structure rebuilds the mirror. Titles are walked by a bar tracker
  above `MenuTracker`: while a menu is open, hovering another title or ← / →
  opens its neighbour.
- *Opening.* A menu opens at once from what the bar already has. Validation is
  sent as it opens and redraws the rows when it answers. Nothing in the bar
  waits for an app: all calls are `MenuClient.begin…`. Tested against an app
  that never answers, while the bar holds the keyboard.
- *The reply hook.* The WindowServer arms `Stage.expectReply` **when a popup
  whose root is a layer surface is created**, with the time of the press the
  seat saw. At map is too late: the map commit is the reply. A test proves
  the sample is the popup's first content.
- *No front app, or no menu address.* **Proposed:** the system menu and the
  application's name in bold, nothing else. With no application in front the
  name is "Finder"; its menus arrive with it in S5.
- *Apple menu.* **Proposed:** the system menu's mark is a placeholder until
  the owner supplies one (P4.0e). **Log Out…** works, through a small titled
  confirmation panel (AppKit can't draw Jaguar's borderless alert yet; a
  recorded deviation). **About This Computer** shows the panel verified in
  Phase 3. Everything else is disabled (D13).
- *Extras.* **Proposed:** a private protocol in `OtoIPC` (image or title, and
  a MenuWire menu). Public `NSStatusItem` waits until an app needs it. Volume
  is fed by `mixer(3)`; Linux has none, so the item isn't drawn there, and
  tests use a fake feed.
- *C6.* **Proposed:** p99 within 2 frames from the press to the flip showing
  the menu's first content (ADE's definition), **at 60 Hz**, the common
  display rate, under C2's hostile load, with the measured time also
  reported. The allocation bench runs once with the watch armed.

**Also in S2** (from §4, §10): the `menubar` record is re-examined against
`empty` and `full`, and if both disagree with our corners the part is fixed
rather than cited; a watch on a dead `bootstrapd` connection must not spin.

**Not in S2:** ⌘-Tab, Force Quit and pushed application events (S3); the
in-window menu strip (S6).

**S2 exit:** in a real session on both hosts, SystemUIServer shows the front
app's menus in the bar, a menu opens and its command acts, the clock shows,
and the C6 gate passes; the bar and an open menu pass their reference checks,
and the Apple menu has its §5 record.

## 12. Stages S3–S6: work items

**The owner accepted the choices marked Proposed, 2026-11-30** ("This is
fine. Can be reworked later if need be"): those of §11 and of this section so
far, among them who may come to the front, pushed whole listings and a
bundle's executable in `Contents/FreeBSD`. Choices made after that date are
Proposed again.

Written 2026-11-30, after S2. Sizes and orders are the lead's and may change
as a stage starts; choices marked **Proposed** are reported at its exit.
Every item with new public AppKit API checks each declaration on Apple's
pages, and each stage's new API is reviewed (Fable) before it merges.

**Proving the phase's exit** (§1). GTK programs found, 2026-11-30: the jail
has `geany`, `gtk3-demo`, `gtk3-widget-factory`, `gtk4-demo` and `foot`;
the Linux box has `zenity`, Firefox, `foot` and `wl-copy`. No packages are
added.

| Exit clause | Proof |
|---|---|
| Log in | The smoke run: `loginwindow --autologin --headless` with the real shell, both hosts |
| Launch from the Dock, native and GTK | Smoke: a click on a Dock icon starts a native app and a GTK one (jail: `geany`), seen in the shell's list: **met, 2026-11-30**. Tests drive the Dock with stand-ins |
| Browse in Finder | Smoke: open a folder from the desktop, go down and back. Tests of the views offscreen |
| Copy and paste, native ↔ GTK | Smoke, both ways, with a GTK app (jail: `geany`): **met for text, 2026-11-30**; `pbs` against a real WindowServer with data-control clients (S4.2): met; the C data-device clients a GTK app would be: only `geany` itself, in the smoke run |
| GTK menus in the bar | S6: smoke with `geany`, its menus shown and used from the bar |

### S3. Dock and launching

| # | Item | Done when |
|---|---|---|
| S3.0 | **Cocoa groundwork** (the review's remaining "must change now"): an application service that doesn't need a main menu; `active` and `activate` in `otorongo-application-v1` with AppKit's activation API; raising a window already on screen; `NSApplicationDelegate.main()`; MenuWire's item image and about-to-open (`NSMenu.delegate`); the extras wire's click, about-to-open and length. Also: closed windows kept for ever, `NSPanel`'s release default, panels counted in quit-after-last-window | Tests |
| S3.1 | **Bundles:** an `.app` reader (`Info.plist`), `NSBundle` use, icons (D11) | Tests on fixtures |
| S3.2 | **`.desktop` → `.app`:** salvage `appbundles`/`appgen`'s rules, parser on bytes; `Exec` quoting and field codes per the freedesktop spec, spawned as an argv, never a shell | Tests with hostile entries |
| S3.3 | **`lsd`** (D7): indexes bundles, launches detached, no privileged display or grant inherited; serves the running applications to anyone; `open` | A test checks the child's environment and descriptors on both hosts |
| S3.4 | **Shell protocol v2** (D6): pushed application and window changes | Tests |
| S3.5 | **`NSWorkspace` and `NSRunningApplication`** (Apple's declarations) over `lsd` | Tests |
| S3.6 | **Dock:** TOP layer surface (D3) with an input region and resizing; running triangles, separator, minimised windows (D5), click to launch or activate, click-and-hold menu, magnification, `applicationDockMenu` | Reference checks (`applicationmanager-*`, `empty`, `full`); §5 for what has none |
| S3.7 | **⌘-Tab and Force Quit** in the Dock (D4); the bar's ⌘-Tab stand-in goes when the Dock binds; keys for a windowless front app | Tests; §5 records. Search once for a second Jaguar source before drawing the switcher |
| S3.8 | **C6** for ⌘-Tab and magnification: labelled samples (built with a second session for these two, leaving the menu's, and so its history, as it was) | Jail bench, shown to fail |

**S3.0, begun (2026-11-30),** on `phase4/s3-launching`; both hosts' tests
pass (637 in the jail) and the smoke run in the jail.

- **Done,** from Apple's pages: a panel is kept when closed; the last window's
  closing asks about quitting whatever panels are open; `makeKeyAndOrderFront`
  brings forward a window already on screen (xdg-activation). An activation
  token naming serial 0 was refused, so none is named before any input.
- **Who may come forward** (**Proposed**). The WindowServer granted every
  activation request, so an application behind could take the front. Now it
  must be the target's application or nothing in front, a token from the
  application in front or a shell process, or one naming an input event the
  asker was sent. Open: that event need not be recent, and
  `otorongo-application-v1`'s `unhide(activate)` still brings its sender
  forward. A second start of a running GTK app can't raise it: `lsd` gives no
  token.
- `orderFront` alone doesn't raise (Wayland can only activate).
- **Being active:** `otorongo-application-v1` version 2 adds `active`, which a
  front application with no window gets too. AppKit has `isActive`,
  `activate()`, `activate(ignoringOtherApps:)` (which can't force it) and the
  four will/did notifications and delegate methods. On another compositor the
  app is active while one of its windows is. No `deactivate()`: nothing can
  give the front away. Both hosts pass: 673 tests and the smoke run. In one
  jail run `theLightsHoverAndPress` took 1.03 s, with the build host loaded;
  three more runs took 0.24–0.27 s.
- **`NSApplicationDelegate.main()` can't be written natively:** Swift creates
  an `NSObject` subclass from its type only through a `required` initializer,
  and requiring one would break Mac source. It would need the `@Responder`
  macro to write it. **Not done.**
- **Hide Others and Show All** from an application
  (`hideOtherApplications(_:)`, `unhideAllApplications(_:)`), heard only from
  the application in front. 676 tests pass on both hosts, with the smoke run.
- **Kept closed windows** are listed only while something else holds them.
  That showed a leak: `NSResponder.nextResponder` held its target, so a window
  and its content view, and each view and its superview, kept each other for
  ever. It is `weak` now (`unowned(unsafe)` on the Mac).
- **The application service** starts at the end of launching, with a main
  menu or without one. So, as on the Mac, a launched AppKit application with
  no window stays in front. MenuWire adds `quit` and `reopen`
  (`applicationShouldHandleReopen(_:hasVisibleWindows:)`); nothing sends them
  until the Dock does. Open-files and the Dock menu come with S3.6. 679 tests
  pass on both hosts, with the smoke run.
- **Menus filled as they open** (**Proposed**): `NSMenu.delegate`
  (`menuNeedsUpdate`, `menuWillOpen`, `menuDidClose`), and MenuWire's
  `opening` and `closed`, which the bar sends. The bar can't ask before a
  submenu shows, so opening a top menu asks every submenu to update too;
  submenus get no will-open or did-close from the bar. An open menu whose rows
  change is shown anew rather than closed. 703 tests pass on both hosts.
- **Menu item images** (**Proposed**): `NSMenuItem.image`, sent over
  MenuWire fitted to 16 points at two pixels a point (a larger one is
  refused), and drawn by AppKit's menus and so the bar's, with room made only
  in menus that have one. A submenu's own item sends none. No reference shows
  a menu with pictures, so their placing is unverified. 707 tests pass on both
  hosts.
- **Extras** (**Proposed**): an item may ask for a width, up to 256 points,
  which its content is clipped to; one with no menu hears a click; one with a
  menu hears that it is about to open. `NSStatusItem` itself isn't built.
- **An application with no window** (**Proposed**) is one:
  `otorongo-application-v1` version 2 gives a client its number as it binds,
  and adds `set_menu_address` (so the Dock lists it and the shell can put it
  in front) and `activate`, heard only when nothing is in front. An app the
  Dock launches doesn't come in front of another by itself until it shows a
  window. 714 tests pass on both hosts.
- **Left of S3.0:** `NSApplicationDelegate.main()` (see above).

**S3.1–S3.3, mostly done (2026-11-30).** Both hosts pass: 661 tests in the
jail, and the smoke run on both.

- **Desktop entries** (`LaunchServicesCore`): parsed as bytes from the
  specification's pages; `Exec` becomes an argument vector, and nothing goes
  through a shell. All 286 entries on the two hosts parse (a throwaway
  check). Localized values aren't used.
- **Bundles:** the executable is in `Contents/FreeBSD` (ADR-0006, amendment
  2, accepted), because stock `Bundle.main` needs it there.
- **`lsd`** (`com.otorongo.lsd`, an ordinary service) and **`open`**
  (`.app`, `-a`, `-b`), over `LaunchWire` in `OtoIPC`. A launched application
  has no descriptor above 2 and neither `WAYLAND_SOCKET` nor
  `OTO_BOOTSTRAP_FD`; the test fails with the withholding removed. In the
  smoke run `open` starts a native application and, in the jail, `geany`,
  which becomes the bar's front application.
- **`Spawn.detached`** now returns the pid, takes a directory and variables
  to withhold, and reports a failed `exec`.
- **A fork hang, fixed (2026-11-30).** In the jail a launch could hang: the
  forked children waited for ever on the runtime linker's lock, binding a
  libc function for the first time (FreeBSD's libc, libthr and libsys bind
  lazily). Seen in the stage 5 branch's run, then reproduced on run 4 of a
  loop of the services tests; with the fix, 30 runs of that loop passed (a
  one-off check, not a test). Children now call only `_Fork` and `syscall(2)`,
  which each parent binds first (`oto_spawn.c`). All three spawn paths had
  it, so **local `main` has it too**, in the supervised and pseudo-terminal
  children it already had. `_Fork`'s own way through libc isn't ours to
  bind.
- **Left:**
  - `lsd` doesn't serve the running applications: it isn't a shell client, so
    this follows S3.4.
  - No `.app` folders are written for ports (the Finder will want them, S5).
  - Foreign icons (D11) aren't looked up (the Dock, S3.6).
  - `open file` with no application, and document types, wait for S5.
  - A bundle gets its files as arguments; AppKit doesn't yet read them.
  - The index is read again when a look-up fails, not watched.

**S3.4, done (2026-11-30).** `otorongo-shell-v1` version 2 adds `watch`: the
whole listing is pushed at once and after each change, ended by `changed`,
with changes that come together sent as one. A pushed listing also names an
application with no window that has menus; `list` is as in version 1.
`ShellClient.watch` is the client's side. Version 1 binders are unaffected.
Both hosts pass: 667 tests, and the smoke run.

- **Proposed, with D6:** whole listings rather than per-change events, so a
  client keeps no state to get out of step.
- **Left out of a pushed listing:** the shell's own processes. A test showed
  the menu bar's windows listed as an application. **The Finder** will need to
  be listed even if it is a shell process (S5).
- **To decide before S3.5:** who matches `lsd`'s launches to the
  WindowServer's applications. `lsd` is an ordinary service and can't bind
  the shell protocol; making it a shell service is one choice. A launcher
  script that forks gives a process id other than the one `lsd` has.
- **Before the Dock uses `lsd`:** it serves one client at a time, so a silent
  one delays a launch by its 2 s timeout.
- **Not sent:** a change of stacking order alone (`focused` tells of the
  front).
- The Dock (S3.6) is the first reader. The protocol still has no icon,
  bundle path, polite quit, attention state or minimise target (§5).

**S3.6, begun (2026-11-30): a click on the Dock starts native and GTK
applications.** In the jail's smoke run a click on a tile starts the
converter, another starts `geany`, and the Dock marks each running; the Linux
run does the native half. 694 tests pass on both hosts.

- **The Dock** (`DockCore`, `Dock`): a layer surface the size of its shelf at
  the bottom, an exclusive zone of its height, resized as tiles come and go.
  Kept applications (`persistent-apps` in `org.otorongo.dock`), then the
  running ones, the separator and the Trash. A click starts one, or activates
  it and sends it `reopen`. Calls to `lsd` and applications are made off the
  main thread, and `lsd` is waited for, 5 s at most, at login.
- **Which application is running** is `lsd`'s answer about the process
  (`identify`), by its program: never by app id.
- **For it:** `lsd` matches processes; the shell can activate an application
  with no window; layer surfaces take a new size.
- **Fable's second review** of the new API:
  [reviews/2026-11-30-cocoa-compatibility-2.md](reviews/2026-11-30-cocoa-compatibility-2.md),
  with each finding's state. Its A1, A3, A4 and the never-shown window are
  fixed; 698 tests pass on both hosts.
- **Reference checks,** with `oto-dockshot`: `dock-live` and
  `dock-separator-live` pass against `empty` and `full` (records in
  `refcheck/`). Icons are masked, and each is drawn over a flat colour, since
  the desktop picture varies. `full` gave the shrinking rule: 12 pixels free
  at each side, the shelf 11 higher than a tile; its 13 running marks are
  tested to the pixel. The check found the `dock.shelf` part wrong: its
  outline darkened the whole shelf (ΔE 1.95, now 0.00). `applicationmanager-1`
  and `-2` weren't compared. The exclusive zone stays 75 when the Dock
  shrinks.
- **The tile menu** (**Proposed**): held down half a second, or the other
  button: its windows, Keep in or Remove from Dock (remembered), and Quit or
  Open. Quit asks an application with a service, and sends one without
  `SIGTERM`. In the smoke run it quits the converter. Composed, not verified
  ([refcheck/dock-menu.md](../refcheck/dock-menu.md)). 705 tests pass on both
  hosts, with the smoke run.
- **⌘-Tab** (S3.7's first half, **Proposed**): shell protocol 2 adds
  `take_switching` and `switch_ended`; the Dock moves a highlight along its
  running icons and activates on ⌘'s release; Esc calls it off. The bar's
  stand-in is gone. Composed ([refcheck/command-tab.md](../refcheck/command-tab.md)).
- **Keys for a front application with no window** (**Proposed**, as Fable's
  first review suggested): no client has the keyboard, so the WindowServer
  sends ⌘ keys to the shell that takes them (`take_key_equivalents`), and the
  bar chooses the mirrored item with that equivalent. In the smoke run, ⌘M then
  ⌘Q quits the converter on both hosts. 717 tests pass on both. Keys without ⌘
  go to nobody. The bar goes by what it last heard of enablement; the
  application validates again as it performs.
  **Left of S3.7:** Force Quit.
- **Minimised windows** each have a tile after the separator, with their
  application's icon (D5: no thumbnails until Phase 6), which a click
  restores. In the smoke run the converter's window goes down, back and down
  again. 719 tests pass on both hosts.
- **Labels** (composed, [refcheck/dock-label.md](../refcheck/dock-label.md)):
  the name of the tile under the pointer, or the one ⌘-Tab has come to, over
  it. The surface is 30 points taller than the shelf, with an input region of
  the shelf alone; a WindowServer test has a click above the region reach the
  window below. 721 tests pass on both hosts.
- **Not done, so S3.6 isn't:** no magnification, launch bounce,
  `applicationDockMenu` or dragging; the Trash does nothing; ports' icons are
  used only where their entry names a file; there is no Finder tile.

**S3's scope, settled for its merge (2026-11-30, Proposed).** Its exit,
launch from the Dock, native and GTK, is met. Moved:

| What | To |
|---|---|
| Dock magnification, and S3.8 (C6 for ⌘-Tab and magnification) | A follow-up right after the merge, on a branch from `main` |
| The Force Quit window (needs a list view) | S5, after S5.3 |
| The Trash and the Finder tile | S5.6 |
| S3.5 (`NSWorkspace`, `NSRunningApplication`, and `lsd` serving what runs) | S5.5, which already lists a `NSWorkspace` subset |
| The launch bounce, dragging tiles, `applicationDockMenu`, `NSApplicationDelegate.main()` | Out of the phase's stages; recorded as open |

The §5 searches for a second Jaguar source (system menu, Dock menu and labels,
⌘-Tab) don't block: the fetch tool couldn't open the pages it was given. A
source for them is on HANDOFF's list for the owner.

**Before the merge:** the jail bench (C1, allocations, C2 and C6 pass; its
allocation run now watches the client that draws, having once watched a
still one and measured nothing); composite cost is that of `main` measured the
same day (p99 headless 31 µs against `main`'s 34; the 5.7 µs of S2's run
isn't reproduced by `main` either). The seven live reference records pass
again. Fable's third review:
[reviews/2026-11-30-cocoa-compatibility-3.md](reviews/2026-11-30-cocoa-compatibility-3.md).

**Magnification, built (2026-11-30)** on `phase4/s3-followup`, after S3's
merge.

- **First, icons as bitmaps:** drawing every theme icon afresh took 21.7 ms
  for `full`'s 23 tiles in the jail (release build); as bitmaps 0.30 ms.
- **Magnified** (**Proposed** throughout,
  [refcheck/dock-magnification.md](../refcheck/dock-magnification.md)): the
  tile under the pointer grows, its neighbours less, the shelf spreading to
  hold them. A Dock with no room is shrunk and moved to fit, laid out for the
  point that comes to lie under the pointer; a test crosses a full Dock and
  finds every tile in turn, the one under the pointer the largest, none off
  the display. The surface is sized once for the largest state, and takes the
  pointer above the shelf only while the pointer is on the Dock.
- `magnification` and `largesize` in `org.otorongo.dock`; off by default.
- With the pointer sweeping `full`'s tiles in the jail: 2.9 ms median, 3.2 ms
  p99 a redraw.
- **Found on the way:** a pointer that arrived on a surface and didn't move
  got no magnification and no label, since AppKit hears only "entered".
- The jail and Linux smoke runs keep magnification on: tiles are clicked, and
  Quit chosen from a menu over a grown tile. 726 tests pass on both hosts, and
  the Dock's four reference records.
- **Not done:** no animation as tiles grow.

**S3.8, built (2026-11-30).**

- Each reply the WindowServer times has a kind: menu, switch, pointer. The
  menu's report lines and history are as they were.
- **Armed:** for ⌘-Tab, when the key is sent to the shell that draws the
  switcher, timed from the key; for the pointer, on motion over a layer surface
  named `dock`. Motion keeps the first unanswered one's time and takes no wait
  from a key or a press.
- **The session:** the real Dock, magnifying, with lsd, two presenting
  applications and C2's load: 12 Tabs with ⌘ held, ended by Esc, then 20
  pointer places. Every one gives a sample.
- **In the jail:** p99 2 frames for both (⌘-Tab 19.09 ms, pointer 19.22 ms;
  medians about 10 ms). The whole lane took 22 of its 30 s.
- **The samples are the Dock's answers:** under the load it committed nothing
  for an idle second; with each answer delayed 40 ms in a trial run, the
  fastest samples rose from about 4 ms to 45.5 ms (⌘-Tab) and 44.1 ms
  (pointer), 4 frames at p99, and both gates failed.
- `oto-vkeyboard` gained `h MASK`, to hold ⌘ across key presses.
- **Lane headroom is small:** about 8 s of 30 remain. Once the new figures are
  gated, a 2σ rerun of both shell sessions (about 11 s) would fail the lane on
  time. Shorten the Dock's session, or another bench, before adding one.

### S4. Pasteboard and services

| # | Item | Done when |
|---|---|---|
| S4.0 | Try first whether the existing Wayland selection carries text native ↔ GTK once AppKit uses `WaylandClient`'s clipboard (§5) | Measured, recorded |
| S4.1 | **`NSPasteboard`** (Apple's shape; raw values Apple's; synchronous and usable off the main thread; own promises answered in process). Spike `as? [URL]` first | Tests |
| S4.2 | **`pbs`** (D8, P4.0c): `ext-data-control` client on the privileged socket, lazy data, caps | Tests with C clients, hostile and stalled peers |
| S4.3 | **`notifyd`** and `DistributedNotificationCenter` (D9) | Tests |
| S4.4 | On-demand start in `bootstrapd` | Tests |

**S4.0, measured (2026-11-30): text goes both ways between a native app and
GTK** with only `AppKit`'s fields using the Wayland selection, through the
window backend. The jail's smoke run does it with `geany` every time: 37.5
copied from CurrencyConverter is pasted into `geany` and saved, and `geany`'s
42 is pasted back and converted. Once, by hand, it also worked with `copy:`
and `paste:` sent over MenuWire (`otomenu`), as the bar sends them; no click
on the bar was made. The Linux smoke run has no GTK step. 682 tests pass on
both hosts.

- **Against a peer:** validating Paste reads nothing; a read gives up on an
  owner silent for 1 s or past 16 MB; writing is on a thread of its own, with
  `SIGPIPE` blocked there.
- **Left to S4.2:** what an app copied goes when it quits. A copy the server
  refused (no valid input serial) would still be believed by the app; not seen
  in the runs. A paste blocks the app while the owner sends.
- **Left to S4.1:** `NSPasteboard`; text is all there is.

**S4.1, built (2026-11-30)** on `phase4/s4-pasteboard`, and reviewed by Fable
before its merge ([reviews/2026-11-30-pasteboard.md](reviews/2026-11-30-pasteboard.md):
four must-fix findings, fixed; its table and limits).

- **`NSPasteboard`**, `NSPasteboardItem` and the writing, reading, item
  provider and type owner protocols, bound to no actor. A name's handles share
  one board under one lock, never held while calling out; this process's own
  data, promises included, is answered here.
- **Beyond the process** the general pasteboard is the Wayland selection,
  behind `PasteboardSystem`, which `pbs` (S4.2) will implement instead. Types
  and MIME names, and `text/uri-list` (parsed as bytes), are in `OtoIPC`'s
  `PasteboardWire` for `pbs` to share. A read off the main thread asks the main
  thread for the pipe and gives up after 1 s.
- **Spiked on both hosts:** `as? [URL]` and `as? [String]` work on what
  `readObjects` returns. A retrofitted `NSURL` can't satisfy
  `NSPasteboardReading`'s initializer, so `NSString` and `NSURL` are read by
  the pasteboard and don't conform; classes of an app's own do, as on a Mac.
- **Proposed:** the types' raw values (Apple's pages give none; these are the
  uniform type identifiers their type pages give), the option sets' values,
  the raw values of `NSPasteboard.Name` and `ReadingOptionKey` (none given
  either), and what an `NSURL` writes.
- **Not there:** `NSImage` on a pasteboard; `writingOptions` (everything an
  object writes is asked for at once); the Find, font and ruler pasteboards
  beyond one process.
- **Left to S4.2:** what an app copied goes when it quits; named pasteboards
  stay in the process; `changeCount` is each process's own, and also rises
  when the compositor sends the same selection again (on regaining the
  keyboard). A copy the server refuses is believed by the app until another
  selection is heard of.
- **A FreeBSD fault found by the smoke run**, which failed every time with
  this change and passed three times without it: with a paste request waiting
  on the connection, `WaylandBackendProvider`'s read source didn't fire until
  other events came 1.4 s later, while AppKit's own wait saw the descriptor
  readable every time round. `geany` got nothing. AppKit's wait now reads the
  window system's input itself. Why the source didn't fire is not known, nor
  why this change brought it out. With the fix the run passed three times in a
  row. A test covers the wait's part.
- Checks, after the review's fixes: 745 tests on both hosts and the smoke runs
  (three in a row in the jail, and again with a second native copy added), text copied both ways
  with `geany` in the jail. URL and other types between programs are tested
  against a stand-in, not a GTK app.
- **The jail bench, since the wait loop changed.** On a build host with other
  work on it, three lane runs failed or didn't finish before one passed: the
  menu's 2σ gate twice over (23.6 and 25.8 ms, still 2 frames); a run that ran
  past 10 minutes, mostly building; and a run that timed 13 of 14 menus. Old
  and new code in turn, 12 menu sessions each, none failing: median of the
  medians 13.4 ms old, 10.8 ms new; of the p99s 22.0 and 19.2. So the change
  doesn't slow the shell's replies; why one menu went untimed is not known. The
  last run passed everything (menu p99 22.6 ms, ⌘-Tab 20.7, pointer 20.3).
  The slow runs are in the host's history, which widened the menu's limit from
  22.0 to 25.0 ms.

**S4.2, built (2026-11-30)** on `phase4/s4-pbs`: `pbs`, for the general
pasteboard.

- **WindowServer:** `ext-data-control` on the privileged socket alone (it
  reads and sets the selection with no window and no input). `loginwindow`
  starts `pbs` as a shell process and the service `com.otorongo.pbs`, before
  the bar and the Dock.
- **`pbs`** (`otorongo-services`): the rules (`PasteboardCore`, no I/O), its
  own transfers, and one `poll(2)` loop with every descriptor non-blocking and
  no threads, timers or dispatch sources. It hands a reader's pipe to whoever
  has the data; what it writes itself is only its copy. A client that takes no
  message is dropped.
- **What outlives its owner:** another program's selection is read as it is
  made and put back when the selection goes empty; an application of ours
  keeps its promises while it runs and gives them over in `terminate`.
- **AppKit:** with `pbs`, the general pasteboard goes through it
  (`PbsPasteboard`) and not the Wayland selection; the change count is `pbs`'s,
  shared by all; what there is, is pushed, so asking it calls nothing. A copy
  needs no input serial any more. Without `pbs`, or when it goes or says
  nothing for 1 s, the Wayland selection as in S4.1.
- **Proposed:** that any process of the user's can read and set the pasteboard
  through `pbs` without the keyboard, which is what the privileged socket
  withholds on the Wayland side (a Mac's pasteboard server does allow it); that
  an app which has fallen back doesn't return to `pbs`; holding an emptied
  selection back 20 ms, so that a copy is one change of selection; the caps (16
  MB a type, 64 MB in all, 64 types, 64 transfers, 32 named pasteboards; a transfer gives up after 5 s of nothing or 30 s in all; a
  quitting app has 2 s to give); putting a copy back when another program
  empties the selection, which can't be told from its quitting; and not
  keeping what a password manager marks (`x-kde-passwordManagerHint`).
- **Limits:** a program that dies, or ends without `terminate`, loses what it
  had only promised, which for an app of ours is all it copied. Another
  program's copy is lost if it goes before `pbs` has read it. Two apps each
  reading the other on their main threads at once would each wait a second and
  get nothing. A new selection ends nothing already being served.
- **Checks:** the rules and the transfers (silent, trickling, flooding, unread
  and departed peers, with time given and not waited for); AppKit's side
  against a stand-in; the WindowServer's global; and `PasteboardServer` against
  a real WindowServer (`otorongo-integration`, both hosts): a selection there
  before `pbs` starts, an owner that goes, sources that say nothing or trickle,
  a reader that never reads, a hand-over cut short, and clients that send
  nonsense, take every name or never listen. The smoke runs on both hosts start
  `pbs`; in the jail `geany`'s copy is pasted after `geany` is killed, and the
  converter's after it is quit from the Dock's menu. Run without `pbs`, those
  two checks fail. 777 tests on both hosts; the jail smoke twice in a row. An
  earlier jail run failed `theClockComesToTheRightEndAndOpens` once (it allows
  the clock's helper 0.6 s, in the first run after a build); the package's six
  runs after it, and the last full run, passed.
- **Found before the merge,** by review and those tests, each with a test:
  `pbs` crashed on starting when a selection was there already (it read it
  before it had kept its connection), and on the next copy once other names had
  filled the table (the general pasteboard counted among them); a paste made
  while a quit application's data was still arriving came back empty; a
  hand-over cut short would have been kept as whole.
- **Not done:** the find, font and ruler pasteboards through `pbs` (the wire
  carries names; AppKit attaches only the general one); a test with a hostile
  *Wayland* client of `pbs` beyond the silent and trickling sources (one that
  floods selections, say).

**S4.3, built (2026-11-30)** on `phase4/s4-notifyd`, and reviewed by Fable
before its merge
([reviews/2026-11-30-notifications.md](reviews/2026-11-30-notifications.md):
three must-fix findings, fixed; its table and limits).

- **`notifyd`** (`otorongo-services`, an ordinary service): filters by name,
  sends each post to every connection that watches it, the poster's among
  them; `userInfo` is bytes it doesn't read. One `poll(2)` loop; a connection
  with no room misses that notification; one that sends nonsense is dropped.
  The messages are `OtoIPC`'s `NotifyWire`, so a daemon can post without
  AppKit.
- **`DistributedNotificationCenter`**, in AppKit, since this Foundation has
  none. **Spiked on both hosts:** `NotificationCenter`'s methods can't be
  overridden; its `String?` versions are chosen over the inherited `Any?` ones
  in ordinary calls, `removeObserver(self)` too; and the inherited centre
  matches an observed object by identity, so strings are compared here.
  `@IBAction func changed(_ n: Notification)` works through `@Responder` as it
  was, so selector observers needed nothing new (closes that point of the
  Cocoa review). The inherited centre holds the observers, so queues and
  tokens are its own.
- **Without `notifyd`** a program hears its own posts; it looks again at each
  use, and a few times after losing a connection, and asks again for what it
  watches.
- **Proposed:** that a poster hears its own notification (Apple's page doesn't
  say); the option and behaviour values; the caps (a name 255 bytes, an object
  1024, a property list 48 KiB; 200 posts a second and 400 at once; 1024 names
  and 256 connections; 64 notifications held for a suspended observer); and
  that AppKit doesn't suspend delivery while an application is inactive, as
  Apple's does (the Dock and the bar never are active).
- **Within the program only:** `post(_:)` with a ready `Notification`, any
  call through a `NotificationCenter` reference, and calls whose argument types
  pick the inherited method (the review's list). Code that imports only
  Foundation doesn't see the class.
- **Another program's property lists** are read only as XML, here and on the
  pasteboard.
- **Not there:** `notify(3)` tokens (D9); other sessions (`postToAllSessions`
  does nothing).
- **Found on the way:** the delivery thread was first taken once, when the
  application was made. With AppKit doing its own waiting (as on FreeBSD), two
  of four Linux test runs then delivered nothing: under a test runner the main
  actor's jobs move between threads. It is taken again whenever AppKit turns
  its loop; 14 runs passed after.
- **Checks:** `notifyd`'s rules and server (nonsense, too fast, a watcher that
  never reads); AppKit against a stand-in; two AppKit programs through the real
  `notifyd` (integration). The smoke runs start it; nothing in them posts.
  After the review's fixes: 794 tests on both hosts and the jail smoke twice.
- **A FreeBSD fault in the test harness, older than this stage.** The
  integration test runner now and then died on an illegal instruction in
  `libFoundation`, in `__CFRunLoopCreate`, as `Process.run()` or
  `waitUntilExit()` made the calling thread's run loop: 1 run in 10 on `main`,
  3 in 10 on this branch, whose new test starts more processes. A dead runner
  also leaves its apps running. Starting one process at a time didn't stop it
  (2 in 20). Now one thread starts them all, and `awaitExit` waits without a
  run loop: the trap wasn't seen in 30 runs. Two of those 30 failed otherwise:
  `theClockComesToTheRightEndAndOpens` once (its 0.6 s wait, as before), and
  one runner died while the test library described a Foundation object for a
  failed expectation, which it didn't report. **Why Foundation traps is not
  known**; the product's own threads make no run loops, but a program of a
  person's that runs one on a thread of its own may meet it (not tried).

**S4.4, built (2026-11-30)** on `phase4/s4-ondemand`.

- **`loginwindow` starts, `bootstrapd` asks** (SERVICES-IPC-BUNDLES §2).
  Restarts, giving up and the order of ending stay in one place, and
  `bootstrapd` stays a name service (P3.0a). The control connection gained
  `declare` and `withdraw`, and `start` coming back; `loginwindow` starts
  only what it declared.
- **A look-up doesn't wait.** For a service on its way, `bootstrapd` answers
  at once and holds the service's end until it checks in. This covers
  `loginwindow`'s own services between their grant and their check-in too,
  which settles S4.3's open case: a program that listens before `notifyd` is
  ready hears what is posted. It doesn't cover a component looked up before
  `loginwindow` reaches it: they start in the order given.
- **Callers:** a look-up still returns at once, so nothing new blocks in it.
  What changes is that a connection may now be there before its service:
  each caller's own reply limit covers the start (`pbs`'s handshake 1 s,
  MenuWire 2 s, `lsd` 5 s, its scan included).
- **`LaunchAgents`:** `loginwindow` reads the system's directory, or those
  `--agents` names. A label or service the command line also gives is the
  command line's; kept-alive agents start before its components. No directory
  is installed yet: there is no install step.
- **Proposed:** XML only; an absolute `ProgramArguments[0]`; one name in
  `MachServices` (a process gets one grant); a Boolean `KeepAlive`, true
  meaning started with the session (launchd's other forms are refused); the
  other keys ignored, `EnvironmentVariables` among them; the 10 s wait and
  the limits of 32 and 128; and that an agent's exits count against the same
  restart budget as any component's, so one that exits within 5 s of every
  start is given up on after the sixth.
- **Not there:** a service that never checks in is left running when its
  wait runs out; per-user agents; agents without `bootstrapd`.
- **Checks:** the real `bootstrapd` (held, handed over, given up on, timed
  out, the limit reached with all 32 delivered, and a listener and a post
  both sent before the real `notifyd` was started); `loginwindow` with a
  stand-in (started when asked, again after it exits, asked while it ends,
  given up on, never what wasn't declared); the plist reader. The smoke runs
  now declare `lsd`, which the Dock and `open` start by using it. No
  integration test starts an AppKit listener before `notifyd`: AppKit's side
  is as it was.

### S5. Finder

| # | Item | Done when |
|---|---|---|
| S5.1 | **`NSView` groundwork:** real dirty rectangles, clipping, `visibleRect`, scrolling | Tests, goldens unchanged |
| S5.2 | `NSScrollView`, `NSClipView`, `NSScroller` | Tests; scroller reference checks |
| S5.3 | `NSTableView`, `NSTableColumn`, `NSOutlineView`. **Proposed:** one row structure serving cell- and view-based tables; outline items identified by their `Hashable` value, else the object | Tests |
| S5.4 | `NSToolbar`, `NSToolbarItem` | Tests |
| S5.5 | Dragging (current API: `NSDraggingSession`), the drag pasteboard in process; a `NSWorkspace` subset | Tests |
| S5.6 | **Finder:** desktop (D14: browser windows), icon view, then list view; spatial placement; Trash (D12); metadata in extended attributes | Reference checks (`filemanager-1`–`4`, `trashcan`) |

**S5.1 and S5.2, built (2026-11-30)** on `phase4/s5-views`, over S3's
branch. Both hosts pass: 697 tests and the smoke run; goldens unchanged.

- Views are asked to draw only what shows, and clip to their bounds; scrolling
  by the clip view's bounds origin; `NSClipView`, `NSScrollView` and
  `NSScroller`, drawn from the theme's measured scroller parts.
- **The window still redraws every visible view each frame:** it keeps no
  backing store, so `setNeedsDisplay(_:)` records a rectangle without
  narrowing the redraw.
- **Not checked against a reference:** no recipe was added and refcheck wasn't
  run. A test compares the horizontal layout with `openfile`'s rectangles.
  The horizontal scroller is the vertical one turned; the corner between two
  bars, pressed arrows and the border styles have no Jaguar source.
- **Unverified:** default scroll amounts, no default border, the flipped
  scroll view, the two new enums' values, the least thumb length and the
  repeat timings.
- Fable's findings A2, A7 and A8 are fixed here, and the wheel scrolls by
  `scrollingDeltaX/Y`. 716 tests pass on both hosts.
- `clipsToBounds` is true by default, unlike macOS 14. `trackKnob(with:)`
  returns at once.

**S5.3, built (2026-11-30)** on `phase4/s5-table`, over `phase4/s5-views`.
Built on Linux alone; run on FreeBSD before the merge (below).

- `NSTableView`, `NSTableColumn`, `NSTableHeaderView`, `NSTableHeaderCell`
  and `NSOutlineView`. One row structure: a delegate's nil view means the
  cell is drawn. Only rows that show have views or are asked for values. A
  scroll view puts the table's header above its clip view.
- Outline items are known by their `Hashable` value, else as objects; a value
  that is neither traps.
- New parts `outline.disclosure` and `listheader.sortindicator`
  (`parts/outline.dl`) pass against `filemanager-3` and `-4`. No whole-table
  recipe was made and no golden frozen.
- **Not as Apple's:** the outline's data source and delegate protocols refine
  the table's (Swift can't re-type `dataSource`); `NSSortDescriptor` has key
  paths only on this Foundation; `NSTableColumn` isn't an
  `NSUserInterfaceItemIdentification`.
- **Left out:** editing, row heights, row views, resizing and moving columns,
  column selection, type select, dragging rows (moved from S5.5 to S5.6).
- **Unverified:** what the file headers list (selection by modifiers and
  arrows, default spacing, `indentationPerLevel`, order of sort and click),
  the blue selection with white text, a selection below the first row or of
  several rows, the descending sort triangle.
- `expandItem(_:)` does nothing for an item not yet asked for (under one
  never expanded, or collapsed since).
- **Reviewed by Fable before the merge**
  ([reviews/2026-11-30-table-views.md](reviews/2026-11-30-table-views.md)):
  a click on text in a cell view sent no action, and a reload during an
  expansion crashed; both fixed, with three smaller faults. Open, and wanted
  before the Finder: `NSTableCellView`. A dictionary or array as an outline
  item traps.
- **S5.1–S5.3 on FreeBSD** (2026-11-30, with `main` merged in): passed.
- **S5.2's scroller reference checks, made before the merge:**
  `appkit-scroller-v@filemanager-2` and `appkit-scroller-h@openfile`, live
  `NSScrollView`s in RefCheckApp. Each bar is compared whole; all that
  differs is in the thumb's rounded ends, as `scroller-v` and `scroller-h`
  record, and is accepted citing them. The 28 earlier scenes pass, and
  `oto-barshot`'s and `oto-dockshot`'s renders are pixel for pixel what they
  were before views clipped.

**S5.4, built (2026-11-30)** on `phase4/s5-toolbar`.

- **`NSToolbar`, `NSToolbarItem`,** the delegate and item validation
  protocols, and on `NSWindow` `toolbar`, `toggleToolbarShown(_:)`,
  `showsToolbarButton` and `runToolbarCustomizationPalette(_:)`. Every method
  of Apple's delegate protocol is declared.
- **The toolbar is in the frame and not in the content,** as Apple's page for
  `frameRect(forContentRect:)` says; the class methods don't count it. The
  window draws it as a second view tree above the content.
- **Proposed:** that a toolbar coming or going leaves the content's size and
  moves the frame's foot, and that a zoomed window's content gives the room;
  items asked for when the toolbar is on a window or its items are read;
  validation as presses, releases, key releases and modifier changes end, and
  as the window's key and main state or first responder change; also as a
  press on an item begins, and after a command from the menu bar.
- **Reviewed by Fable before the merge**
  ([reviews/2026-11-30-toolbar.md](reviews/2026-11-30-toolbar.md)): three
  must-fix faults, fixed (an item for the responder chain came up disabled
  and lost its first click; one just refused still fired; the print item's
  action), with several smaller. Open there: `NSUserInterfaceValidations`
  among others.
- **Looks,** from `menu-1` and `mail-1` (the header of `NSToolbarView.swift`
  has the figures). `appkit-toolbar@menu-1` passes
  ([refcheck/toolbar-appkit.md](../refcheck/toolbar-appkit.md)); the 30
  earlier scenes pass unchanged.
- **Stored, not acted on:** the customisation palette, autosaving,
  `sizeMode`, the selection's highlight (no Jaguar picture shows one),
  tool tips, `menuFormRepresentation`, `visibilityPriority`. **No overflow
  menu:** items that don't fit aren't shown, from the end, and can't be
  reached.
- **Not there:** toolbars of one identifier sharing items,
  `NSToolbarItemGroup`, a validation when only the model changes (it comes at
  the next press, or by `NSApp.setWindowsNeedUpdate(true)`), and what macOS
  added late (`possibleLabels`, `isHidden`,
  `style`, `badge`, `backgroundTintColor`).

**S5.5, dragging built (2026-11-30)** on `phase4/s5-dragging`. S5.5 is two
halves; `NSWorkspace` (with S3.5) is the other, and first needs a way to know
what runs.

- **The API,** `NSDragging.swift`: sessions, items, sources, destinations
  among views (the toolbar's too) and windows. `NSView`'s destination methods
  are its own, to override, as Apple's `NSView` conforms.
- **Carried by Wayland** (`WaylandClient/Drag.swift`,
  `WaylandDragging.swift`): from the press's serial, by `wayland.xml`'s rules
  for `accept`, `set_actions` and `finish`; our own drag, known by its mark, is
  read from the pasteboard, never through a pipe; another's is held as the
  selection is, read when asked, bounded, a list of URLs as one item each.
  Without a window system that carries drags, AppKit follows the pointer over
  its own windows. The WindowServer needed no change.
- **The picture** is the first item's, its top left at the pointer (not where
  its frame was taken hold of), at one pixel a point, 256 at most each way.
- **Proposed:** to the window system a drag copies or moves; what only other
  applications may be refused is kept from them by giving them no data.
- **Not as a Mac:** a carried drag says neither where it is nor where it
  ended (Wayland says neither), so `movedTo` isn't sent; Escape doesn't call
  a carried drag off (no key reaches an application during one); another
  application's data can't be read after the drop returns.
- **Reviewed by Fable before the merge**
  ([reviews/2026-11-30-dragging.md](reviews/2026-11-30-dragging.md)): four
  must-fix faults, fixed (a drag that was never confirmed stopped all later
  ones; a source could be told of a move that never happened; a second drag
  emptied the first's pasteboard; the pointer stayed "dragging"), and
  `NSWindow` no longer declares the destination methods itself.
- **Not there:** tables' and outlines' own dragging (**moved to S5.6,** with
  the Finder's), file promises, formations, spring loading, item enumeration,
  modifier keys, periodic updates.
- **Checks:** AppKit's logic off screen; through the real WindowServer, one
  application onto itself (and the drag after), a refusal, the picture, and
  from one application to another, several files among them. **Not run:** a
  source that stalls or dies part way; a client not ours at either end
  (`tc_start_drag`'s test client was planned and not used); a drop from or
  onto a GTK application (to try with `geany` when the Finder drags).
- **Proposed:** a click in the source's application ends a drag whose
  destination hasn't answered yet, which cuts a slow one off. A window's
  delegate must declare `NSDraggingDestination` to be asked.

**S5.5, the second half: how an application knows what runs** (**Proposed**,
`phase4/s5-workspace`). The WindowServer knows which applications there are,
foreign ones too; `lsd` knows what a process is; an ordinary application can't
bind the shell protocol. The options:

| | Option | Against it |
|---|---|---|
| a | `lsd` keeps the list | It would have to be a shell process: it parses files from the user's folders and starts programs, starts on demand (which a shell process can't), and answers one request at a time, with nothing to push over |
| b | A new shell service (or the Dock) keeps it and serves it | Another privileged process, or one that also draws the Dock; a second copy of the list; each client's subscription to rebuild when it restarts |
| **c** | **The WindowServer offers every client a cut-down listing;** `lsd` says only what each process is | Any Wayland client of the session learns which applications run (a process of the same user can already, from the process table) |

**(c) is built.** `otorongo-workspace-v1` is read-only: each application's
number, process, app id, and whether it is hidden or in front. No windows,
titles or menu addresses, so WINDOWSERVER-AND-SHELL §4.2's rule (an ordinary
application can't list windows) holds. It is the source of truth, pushed over
a connection the application has, and nothing is lost when `lsd` restarts.

**The subset** is what the Finder (S5.6) will call: `NSRunningApplication`;
`NSWorkspace`'s running, front and menu bar applications, their notifications,
`hideOtherApplications()`, `urlForApplication(withBundleIdentifier:)`,
`openApplication(at:configuration:)` and `open(_:)` for applications.
`icon(forFile:)`, `recycle`, `isFilePackage` and opening documents go with
S5.6.

**Built,** as above. How it behaves:

- **The listing** has an application from its first window on screen, or from
  saying where its menus are, until its last connection ends, so a splash
  window closing isn't a quit. The shell's processes are left out (**the
  Finder** will have to be let in, S5.6; a shell process's connection carries
  `loginwindow`'s credentials, so its process isn't the one listed either).
- **Bound only on first use,** and the first listing is waited for on an event
  queue of its own, so a first read inside an event handler dispatches nothing
  else.
- **What each is** comes from `lsd` ("identify-all", one request for many,
  since `lsd` answers one client at a time). An application is listed, and its
  launch told, once `lsd` has answered or failed. The first read waits up to a
  second; later ones are asked off the thread. If `lsd` can't be asked, it is
  listed by its program's name and asked about again with the next listing.
  So where `lsd`, started on demand, takes longer than that second to start,
  the first read has no bundle identifiers until something next changes. (The
  tests start it first.)
- **Who sees it** (**Proposed**): every client, a sandboxed one
  (`security_context_v1`) too, which may well not see the process table. To
  settle with sandboxing.
- **Values change only as the run loop turns,** and may be read from any
  thread, as Apple says. Off the application's thread, nothing is listed until
  it has first been asked for there.
- **A record follows the WindowServer's number,** never the process's.
  `terminate()` and `forceTerminate()` signal a process only while it still
  runs the program it was identified by, and answer false otherwise (so also
  after the program's file is replaced).
- **Opening** a running application sends it MenuWire's `reopen`; else `lsd`
  starts it, and the object handed back is the one later listed.
- **Not as on a Mac:** another application can't be activated, hidden or shown
  (**false**). The WindowServer lets the one in front hand the front on
  (S3.0), but nothing carries that to the other, so a running application
  opened again doesn't come forward by itself: **the Finder will need this.**
  Also: `forceTerminate()` ends one process (the shell's Force Quit ends them
  all); a port with no application service gets `SIGTERM` from `terminate()`;
  `OpenConfiguration.activates` isn't acted on; will-launch is never posted;
  no key-value observing, `icon`, `launchDate` or `executableArchitecture`;
  documents aren't opened.
- **Found on the way, and fixed** (both were on `main`): a title or app id
  near 4 KB, passed to the shell, made a message over libwayland's limit and
  ended the Dock's or the bar's connection; and cutting a long title to fit
  its bar cost the square of its length, stopping the WindowServer for
  seconds.
- **Reviewed by Fable before the merge**
  ([reviews/2026-12-01-workspace.md](reviews/2026-12-01-workspace.md)): one
  must-fix fault, fixed (a signal could reach a stranger), with the others it
  found but two. Open there: `SIGTERM` where a polite quit can't be asked,
  and what Mac source would still miss.

**S5.6, the Finder: what finished means.** Ticked as each slice merges.

- [x] **AppKit groundwork:** `NSTableCellView`, rows dragged from tables and
  outlines, the toolbar's view switch and search field, an icon in the title
  bar ([reviews/2026-12-01-finder-appkit.md](reviews/2026-12-01-finder-appkit.md))
- [x] **The model:** listing, sorting, history, status text and dates
  (`FinderCore`)
- [x] **Browser windows:** toolbar, status bar, icon view, list view; records
  for `filemanager-1`–`4` and `trashcan`
  ([refcheck/finder-window.md](../refcheck/finder-window.md))
- [x] **Desktop and session:** the desktop picture and disk icon (record
  against `empty`, [refcheck/finder-desktop.md](../refcheck/finder-desktop.md)),
  a `Finder.app` (`tools/make-finder-app.sh`), started by `loginwindow`; its
  Dock tile, first, which can't be removed or quit
- [x] **Browse in Finder,** in the smoke run on both hosts: a folder opened
  from the desktop, down and back
- [x] **Opening:** documents by type through `lsd`, folders in the running
  Finder, ports shown as applications
  ([reviews/2026-12-01-opening.md](reviews/2026-12-01-opening.md))
- [x] **File operations and the Trash** (D12, with XDG interoperation), the
  Dock's Trash tile, files dragged
  ([reviews/2026-12-01-file-operations.md](reviews/2026-12-01-file-operations.md))
- [x] **Metadata** in extended attributes with the fallback file; icon places
  remembered
- [x] **Records by §5** for what has no reference
  ([refcheck/finder-composed.md](../refcheck/finder-composed.md); composed,
  no second source or 10.2 capture yet)

**Read as:** "spatial placement" in the row above is remembered icon places;
spatial windows wait for a reference (D14). Column view's button is disabled
(D13). The Force Quit window is the Dock's (D4), not part of this.

**How the Finder connects** (**Proposed**). The desktop needs layer shell,
which only the shell's privileged socket offers, but the WindowServer treats
its clients as no application: their windows don't take the front, they are
listed nowhere, and their process is `loginwindow`'s. So the Finder holds
**two connections**: its windows on the ordinary one, like any application,
and the desktop's surface and the shell requests (bringing an application,
itself too, forward) on the privileged one. The other way, a rule in the
WindowServer that one privileged client is an application, would change
about ten places that decide what is in front.

**As built.** AppKit's `NSApplication` takes a second backend (SPI) for the
desktop's window, which wires nothing of the application's own. With nothing
in front the Finder asks as any application does, which the WindowServer
grants only while nothing is: asking over the shell's connection took the
front from an application that had just come to it. The bar's stand-in
"Finder" shows only when no Finder runs. It looks again at the folders it
shows every two seconds, by their times (**no file watching yet**). It
refuses to quit. Where `Finder.app` is installed is the packaging's to say:
`lsd` must index its folder.

**Opening, as built** (**Proposed**). A document's type is told by its name's
extension, from a table of our own; no file is opened to guess, and nothing is
ever run for being opened. A bundle that declares the extension or type comes
before a port; text goes to what opens plain text. There is no choosing a
default application. A folder opened from elsewhere, and a file's folder, are
shown by the running Finder, which hears it as MenuWire's `open` and Cocoa's
`application(_:open:)`. A running application opened again is brought forward
by the Finder, over the shell's connection: this is the one place something
other than the person's choice in the Dock or switcher brings another
application forward.

**File operations, as built** (**Proposed**). New Folder, Duplicate, Move to
Trash and Empty Trash (asked first), a name edited with Return in every view,
and files dragged between windows, the list, the desktop and the Dock's
Trash. A drag moves within a volume and copies between two; one that may only
copy never moves. The person's Trash is XDG's home trash, `~/.Trash` a link
to it, and another volume's is its `.Trash-<uid>` (only for a volume the
system lists; else the home trash takes a copy). Emptying is the only delete.
A move between volumes takes away only what it copied, after it is on the
disk. A disk, and a port among the applications, can't be moved or thrown
away; **emptying the Trash and a move to another volume stop at a disk
mounted inside what they act on.** A move to another volume takes the user's
attributes, access lists and second names with it, and **where it can't,
leaves the original too** (Proposed). The volumes are asked about off the
main thread: a window, the desktop, a list's open folders, a folder's time
and a path's status are read by threads (one in flight for each window and
place, the latest waiting), so a hung disk stops only the window showing it;
each volume's Trash is looked at by a thread of its own (the Dock's too); and
file work runs beside other work except where both touch the same files. The commands act on the desktop or a window, whichever was last
pressed in or given the keyboard. For that (**Proposed**),
`otorongo_shell_v1` version 3 has `activate_app_keeping_desktop`, which
brings an application forward and leaves the keyboard on the asker's desktop;
the Finder asks it for a press on its own. The WindowServer also gives the
keyboard back to a desktop after a menu, and leaves it there when the
application's active window closes or is minimised. The two connections are
put in order by the keyboard's serials. Any other activation takes it, one
of an application with no window too. An alert clears every selection.

**Metadata, as built** (**Proposed**). Icon places only. Each is an extended
attribute on the file (`otorongo.place` for windows, `otorongo.desktop`),
with the folder's inode, so a file moved elsewhere has no place there. Where
it can't be set (a file system that keeps none; on Linux a link or special
file) the folder's `.otorongo-folder` keeps it by name, and such a place is
lost when the file is renamed. A copy has none. View choices and window
frames aren't remembered.

**What the slices needed of AppKit.** A window on the second connection
carries its drags by it; drags reach and start from layer surfaces; one mark
serves all of an application's connections (without it a drag from the
desktop into a window would wait on itself); and modifier flags follow
Wayland's own events, so a click after ⌘ was let go is no ⌘-click. The
desktop takes the keyboard when clicked (`on_demand`).

**Not built:** the list in [finder-composed.md](../refcheck/finder-composed.md);
file watching; spatial windows (D14); column view (D13).

### S6. Foreign menus

P4.0a is decided (ADR-0002, amendments): our own description of `gtk_shell1`,
written from the interface's facts, and no GPL implementation of it is read. Qt menus (FOREIGN-APPS §3.3) and XWayland (§4) stay out.

| # | Item | Done when |
|---|---|---|
| S6.1 | A D-Bus codec on bytes, with SALVAGE §3's fixes (needs no licence decision) | Tests with hostile input |
| S6.2 | Our own `gtk_shell1` description and the WindowServer's side of it, then `dbus-bridge` for GTK menus | Smoke with a GTK application that exports a `GMenuModel` (`gtkmenu`; not `geany`, which draws a `GtkMenuBar`) |
| S6.3 | The in-window menu strip (ADR-0004) | Tests |

**S6.2, the WindowServer's side (built).** `Protocols/gtk-shell1.xml` is our
own BSD-2-Clause description of `gtk_shell1` (v5) and `gtk_surface1`, written
from the interface's facts: the requests, events and argument types were
read from the `wl_interface` tables compiled into the installed libgdk-3 and
libgtk-4, and they match ours exactly. The wire side is `CWlroots/gtk_shell.c`,
the policy `WindowServerCore/GtkShell.swift`:

- `capabilities` is `global_menu_bar` (2) only while a menu bar runs (a
  shell binding took key equivalents: SystemUIServer), else 0; sent on bind
  and to every binding when the bar comes or goes. Not `global_app_menu`:
  ForeignMenuWire carries no window without a menu bar path, so an
  app-menu-only window would lose its menu.
- `set_dbus_properties` → ForeignMenuWire `set` (window = the toplevel's
  number, pid from the client's credentials), and the surface's menu
  address becomes `Properties.address`, which `otorongo_shell_v1.focused`
  carries. An `otorongo_menu_manager_v1` address on the same surface wins.
  The address is the window's alone: it never stands for a windowless
  application. Withdrawn (nulls, no menu bar path or bus name, a string
  that isn't printable ASCII of at most 255 bytes) → `clear`; not a
  protocol error. A second `gtk_surface1` for one surface is
  (`surface_exists`); the other requests are accepted and ignored.
- `clear` when the toplevel, the surface, the `gtk_surface1` or the client
  goes: exactly one per `set`.
- `BridgeSender` sends off the compositor's thread (one worker, woken by a
  pipe; bootstrapd look-up, one message per connection), keeping only the
  latest message per window; what can't be delivered is tried again at the
  next change. Tests use a sink instead (`GtkShellTests`).

Not yet: `dbus-bridge` itself (another branch), the smoke with `geany`.

**S6.3 built (2026-12-01, Linux only).** Where the compositor offers no
`otorongo_menu_manager_v1` (`WindowBackendProvider._showsMenuBar`; the
offscreen backend's `showsMenuBar`, true unless a test says not), every
titled window that can be main shows the main menu in a strip under its
title bar (`MenuStrip.swift`): not panels (alerts, About), not layer
surfaces; this AppKit has no sheets. The content keeps its size and the
frame grows, as for a toolbar, which goes under the strip. It is the bar's
look from the theme (`menubar`, `menubar.highlight`, `tokens/menubar.plist`),
the application's name bold first, no Apple menu; titles grey when the
window or the application is behind (a choice). The bar's tracking rules
are ported, since AppKit can't import MenuBarCore: press opens and again
closes, sliding with or without the button, ← → round the ends, Escape or a
press away closes; the strip passes the opening press's drag and release on
to the menu. Menus are MenuTracking's, so validation and key equivalents are
unchanged; the strip follows `mainMenu` and its changes. With the manager
present nothing changes. Record: [menu-strip-composed.md](../refcheck/menu-strip-composed.md);
golden `appkit/menu-strip.png`. Under a headless sway 1.11 the
CurrencyConverter sample showed its strip as the offscreen render does.
**Not verified:** FreeBSD; and the pointer on a foreign compositor (a
headless sway has no pointer device), so click, slide, press-drag-release
and click-away there are untried.

**S6.2, `dbus-bridge` (built).** `Packages/otorongo-services`:
`DBusBridgeCore` and the `dbus-bridge` executable, on `DBusWire`. One
`poll(2)` loop, no thread per client, nothing waits for anybody.

- *The peer side* (`DBusServer`, `SASL`, `Driver`): a stream socket
  (`--listen PATH`, by default `<runtime dir>/bus`) that the session names in
  `DBUS_SESSION_BUS_ADDRESS=unix:path=…`. SASL EXTERNAL for the socket's own
  uid only, and NEGOTIATE_UNIX_FD. The bridge answers `org.freedesktop.DBus`
  per connection: Hello (`:1.N`; the bridge is `:1.0`), RequestName (always
  granted; nobody else sees it), ReleaseName, GetNameOwner, NameHasOwner and
  ListNames (own names, the driver's and the bridge's), AddMatch and
  RemoveMatch (kept, never acted on), GetId, and the Peer and
  credentials calls about itself. Every other destination gets ServiceUnknown
  at once, so nothing waits on a portal. A call to the connection's own name
  comes back to it. Bounded: message size, queued output (a peer that stops
  reading is dropped), descriptors (each message's are closed once read;
  none is ever forwarded), connections, names, rules, pending calls.
  Checked against real `gdbus`, `dbus-send` and `busctl` clients.
- *GTK menus* (`GtkMenus`, `WindowMenus`): for each ForeignMenuWire `set`,
  the bridge `Start`s the menubar (and app menu), follows `org.gtk.Menus`
  `Changed`, and reads `org.gtk.Actions` (DescribeAll at the application
  path for `app.*`, at the window path for `win.*`, and `Changed`). It keeps
  a copy, so the menu bar reads the copy: `validate` reflects enabled flags,
  checks and radios become command state, and `activate` sends `Activate`
  without waiting. Targeted items are bridged with their target (verbs
  `app.x::value`, or `app.x#n` for a non-string target). A call not answered
  in 2 s leaves the window's menus empty until the application speaks again (a signal, or the late answer).
  `clear`, or the connection ending, withdraws them; `clear` also `End`s.
  A window is served only from the connection of the process the
  WindowServer names, and a `set` that comes before its connection's Hello
  waits up to 5 s for it.
- *Serving*: a `MenuService` (new `init(hosting:)`) per window under
  `ForeignMenuWire.address`, now `menus.<app>_w<window>.<pid>`. bootstrapd
  lets the holder of `com.otorongo.dbus-bridge` claim names of exactly that
  shape on its granted connection (SERVICES-IPC-BUNDLES §2, "Foreign
  menus"). Without bootstrapd each is a socket in the runtime directory. On SIGTERM the bridge `End`s what it holds and removes its sockets.

**S6 verified (2026-12-01), both hosts.** The session smoke (`tools/smoke/session.sh`)
starts `dbus-bridge` as a session service (`--service`), the session environment
carries `DBUS_SESSION_BUS_ADDRESS=unix:path=<runtime dir>/otorongo/bus`
(`SessionLayout.dbusSocket`), and `tools/smoke/gtkmenu.c` (a stock
`GtkApplication` with a `GMenuModel` menubar, loaded at run time, from ADE's
`gtkmenu.c`) runs against the real WindowServer: GTK says
`gtk-shell-shows-menubar=1` (it heard our `gtk_shell1`, and hides its own
menubar), the bridge serves its File and Edit menus as MenuWire, Paste is shown
disabled because GTK disabled it, and `otomenu run … app.open` runs the action in
GTK's own process. The smoke fails if any of it does not.

**What the live run found.** (1) **`geany` can't be the smoke's GTK
application:** it draws a `GtkMenuBar`, not a `GMenuModel`, so there is nothing
for GTK to export; the plan's "smoke with `geany`" is `gtkmenu`. (2) On FreeBSD
a GDBus client sends `SCM_CREDS` with its first byte; a control buffer with
room for descriptors only came back `MSG_CTRUNC`, and the bridge dropped every
connection ("descriptors cut short"). `oto_recvmsg_fds` now has room for other
control data and keeps only `SCM_RIGHTS`. Linux could not show this. (3) In a
test, C strings made from literals inside `#require(...)` reached the server
garbled on FreeBSD (a title that was not UTF-8, which ended the client; an
older test had been sending a title of `tc_window_create(` unseen); the
mechanism isn't established, variables cure it. (4) **Killing the bridge
kills every GTK application on it**: GDBus exits when its bus closes, as if
`dbus-daemon` had died (observed in the jail), and `loginwindow` restarts the
bridge (1/5). So a resync after a restart would serve nothing, and the old
note on it is withdrawn.

**Not built:** Menus only: portals and
`org.freedesktop.Notifications` (later in Phase 4 or after); Qt's
`com.canonical.dbusmenu` (out of Phase 4); `NameOwnerChanged` and match rules
(an application hears no one but the driver); key equivalents GTK keeps out of
the menu model; an app-menu-only window (the capability says only "global menu
bar"). The strip has no hover highlight (Jaguar's bar has none) and was not
tried with a pointer on a foreign compositor.

**Decisions for the owner (Proposed, built as written):** bootstrapd lets the
granted connection of `com.otorongo.dbus-bridge` claim names of the foreign
shape (the grant is made by `loginwindow` over a private channel; no pid is
knowable); `gtkmenu` replaces `geany` as the exit's GTK application;
`DBUS_SESSION_BUS_ADDRESS` is given to every session process; the strip's
dimmed-title grey (`menubar.inactiveText`); the shell advertises only the
"global menu bar" capability (no app menu); `tools/smoke/gtkmenu.c` is ADE's
test program, which this tree takes to be relicensed BSD-2-Clause as the rest
of the imports were (the owner's earlier ruling), to be confirmed.

## 13. Exit checklist

Written 2026-12-02, when S1–S7 were on local `main` (not pushed). Stage exits
are in §2; the phase exit is §1. Ticked from what each section records; where
this list says "not re-run", it was not re-verified on that date, and the
final full run below is the check.

### The phase's exit (§1)

- [x] **Log in:** `loginwindow --autologin --headless` with the real shell
  (the smoke run, both hosts)
- [x] **Launch from the Dock,** native and GTK (met 2026-11-30)
- [x] **Browse in Finder:** a folder from the desktop, down and back (S5.6)
- [x] **Copy and paste between a native and a GTK app:** met for text
  (2026-11-30). Other types were not exercised against GTK
- [x] **GTK menus in the bar** (S6, both hosts, with `gtkmenu`, not `geany`:
  `geany` draws a `GtkMenuBar`)

### Stages

| Stage | Exit | State |
|---|---|---|
| S1 groundwork | A real session starts a process that is both shell client and service | Met (§10, S1 results) |
| S2 menu bar | A native app's menus show and work in the bar; C6 gates menu open | Met 2026-11-30 (§11). Open at its exit: the owner's system menu mark (P4.0e) |
| S3 Dock and launching | Launch from the Dock, native and GTK | Met. Moved out of S3, §12: Force Quit window, the Trash and the Finder tile (done in S5); `NSWorkspace` (S5.5). Still open as recorded: launch bounce, tile dragging, `applicationDockMenu`, `NSApplicationDelegate.main()` |
| S4 pasteboard and services | Copy and paste, native ↔ GTK | Met for text; `pbs`, `notifyd` (`NSDistributedNotificationCenter` only, D9) built; reviewed (Fable) |
| S5 Finder | Browse in Finder | Met; S5.6's list is ticked (§12). Its look is composed (`refcheck/finder-composed.md`: no second source or 10.2 capture yet) |
| S6 foreign menus | GTK menus in the bar | Met 2026-12-01 on both hosts |
| S7 (added) portals, notifications, Qt menus | Not an original stage | Built 2026-12-02; Linux and jail green. Qt's smoke is skipped in the jail (no Qt app installed there) |

### The checks, last run

- [x] Every package's tests, Linux and the FreeBSD jail (2026-12-02), each
  test under a second
- [x] The session smoke, both hosts: `gtk menus`, `portals`, `notifications`
  ok on both; `qt menus` ok on Linux, skipped in the jail
- [x] The jail bench (23 s of 30), C1, allocations, C2 and C6
- [x] `tools/dev check` (SPDX headers, no `/tmp` in tests)
- [x] Library evolution and the 36 reference scenes, Linux, after S7
  (2026-12-02): evolution ok; 36 of 36 PASS (the scenes with accepted
  regions keep their recorded ones)
- [ ] An independent review (Fable) of S6 and S7: neither added public AppKit
  API, so none was required; the new wire protocols and the bridge's
  surface towards applications (bounded input, no descriptors forwarded)
  have not had one

### Open, for the owner

Choices marked **Proposed** up to 2026-11-30 were accepted ("This is fine.
Can be reworked later if need be", §12). Those made since are Proposed
again and want a ruling or a nod:

- **S6** (end of §12 S6): bootstrapd's channel-authority rule for the bridge;
  `gtkmenu` in place of `geany`; `DBUS_SESSION_BUS_ADDRESS` to every session
  process; the strip's dimmed-title grey; only the global-menu-bar
  capability; relicensing of `tools/smoke/gtkmenu.c`.
- **S7:** the notes [portals](phase4-s7-portals.md),
  [Qt](phase4-s7-qt.md) and [notifications](phase4-s7-notifications.md) end
  with their decisions. The main ones: a notification outlives its sender;
  the portal's settings are a table checked against `Theme.plist`; a running
  Finder is reached by its menu service; Control stays Control in Qt
  shortcuts; the KDE appmenu global is offered only while a bar runs.
- **S5 and earlier since 2026-11-30:** the Proposed items in §12 from S3's
  merge on (the Finder's connection, opening, file operations, metadata,
  who sees running applications, drags).
- **Hardware and the Mac half** of Phases 2 and 3 are still open
  ([HANDOFF](HANDOFF.md)); they are not Phase 4's.

### Not built, so not claimed

Portals' FileChooser and Screenshot (need an open panel and a capture UI,
Phase 5); `OpenFile` (a descriptor is never forwarded); Qt without KDE's
platform integration, and Qt 5; notification markup, sound, history and
do-not-disturb; `NameOwnerChanged` and match rules in the bridge; app-menu-only
windows; the strip's hover highlight; Dock launch bounce, tile dragging and
`applicationDockMenu`.

### S7: portals, notifications and Qt menus (built 2026-12-02)

The rest of what `dbus-bridge` answers for foreign applications. Each part has
its own notes (built, verified, found, not built, decisions for the owner
marked Proposed): [portals](phase4-s7-portals.md),
[Qt menus](phase4-s7-qt.md), [notifications](phase4-s7-notifications.md).

- **The seam, `BusService`** (`DBusBridgeCore/BusService.swift`): the bridge
  owns well-known names for the desktop. An application sees them owned by
  the bridge (`:1.0`, also the sender of every reply and signal), can't
  take them (RequestName says "exists"), and is never routed to another
  application (ADR-0005). A service answers now or later and never blocks. A
  service also claims its object `paths`: GDBus proxies (libnotify, GTK's
  portal calls) address the owner's unique name, not the well-known one,
  which the live `notify-send` run found.
- **Portals:** `org.freedesktop.portal.Desktop` (Settings 2: colour scheme,
  accent, fonts from a table checked against `Theme.plist`; OpenURI 4 into
  Launch Services, with the Request/Response protocol) and
  `org.freedesktop.FileManager1` (reveal in the Finder). Not built: FileChooser and
  Screenshot (no open panel or capture UI yet, and an absent interface makes
  the application use its own dialogs), `OpenFile`/`OpenDirectory` (a
  descriptor is never forwarded).
- **Notifications:** `org.freedesktop.Notifications`, the `NotificationWire`
  to a banner process in the shell (`BannerCore`, `NotificationBanner`), a
  layer-shell stack at the top right, composed from existing parts
  ([notification-banner-composed.md](../refcheck/notification-banner-composed.md):
  Jaguar had no banners, so there is no reference). Orphaned notifications
  (sender gone) live out their clock.
- **Qt menus:** our own `Protocols/org-kde-appmenu.xml` (written from the
  interface's facts, as `gtk_shell1` was), `com.canonical.AppMenu.Registrar`
  as a `BusService`, and a `com.canonical.dbusmenu` reader serving MenuWire
  like the GTK one. Real: stock `kcalc` through plasma-integration, File
  ▸ Edit ▸ Undo clicked from the bar. Not built: Qt without KDE's
  integration (a registration names no surface; the notes propose a
  per-window announcement), Qt 5 (none installed), `GetGroupProperties`, icons.

**Verified:** Linux, every package's tests and the session smoke with
`gtk menus`, `qt menus`, `portals` and `notifications` all `ok`.

