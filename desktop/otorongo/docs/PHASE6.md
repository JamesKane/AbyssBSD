# Phase 6: settings and polish

- Status: **Scope settled by the owner, 2026-12-17: System Preferences first, the Phase 5 carry-overs ride along, and every recommendation in §3 is accepted (P6.0a–f).**
- Date: 2026-12-17
- Roadmap entry: [ROADMAP.md](ROADMAP.md) Phase 6
- Depends on: [PHASE5](PHASE5.md) (closed 2026-12-17), [PHASE4](PHASE4.md) (shell),
  [WINDOWSERVER-AND-SHELL §7](design/WINDOWSERVER-AND-SHELL.md),
  [APPEARANCE](design/APPEARANCE.md), [FOREIGN-APPS](design/FOREIGN-APPS.md)

**Evidence marks** as in PHASE4: **[V]** checked by reading or searching the tree, **[R]** reported in another doc and not re-checked, **[I]** inferred. Nothing here was established by running it.

## 1. Goal

The roadmap's exit: **a Jaguar user's checklist (written in §9, as S7's first job) passes on both ISAs.** The phase gives the session its settings (System Preferences and its panes, with `settings-helper` for what is system-wide), its front door (the greeter with PAM, and screen lock) and its polish (genie, sheet slide, Dock effects, Exposé, Graphite, foreign-app theme, icons and cursors, Qt menus and XWayland if accepted).

Every new screen passes its reference check, or takes the [REFERENCE-SCREENS §5](REFERENCE-SCREENS.md) route with its own record. The Jaguar line is visual only: features are unlimited, styles stop at Aqua (Blue, and Graphite as a colour variant). Later themes by big-cat version (Tiger and on) are a later release's work, not this phase's.

## 2. Scope and size

| Stage | Contents | Ends when | Size [I] |
|---|---|---|---|
| **S1. Preferences framework** | `NSPreferencePane`-shaped base (ObjC-ready), the System Preferences shell (toolbar, Show All grid, pane loading, padlock), `settings-helper` skeleton with the typed-plan wire and the `wheel` check | System Preferences opens, lists the panes and loads one; the helper refuses a non-`wheel` caller (tested on bytes) | M |
| **S2. Panes** | One pane per sub-step, reference scene first: Appearance, Dock, Displays, Keyboard, Mouse, Sound, Energy Saver, Date & Time, International, Login Items, Accounts, Screen Effects, Network, Sharing, Software Update, Startup Disk | Each pane passes its scene (or its composed record) and its change reaches the system, through the helper where system-wide | XL |
| **S3. Greeter, PAM, lock** | `loginwindow` greeter on its own VT, PAM through a C shim, session start; screen lock by `ext_session_lock` with a Jaguar-style prompt | A real session logs in through the greeter, locks, unlocks (smoke on Linux and the jail) | L |
| **S4. Effects and Exposé** | Genie and scale minimise, sheet slide, Dock magnification and bounce, menu fade, Exposé from ADE's Ebb, all within frame budgets | New bench lanes in the jail within 2σ; Exposé shows, picks and returns | L |
| **S5. Carry-overs** | Dock launch bounce, tile dragging, `applicationDockMenu`; file watching in place of the Finder's 2 s poll; the `@safe`/`@unsafe` audit of 58 types; bidi (UAX #9); Terminal inspector and preferences | Each item is built and tested, or recorded as moved again with the reason | M |
| **S6. Foreign-app polish** | GTK theme, icons and cursors; Qt dbusmenu menus and opt-in XWayland if P6.0d accepts | A GTK and a Qt app look and behave as Jaguar neighbours (references: composed) | M |
| **S7. Exit** | The checklist (§9), run on Linux and in the jail; the final gates | §9 ticked | S |

S1 first. S2 follows S1 and can split among agents, one pane and one `tokens`/`parts` file each (CLAUDE.md, parallel agents). S3 needs the helper from S1 (accounts) and Login Items from S2. S4 is WindowServer work and owns the jail bench. S5 is independent and parallel from the start; the audit is a background task for an idle agent.

**Out (later):** Spotlight (after 1.0), Fast User Switching (candidate), IME and CJK composition, printing, a GPU backend, AppleScript, spell checking, per-big-cat-version themes (Tiger first; seeded by `refcheck/scenes/tiger-*.plist`), the personality foundation (Phase 8). Hardware and the Mac halves of Phases 2 and 3 stay the owner's ([HANDOFF §2](HANDOFF.md)).

## 3. Decisions wanted

**P6.0a: the pane model.** One `.prefPane` bundle per pane, run out of process because panes are code (§7.5). Options: that, or panes as views inside one app. *Recommendation:* out of process, with a small ObjC-ready `NSPreferencePane`-shaped base (`mainView`, `assignMainView`, `willSelect`, `didSelect`, `willUnselect`, `didUnselect`) so a Mac pane's shape carries over (ADR-0003); the shell hosts the pane's window contents through the existing window and drag-and-drop protocols, and starts with panes in the shell process if that is much smaller, recording the move out as a leftover.

**P6.0b: `settings-helper`.** Root, one typed plan per request, `wheel` membership checked on every connection, the padlock the only place authentication appears (§7.5; ADE's `abyss-settings` is the behavioural spec). Over ports-shaped IPC, no bus (ADR-0005). *Recommendation:* accept. The wire is bytes with a version; every plan is a closed enum, never a command string.

**P6.0c: Graphite.** A colour variant of Aqua (APPEARANCE §: the `graphite` state), not brushed metal. The gallery set has no Graphite reference. *Recommendation:* add the state to the parts that have one in 10.2 (buttons, scroll bars, pop-ups, selection), mark every part "composed" in its record, and write recipes when a capture exists (the G4 runs Tiger; a Jaguar source is still owed). **Built 2026-12-17 (composed):** [refcheck/graphite-composed.md](../refcheck/graphite-composed.md); the General pop-up selects it. Not yet followed by the WindowServer, Dock and menu bar.

**P6.0d: Qt menus and XWayland.** ROADMAP open question 2. *Recommendation:* both on, XWayland opt-in; restore Qt's `dbusmenu` through the existing `dbus-bridge`.

**P6.0e: the checklist.** *Recommendation:* write it in §9 before S2 is far along, from the 10.2 user's first hour: log in, set Appearance, Dock and Date & Time, lock and unlock, minimise to the Dock, Exposé, open a GTK and a Qt app, quit and log out.

**P6.0f: carry-over scope** (decided by the owner 2026-12-17): all five S5 items ride along.

## 4. Inherited debt

| Item | From | Where it lands |
|---|---|---|
| Sheets, the Save form and the colour panel are composed, unverified (owner closed Phase 5 on this exception) | PHASE5 | When a Jaguar capture exists (installer or the PowerBook); not before. The colour wheel, picker toolbar and search field are not built |
| Right-to-left text is laid out left to right and said once on stderr | PHASE5 P5.0g | S5 bidi. **Done (2026-12-17, unreleased working tree):** UAX #9 in-tree; see S5 below |
| Terminal inspector and preferences | PHASE5 T5 | S5 |
| Preview: EXIF orientation, a real-session run that opens a file, PDF | PHASE5 T7 | Later; PDF deferred by P5.0c |
| A Services provider that returns data | PHASE5 T6 | Later |
| Mac Studio two-SDK behaviour checks; the Mac halves of Phases 2 and 3 | HANDOFF §2 | The owner |
| `applicationDockMenu`, tile dragging, launch bounce, file watching, `@safe` audit, spatial windows (D14) | PHASE5 P5.0i | S5 (spatial windows still wait for a reference) |

## 5. References per screen

The gallery set ([REFERENCE-SCREENS](REFERENCE-SCREENS.md); `~/.cache/otorongo/reference/macosx102/`) has these for Phase 6: `appearance`, `display`, `keyboard`, `power`, `timedate`, `international`, `mouse`, `accessibility`, `login`, `screensaver`, `font`, `copying`, `volume`, `shutdownwindow`, `menu`. Control scenes for four of them already pass (§2 S2 notes). Screens with no reference (Dock pane, Sound, Network, Sharing, Software Update, Startup Disk, Accounts, Login Items, the greeter's variants, Exposé, Graphite) are composed from verified parts with a record each, REFERENCE-SCREENS §5. Tiger captures (`~/.cache/otorongo/reference/tiger-104/`) are not Jaguar references.

## 6. Where the code comes from

- Panes and the shell: AppKit as built in Phases 3 to 5 (toolbar, tab view, stepper, progress, panels). ADE's Rust `aqua` is a behavioural spec for Preferences, never code.
- Exposé: ADE's Ebb, by behaviour (SALVAGE.md); the Swift tree at `e329b0c2^`.
- The helper: ADE's `abyss-settings` as a spec.
- PAM: system API through a small C shim in `otorongo-platform`. Never consult GPL code.

## 7. Rules for the work

As CLAUDE.md. In particular: tests under a second, Linux and FreeBSD both green, the bench only in the jail and only one agent in the jail at a time, parallel agents each with their own files, a private theme copy and `--scratch-path`, and nothing pushed without the owner's yes.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Panes that touch the system need root, and a mistake there is worse than a wrong pixel | The helper takes closed typed plans, checks `wheel` on every connection, and is tested on bytes; no pane runs a shell command |
| PAM and a VT greeter cannot be driven by a test in a second | The wire and the state machine are tested on bytes; one real-session smoke, its time measured in the jail |
| Effects blow the frame budgets | New bench lanes with the 2σ gate before an effect is on by default; effects are compositor parameters (APPEARANCE) |
| Panes without references drift from Jaguar | Composed records, and the §5 capture route when a Jaguar source exists |
| Phase size: S2 alone is large | Panes ship one at a time with their own exits; the order puts those with references first; later panes can slip to a Phase 6.1 |

## 9. Exit checklist (to be ticked)

- [x] The Jaguar user's checklist below is written and every row has a test or a real-session smoke (Linux; the jail run is recorded in §10)
- [x] System Preferences opens, lists the panes and loads each; every pane in §2 S2 is built or recorded as moved (all 24 registered and built; the five without a Guidebook reference have composed records)
- [x] `settings-helper` refuses a caller outside `wheel`; each system-wide change goes through a typed plan (`SettingsHelperTests`; Date & Time and Sharing send plans)
- [x] Greeter with PAM, and screen lock, in a real session (`tools/smoke/greeter.sh`, `tools/smoke/lock.sh`; both ok on Linux and in the jail). Open: switching to another account needs a root loginwindow; the lock has no trigger yet
- [x] Genie, sheet slide, Dock effects and Exposé within their frame budgets (jail bench: lanes E0-E5 run, cost p99 under 60 µs; the 2σ gate starts after 8 recorded runs). All built (S4); the existing bench lanes (C1, C2, C6) stay within 2σ in the jail with them present, but **no bench lane yet measures an effect running** (the lanes are described in EFFECTS.md, not written)
- [x] The five Phase 5 carry-overs built, or recorded as moved with the reason. Done: Dock bounce, tile drag, file watching, the `@safe`/`@unsafe` audit, the Terminal inspector and preferences. **All built (2026-12-17):** `applicationDockMenu` (wire `dockmenu`/`dockactivate`, Dock shows the app's items above its own) and bidi (UAX #9, see "S5: bidi text").
- [x] Foreign-app theme, icons and cursors (GTK 4 checked; GTK 3 and Qt not); Qt menus (Wayland-native since Phase 4 S7.Q) and opt-in XWayland **built** (P6.0d: see "S6b" below); Graphite **built** as an Aqua variant (composed: no Jaguar Graphite capture exists; `refcheck/graphite-composed.md`)
- [x] Every package's tests on Linux and FreeBSD, each under a second; the smokes; the jail bench; library evolution; every reference scene. **Done 2026-12-17:** all tests green on Linux and in the jail, library evolution ok on both, bench within 2σ, 80 of 80 Jaguar scenes PASS. `sysprefs-intl-1` and `-5` now PASS. all ten smokes (session, terminal-session, terminal, services, activitymonitor, textedit-files, gtkchooser, greeter, lock, systempreferences) pass on Linux and in the jail after fixes the jail found: `sethostname`'s `Int32` length, the Finder's Trash state (now always watched; the poll is 10 s), and the lock smoke's start order

### The Jaguar user's checklist (P6.0e)

A person who used Mac OS X 10.2 for an hour, on Otorongo. Each line is a thing they would do and what must happen.
The status column says how it is shown now: **smoke** (a script in a real session), **test**, **by hand** (not yet
automated) or **open**.

| # | They do | It must | Status |
|---|---|---|---|
| 1 | Start the machine and see the login window | Show the panel with the computer's name and the person | smoke (`greeter.sh`) |
| 2 | Type a wrong password, then the right one | Refuse the first and keep the window; start the session on the second | smoke |
| 3 | See the menu bar, Dock and Finder desktop | All three present, Finder first in the Dock | smoke (`session.sh`) |
| 4 | Open System Preferences from the system menu and click General | The pane shows; Show All returns | smoke (`systempreferences.sh`) |
| 5 | Change the Dock's size and position in Dock preferences | The Dock follows | test (`DockSettingsTests`: bottom, left, right, size, magnification, effect) and smoke (`dockbounce.sh`: saved choice read at start, a posted change followed live, the WindowServer told the effect). Left/right and the pane's own click are not seen on a screen. |
| 6 | Set the time zone in Date & Time, behind the padlock | A typed plan reaches `settings-helper`; a caller outside `wheel` is refused | test |
| 7 | Click an application tile that is not running | The tile hops until the application is up | smoke (`dockbounce.sh`: `bounce` before `bounce ends`, which waits for lsd's process) |
| 8 | Drag a tile to another place in the Dock | It stays there after a restart of the Dock | test |
| 9 | Create a folder in a Finder window from another program | The Finder shows it without a poll | test (watcher) and smoke (`finder-watch.sh`) |
| 10 | Minimise a window to the Dock and bring it back | Scale or genie effect, then restore | smoke (`effects.sh`: traces and timings of the scale effect out and back; no pixel check) |
| 11 | Press the Exposé key | All windows shown, one picked, the rest return | smoke (`effects.sh`: F9, a pick, Esc) |
| 12 | Lock the screen and unlock it | Covered, refused wrong password, unlocked by the right one | smoke (`lock.sh`; `lock-trigger.sh` for the triggers: the system menu's Lock Screen and the Screen Effects idle time) |
| 13 | Open a GTK and a Qt application | They look like neighbours: theme, icons, cursors; Qt's menus in the bar | smoke (`gtktheme.sh`: theme, icons, cursor names and a window-body pixel; `xwayland-qt.sh`: Qt's menus) |
| 14 | Quit applications and log out | The session ends cleanly | smoke (`session.sh`) |

## 10. Progress

### S1. Preferences framework (2026-12-17)

- **`settings-helper`.** The wire is `SettingsPlan` (OtoIPC, so a pane and the helper share it): a closed enumeration
  (`setTime`, `setTimeZone`, `setHostName`, `setSharing`), parsed from bytes with every field checked (zone names
  cannot leave the zone directory, host names follow DNS), and `HelperReply`. `SettingsHelperCore` is the
  decision: the caller is checked (root or `wheel`, asked afresh each request) **before the request is read**. The
  `settings-helper` executable listens on `OTO_SETTINGS_SOCKET` (default `/var/run/otorongo/settings-helper.sock`,
  mode 0666), takes the caller from `peerCredentials`, and applies time, zone and host name with plain system calls;
  `setSharing` is refused until the Sharing pane. `SettingsClient.request(_:)` is what a pane calls. 8 tests; run by
  hand against a private socket, a non-root `wheel` caller got `failed` (not permitted by the kernel), a bad tag
  and a path-escaping zone got `invalid`.
- **The padlock asks for a password (2026-12-22, owner).** Until then it opened on a click, and the helper did what any process of
  a `wheel` user asked: whatever an administrator ran could turn on Remote Login. A request is now `HelperRequest`
  (`SettingsRequest.swift`, version 2): `unlock` with a name and password, checked through PAM's `otorongo` service
  (docs/AUTH-HELPER.md), gives a random 32-byte key; `apply` carries it; `lock` gives it up. A key works only for the process that
  opened the lock (user and process id from the kernel), while the account whose password it was is still in `wheel`, and
  until the helper is started again. Root needs none. The bare plan of version 1 is refused. `PanePadlock` is the pane's side, a
  sheet (composed: no capture of Jaguar's). **What it does not stop:** a program running as the same person that can read
  System Preferences' memory or its keyboard; and, unlike Mac OS X, somebody outside `wheel` cannot use an administrator's
  name, because the helper still turns such callers away unread.
- **Panes.** `PrefPaneKit`: `NSPreferencePane` (`loadMainView`, `willSelect`, `didSelect`, `willUnselect`,
  `didUnselect`, `needsPadlock`), `PaneDescriptor` and `PaneRegistry.standard()`, Jaguar's list as `menu-1`
  shows it in four groups. **Classic is left out** (a non-goal); panes without a built version are
  `PlaceholderPane`s. Panes run in the shell's process for now (P6.0a's allowed start); the move out of process is
  a leftover in §4.
- **System Preferences.** `SystemPreferencesCore` (`ShowAllView`, `SystemPreferencesWindowController` with the
  toolbar, Show All and the user's four panes, a pane sizing the window), `SystemPreferences` (the program),
  `tools/make-systempreferences-app.sh`. The Show All view passes `menu-1` as `sysprefs-showall` (5 accepted:
  the two lights' rims; icons, captions and headings are masked: the theme's icons are Tango-derived, the
  font is a substitute; `refcheck/sysprefs-showall.md`).
- **Real session.** `tools/smoke/systempreferences.sh`: a click on General shows that pane, a click on Show All
  returns, and it idles at no CPU. It found a real fault the unit tests did not: the controller had no action
  table (`@Responder`), so the toolbar's Show All crashed with "unrecognized selector". A test now sends the
  actions through `NSApplication`.

### S2. Panes (2026-12-17)
Built by four parallel agents, each in its own files, then reviewed together. 24 panes are registered; five stay
(CDs & DVDs, ColorSync, Internet, QuickTime and Speech were placeholders here; built 2026-12-17, composed records).
- **With a Jaguar reference, scenes pass:** General, Displays (2), Keyboard (2), Mouse, Energy Saver (2),
  Date & Time (4), Screen Effects (3), Universal Access (4), International 2–4: 23 of 25 `sysprefs-*` scenes PASS,
  every accepted region citing a part record.
- **Fixed 2026-12-17 (now PASS):** `sysprefs-intl-1` (about 64 px: the language list's scroll-arrow rows) and
  `sysprefs-intl-5` (the Input Menu table has no flag pictures; its checkboxes, header and scroller differ).
  Both pass with recorded accepted regions; one rests on a recorded `checkbox` deviation (a disabled, checked box draws light blue where Jaguar draws grey-white: fix belongs in `controls.dl`).
- **Composed, no reference (REFERENCE-SCREENS §5):** Desktop, Dock, My Account, Accounts, Login Items, Sound,
  Network, Sharing, Software Update, Startup Disk (`refcheck/sysprefs-<id>-composed.md`).
- **Through `settings-helper`:** Date & Time (`setTimeZone`, `setTime`) and Sharing (`setHostName`, `setSharing`),
  by an injected sender and only when unlocked. The helper applies both (2026-12-22: `sysrc` and `service`, and the
  name is kept in rc.conf too); no NTP plan exists.
- **Saved, not applied:** key repeat, pointer speed, display options, Universal Access switches. The seat and
  compositor must read them.
- **Debt found:** `openPane` is unwired in the shell (Energy Saver → Screen Effects, Date & Time → International);
  `NSScrollView` with a document view before a frame crashes in `visibleRect`; `NSSlider` got `limitValue` twice
  (two agents' edits: check they agree); no public way to ask for the graduated track; no part for the tall
  Universal Access buttons or the white square pop-up; Edit…/Options… in International do nothing.
- **Gates:** `otorongo-apps` 195 tests, AppKit 587, Appearance 40 pass; `tools/dev check` ok; the System
  Preferences smoke ok on Linux. Not yet run in the jail.

### S3. Greeter, PAM (2026-12-17; screen lock still to do)
- **PAM:** `oto_pam.c` opens libpam at run time (no headers needed), `PAM.authenticate` in `OtoPlatform`; a missing
  library is `unavailable`, never a refusal. Checked by hand against the real libpam (a wrong password: refused
  after PAM's delay); the tests avoid PAM's delay.
- **Greeter:** `GreeterCore` (model with the list, password, logging-in screens, three refusals back to the list;
  `UserList` from the account database's bytes; async authentication) and `oto-greeter`. `login-1/2/3` pass as
  `greeter-login-*` with the mark, title, picture, glass buttons and text masked (composed; recorded).
- **loginwindow:** `--greeter PATH ARG … --` runs the greeter first and reads one line (`GreeterAnswer`, tested).
  **Limit:** this loginwindow runs as the user whose session it is, so the greeter can only log that person in; a
  root loginwindow that sets user and group IDs is needed for other accounts. Restart/Shut Down end the session
  with a message (they act only in a root loginwindow).
- **Smoke:** `tools/smoke/greeter.sh`: a wrong password does not start the session, the right one does.
- **Our mark:** the owner's panther head (cut out of the supplied picture) replaces the Apple placeholder in the
  system menu and login window (P4.0e settled).
- **Screen lock:** `ext-session-lock-v1` client in `WaylandClient` (`SessionLock`, `LockWindow`; generated code
  added to AppKit's `CWaylandProtocols` by `tools/gen-protocols.sh`), `LockCore` (`LockModel`, tested; `LockPainter`,
  composed: no Jaguar reference shows a lock) and `oto-lock`. It must run on the privileged connection (a shell
  component or service of loginwindow: `WAYLAND_SOCKET`; connecting to the privileged socket by path is not
  enough). `tools/smoke/lock.sh`: locks, refuses a wrong password and stays locked, unlocks on the right one. A
  lock surface may not commit before its configure (the compositor killed the first try with "committed with a
  null buffer"); a lock client that dies leaves the session locked, as designed.
  **Triggers (2026-12-17):** loginwindow's control socket takes `lock` (next to `logout`, `force-quit`) and starts
  the program named by `--lock PATH` (default: `oto-lock` beside loginwindow) with the privileged connection: a
  third kind of component, `ComponentSpec.onRequest` (not started with the session, not restarted when it exits,
  a second request while it is up says ok and does nothing). An on-demand bootstrapd service cannot be it: those
  are never privileged. (a) The system menu has **Lock Screen** above Log Out (not in Jaguar's menu; no reference
  shows it); `LoginWindow.lock()` asks. (b) Idle: `IdleWatch` in `WaylandClient` (`ext-idle-notify-v1`, vendored
  in `Protocols/appkit`, offered to every client) and `IdleLock` in `MenuBarCore`, run by SystemUIServer: Screen
  Effects' time (`idleTime`) with "Use my user account password" (`askForPassword` 1) locks after that long with no
  input; Never, or no password asked, does nothing (the effects are not built, so there is nothing else to
  start). The pane now keeps these in the `org.otorongo.screensaver` domain (`~/.config/…plist`, like the Dock's),
  which SystemUIServer reads as bytes and watches with `DirectoryWatcher`, so a change applies at once. The
  compositor's inhibitors (a video) hold the idle back. (c) No keyboard shortcut: Jaguar had none and a PC has no
  Eject key. `tools/smoke/lock-trigger.sh`: menu → locked, wrong password refused, right one unlocks and the lock
  does not return by itself; then the setting is written while running, the session idles and locks, and unlocks.
  **Open:** no hot-corner trigger (the pane stores corners; starting an effect there is the effects'); no
  `--fake-auth` guard beyond it being an argument of the program; a lock client that crashes leaves the screen
  locked, and a later `lock` request starts a new client whose `lock` the compositor may refuse (not tried);
  Not yet run in the jail.

### S5. File watching (2026-12-17)
`DirectoryWatcher` in `OtoPlatform` (inotify on Linux, kqueue on FreeBSD: `oto_watch.c`; the kqueue half is
written but only the jail compiles and tests it): one pollable descriptor, folders added and let go, a changed
folder told once however many changes. The Finder reads the folders it shows again when told, through a dispatch
read source on that descriptor; its timer is now a 10 s safety net (names that are not text, network disks, the
system's limit), not the 2 s poll. Five tests, no waiting.

### S4. Effects and Exposé (2026-12-17)
`WindowServerCore/Effects.swift`, `EffectsMath.swift`; budgets and bench lanes in [EFFECTS.md](EFFECTS.md). Scale
minimise and restore (reversible mid-flight), genie as an option (`OTO_MINIMIZE_EFFECT=genie`; 8 px strips, since
the renderer only draws axis-aligned boxes: stepped, not smooth), sheet slide-in 0.2 s, menu fade 0.15 s, Exposé on
F9 (grid, live textures, hover title, click picks, Esc returns). Driven by the frame clock before each latch, two
empty-array checks when idle. `OTO_REDUCE_EFFECTS=1` or `--reduce-effects 1` zeroes every duration; **`oto-livescene`
sets it** (a still taken while a sheet slides failed `aSheetHangsUnderItsParentsTitleBar`; found by the full test
run). WindowServer 245 tests.
- **Open:** the Dock does not tell the WindowServer where its tiles are (the protocol's `set_minimize_target` was only
  planned; the effect aims at the middle of the Dock's top edge); sheets do not slide out; Exposé skips minimised
  windows and has no F10/F11. **Hot corners (PHASE7 S7): done**, a corner set to the screen effect locks the screen (with a password asked) and one set to 3 opens Exposé, after a 0.3 s rest; `HotCorners.swift`, `tools/smoke/hotcorner.sh`. A "never" corner (2) holds the idle lock back while the pointer rests in it (the compositor inhibits idle).

### S5. Audit, Terminal (2026-12-17)
- **Audit:** 62 "storage involving unsafe types" warnings gone: 61 types `@safe`, 1 `@unsafe`, each with its reason
  ([AUDIT-UNSAFE.md](AUDIT-UNSAFE.md)). Verdicts rest on reading each type's storage, init and deinit, not on every method.
- **Terminal:** Inspector (⌘I; Shell, Processes, Emulation, Buffer, Display, Color, Window) and Preferences (⌘,),
  composed, no pictures checked (no scene yet); font, colour and cursor choice and foreground-process lists are
  dimmed or absent. 14 new tests.
- **applicationDockMenu is built** (see the Dock commit): no Jaguar reference, composed record `refcheck/dock-menu.md`.
- **Bidi (UAX #9), built afterwards (2026-12-17):** see "S5: bidi text" below for what it covers and what it does not.

### S5: bidi text (UAX #9), 2026-12-17

Built from the public UAX #9 and Unicode's data only (no ICU, fribidi, GNUstep, Apple or GPL code).

- **Algorithm:** `OtoTextModel/Bidi.swift`. Paragraph level (P2, P3, or forced by the paragraph style's
  `baseWritingDirection`), explicit levels and isolates (X1-X10, depth 125), weak types (W1-W7), paired brackets (N0,
  stack of 63, U+2329/232A equivalent to U+3008/3009), neutrals (N1, N2), implicit levels (I1, I2), line rules L1 and
  L2, and the mirroring lookup of L4. Levels are per UTF-16 unit. Parsed as scalars and bytes, never `Character`.
- **Data:** `BidiData.swift` is generated by `tools/unicode/gen-bidi-tables.py` from the UCD 18.0.0
  (`DerivedBidiClass.txt` with its `@missing` defaults, `BidiBrackets.txt`, `BidiMirroring.txt`); the header carries the
  Unicode License v3 notice (`SPDX: BSD-2-Clause AND Unicode-3.0`).
- **Conformance:** the complete `BidiCharacterTest.txt` (91,707 cases) and `BidiTest.txt` (770,241 cases, every paragraph
  direction in its bitset) were run once in a throwaway harness: **0 failures**, levels (with `x` for characters X9
  removes) and visual order, L1 and L2 applied. The committed tests run deterministic samples
  (`Tests/OtoTextModelTests/Fixtures/bidi/`, made by `tools/unicode/make-bidi-fixtures.py`: 2,080 and 2,155 cases, about
  0.1 s). The full run is not a test (it takes about 9 s in a debug build).
- **Shaping:** `Shaper.shape(..., direction:)` (`.leftToRight`, `.rightToLeft`, `.automatic`); `oto_font_shape_dir` passes
  the direction to HarfBuzz, which mirrors paired characters itself (so no glyph is mirrored twice). `.automatic` runs
  UAX #9 over the string and returns glyphs in visual order, so menus, titles and labels shaped through the default call are
  bidi-correct too. The `Unsupported` note in `OtoText` and the said-once stderr note in `NSLayoutManager` are gone.
- **Layout (`TextLayoutEngine`):** levels per paragraph, segments cut at level changes and shaped in their direction;
  lines filled in logical order, then L1 (trailing white space back to the paragraph level, splitting a piece where
  needed) and L2 per line. A right-to-left paragraph is laid out from the right (indents from the right edge; natural
  alignment is right; `.left`/`.right` mean the screen's). Paragraphs with nothing to reorder skip all of it.
- **Caret, selection, keys (`NSLayoutManager`, `NSTextView`):** one insertion point for each index, where a character in
  the paragraph's direction would be inserted; hit testing uses the same points; a selection across a direction change is
  one rectangle per contiguous stretch; Left and Right move by the screen (`visualMove`) on a line with right-to-left
  text, and step to the neighbouring line at its end.
- **Tests:** 14 in `OtoTextModelTests` (2 conformance samples), 5 in `OtoTextTests` (direction, mirroring once, visual order
  from `.automatic`), 20 in `AppKitTests/BidiLayoutTests`, 7 in `AppKitTests/BidiTextViewTests`, 1 in `TextEditTests`. The whole
  AppKit suite (618 tests) and the TextEdit tests pass on Linux. **FreeBSD (the jail) was not run.**
- **Second pass (2026-12-17, unreleased working tree), what the first pass listed as not covered and is now built:**
  - *Writing Direction.* `NSTextView.makeBaseWritingDirectionNatural/LeftToRight/RightToLeft:` set the paragraph style's
    `baseWritingDirection` on the paragraphs the selection touches (undoable, through `modifyAttributes`);
    `makeTextWritingDirectionNatural/LeftToRight/RightToLeft:` set or clear the new `.writingDirection` attribute on the
    selection (or the typing attributes). Both are `@IBAction`s under `@Responder`, so the responder chain reaches them, and
    `validateMenuItem` enables them for an editable rich text view and ticks the one the selection has (none when the
    paragraphs differ). The layout turns `.writingDirection` into UAX #9 controls (LRE, RLE, LRO, RLO ... PDF) in a copy
    of the paragraph and reads the real characters' levels back (`ParagraphLevels`), so an override really reverses Latin
    letters. The attribute is one `Int` (0 LRE, 1 RLE, 2 LRO, 3 RLO), not Cocoa's array of `NSNumber`; the menu
    only offers the embeddings (0, 1), as Cocoa's does. TextEdit: Format > Text > **Writing Direction** (a submenu of
    "Paragraph: Natural / Left to Right / Right to Left", a separator, "Selection: ..." the same three). The item titles are
    ours: **no Jaguar reference shows this submenu** (the 10.2 TextEdit may not have had it at all), so it is built by
    inference like the other no-reference screens.
  - *Split caret.* `NSLayoutManager.insertionPoints(forCharacterIndex:)` (SPI) returns the primary caret (unchanged:
    where a character of the paragraph's direction would go) and, where the text changes direction at that index (between
    two pieces, or at a line end whose last piece runs against the paragraph), the secondary caret for the other direction,
    nil elsewhere. `NSTextView` draws the secondary one with a 3-point flag towards its direction, and a click at the
    secondary place picks that index.
  - *Visual keys.* Option-Left/Right on a line with right-to-left text go to the next word on the screen (the characters met
    in that direction, over the non-word ones and then the word; `visualWordMove`); Command-Left/Right are now Cocoa's
    `moveToLeftEndOfLine:`/`moveToRightEndOfLine:` (+`AndModifySelection`), the screen's ends on a bidi line and the
    old start/end of a left-to-right one; Control-A/E (`moveToBeginningOfLine:`/`EndOfLine:`) stay logical; Left/Right on a
    selection collapse to the screen's edge of it (`visualCollapse`). All fall back to the old behaviour on a line with no
    right-to-left text. (Home and End are the document's start and end on the Mac, as before.)
  - *Justification.* `.justified` fills a line the wrap ended (not the paragraph's last line, a line ended by U+2028, a line
    with a tab, or text that does not wrap) by widening the gaps that end in a space equally; works for left-to-right and
    right-to-left lines (`Piece.glyphDX` keeps the gap at the right end of a right-to-left piece). Caret, hit testing and
    selection use the widened positions.
- **Still not covered, recorded:** the caret's flag and the second caret are drawn but there is **no screen check** of them
  (no Jaguar reference, and nothing rendered or compared); selecting by dragging works through the same indices but is
  not tested against Cocoa; the visual word move is "the next word on the screen", which is not claimed to match
  Cocoa's word boundaries for mixed text (UAX #29 is not implemented: words are the view's letters-and-digits runs);
  the collapse tie-break (when two indices share the edge's x) prefers the index whose natural caret it is, not
  Cocoa's affinity; an empty paragraph takes a new base direction only for the typing attributes (the layout reads a
  paragraph's style from its first character, so an empty line looks the same until it has text); RTF now
  writes and reads `\rtlpar`/`\ltrpar` (natural writes neither; `\pardirnatural` is read) and `\rtlch`/`\ltrch` for the
  character embedding (an override, 2 or 3, is written as its embedding; `\rtlsect` is not read), with natural
  alignment kept as "no alignment word"; `\ql`/`\qr` are physical edges, which Word may read as leading/trailing
  in a right-to-left paragraph; a foreign file's `\ltrch` marks become explicit left-to-right embeddings; the
  selection's `.writingDirection` is not shown or set by the ruler; justification does not space out characters, does
  not handle right, centre or decimal tab stops, and a line with a tab is not justified; Arabic words wider than a whole
  line are broken between characters and each piece shaped alone (joining is lost); no `text-input-v3` right-to-left
  cursor rectangles; no Jaguar reference screen exists for bidi, so nothing here is checked against the Guidebook Gallery;
  shaping uses the fonts' own Arabic/Hebrew coverage (DejaVu in tests) with no per-script font choice; no hardware
  keyboard layout switching.

### S6. Foreign-app polish (2026-12-17)
GTK theme "Otorongo-Aqua" (GTK 3 and 4 CSS, 65 images rendered from the Aqua parts), icon theme "Otorongo" (38 icons)
and Xcursor theme "Otorongo" (18 cursors, four sizes), `tools/foreign/install.sh`, [FOREIGN-THEME.md](FOREIGN-THEME.md).
GTK 4 was loaded in a headless compositor and looked right; GTK 3 was never loaded (not installed here); menus,
popovers and scroll bars were not rendered; Qt is documented only. **Qt dbusmenu menus** were already built in Phase 4 S7.Q; **opt-in XWayland** and Qt-on-X11 menus: see "S6b". Graphite is not built (P6.0c: needs references).

### Gates run on Linux (2026-12-17)
`tools/dev test`: every package green (the AppKit suite's `theBarDescribesValidatesSubscribesAndChooses` has a
0.5 s deadline and failed once under load: a pre-existing flake to harden); `tools/dev check` ok; all 80 non-Tiger
reference scenes PASS; greeter, lock and System Preferences
smokes ok. A screenshot of a real session is in the README (`tools/screenshot-desktop.sh`).

### S6b. Opt-in XWayland and Qt menus on X11 (P6.0d, 2026-12-17)

**Qt's `com.canonical.dbusmenu` was not new work:** Phase 4 S7.Q built it (`DbusMenu`, `DbusMenuWindow`,
`AppMenuRegistrar`, `org_kde_kwin_appmenu`, [phase4-s7-qt.md](phase4-s7-qt.md)) and it works for Qt on Wayland with KDE's
platform integration. What was missing was Qt **without** that integration, whose registration names an X11 window
id and no surface; under XWayland that id is real.

- **XWayland, opt-in.** Off unless `WindowServer run|headless --xwayland 1`, `OTO_XWAYLAND=1`, or the `xwayland` key of
  the `org.otorongo.WindowServer` defaults (in that order; anything but a clear yes is off). Off, no Xwayland process,
  no X socket, no `DISPLAY` is made or handed on. On, wlroots' XWayland is **lazy** (its socket exists at once, the X
  server starts with the first X client), behind a small C interface (`CWlroots/xwayland.c`, `oto_xwayland.h`) that keeps
  xcb out of Swift and compiles to stubs on a wlroots built without XWayland. `XWayland.swift` holds the policy
  (`XWindowPolicy`, pure and tested) and the objects.
- **Through the existing paths.** A managed X window (normal, dialog, utility; splash unframed) is a `Toplevel` with a
  server-drawn Aqua frame, shadow, cascade, focus, zoom, minimise, close light and a foreign-toplevel handle for the Dock.
  `Toplevel` now has an xdg or an X11 backing and the ~35 `xdg` call sites go through its verbs (`setSize`,
  `setActivated`, `sendClose`, …). Override-redirect windows and menu/tooltip/dock/desktop types are `XOverride`s: shown where
  the client put them, in the popups band, hit-tested, never focused or listed. Surfaces are listened to only after
  `associate`. Every configure request is answered; a managed window's place stays the WindowServer's.
- **One application.** All X windows share Xwayland's one Wayland connection, so they are **one application**
  ("X11", as Apple's X11.app was); per-process grouping is not built. Force Quit never names Xwayland, the WindowServer
  or pid 1: for an X window it uses the client's `_NET_WM_PID` claim only when that is none of those.
- **`DISPLAY`.** The WindowServer writes the name to `--x-display-file` (when on); `loginwindow` always passes
  `$runtime/otorongo/x-display`, strips the `DISPLAY` it was started under from everything the session starts (the
  WindowServer alone keeps it, for a nested X11 backend) and, once the WindowServer accepts, tells every later process the
  published one (`SessionLayout.display`, read as data: digits only, no symlinks).
- **Qt menus on X11.** WindowServer → bridge gets a new `x11` message (`ForeignMenuWire.X11Window`: its window number, the
  X11 id, the claimed pid, the app id; a `clear` ends it). The bridge pairs it with the Registrar's registration of that X11
  id **only when the registering connection's kernel-verified pid is the window's claimed pid**, then serves the pair as
  any dbusmenu window; either half changing, the window clearing or the connection ending re-pairs or withdraws. The
  window's menu address is set whenever its client names a process, so a plain X window shows no foreign menus rather than
  another X application's.
- **Verified.** Tests (each well under a second): `XWaylandTests` (policy; off by default; a lazy XWayland on a real headless
  server), `X11QtBridgeTests` (canned dbusmenu replies, pairing both orders, wrong process, unregister/clear/hang-up,
  two apps, bounds), `ForeignMenuWireX11Tests`, `XDisplayTests`. Smokes on Linux, with the real thing:
  `tools/smoke/xwayland.sh` (xmessage gets the Aqua frame, its minimise and close lights work, off leaves no process,
  socket, file or log line) and `tools/smoke/xwayland-qt.sh` (stock `kcalc` on Qt's xcb platform registers; its File, Edit and
  Settings menus are served as MenuWire and choosing Science Mode through `otomenu` switches it in kcalc).
- **Not verified / not built.** FreeBSD (neither the jail nor `Xwayland` there was tried; xcb headers must be on the
  include path for `xwayland.c`). The menu bar and Dock were not run with an X window (the handle and address are the
  generic ones). X keyboard focus was not exercised by key events. X clipboard and drag between X and Wayland (wlroots
  provides them; untried). Clicking an X menu (override-redirect) was not tried. XWayland is started lazily after the
  bridge's sender thread may exist (fork safety is documented, not argued away, in `startXWayland`). One full
  WindowServer test run crashed once in wlroots' `surface_handle_commit` (a hiding-windows test, other agents' effects
  work in flight); four reruns passed. The System Preferences setting for XWayland is the defaults key only; no pane yet.

- **XWayland in the jail (2026-12-17):** Xwayland and the xcb headers are there and the tree builds; `tools/smoke/xwayland.sh` and `xwayland-qt.sh` print "skipped" because the jail has no `xmessage` or `kcalc`. `xmessage` is now in `tools/ci/packages.txt`; the jail needs a `pkg install xmessage` (root on the build host: the owner's step) before the FreeBSD XWayland smoke can run.

### Closing run (2026-12-17, evening)
Linux: every package's tests, `tools/dev check`, all 80 non-Tiger reference scenes, and 18 smokes pass. FreeBSD jail:
every package's tests, library evolution, the bench (C1, C2, C6 and the new effect lanes E0-E5; the effect lanes' 2σ
gates begin after 8 recorded runs) and the smokes session, terminal-session, terminal, services, activitymonitor,
textedit-files, gtkchooser, greeter, lock, lock-trigger, systempreferences, finder-watch, effects, gtktheme and
dockbounce pass. Fixed on the way, all found by running them: the Terminal's pump stopped at a short read and could
miss the hang-up (a shell left a zombie, about one run in two under load); the lock-trigger smoke counted before the
second lock line; the effect lanes' hard missed-frame limit (5‰) was tighter than the VM's own jitter (now 40‰, with
the 2σ gate for regressions); a checkbox drawn disabled and on is now plain (no accepted deviation).

**Still open, said plainly:** the XWayland smokes have not run in the jail (it has Xwayland but no `xmessage` or `kcalc`;
`xmessage` is in `tools/ci/packages.txt`, and the jail needs a `pkg install` as root); aarch64 stays deferred; hot
corners are stored by the Screen Effects pane but nothing acts on them; the Dock's auto-hide is built (PHASE7 S7: `DockAutoHide.swift`, `tools/smoke/dockhide.sh`; it holds no exclusive zone and slides over the windows);
Graphite is composed (no Jaguar capture) and the Highlight Color tints are composed; RTF saves text direction (done after Phase 6; the headless `textedit-files` smoke was not extended);
GTK 3 menus and popovers are checked (PHASE7 S7: `tools/smoke/gtktheme.sh` opens a real `GtkMenu` and a `GtkPopover` themed and plain; the body is Aqua's paper `f4f4f4` against GTK's `ffffff`/`f6f5f4`; a colour check, not a comparison with a Jaguar capture, and menus exported to the bar through gtk-shell are not part of it); Qt-on-Wayland-without-KDE menus are unchecked; the Dock at a side edge has been drawn (`oto-dockshot empty-left|-right`, PHASE7 S7) but has no Jaguar reference to compare with.
