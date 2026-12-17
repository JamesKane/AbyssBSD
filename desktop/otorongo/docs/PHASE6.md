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

**P6.0c: Graphite.** A colour variant of Aqua (APPEARANCE §: the `graphite` state), not brushed metal. The gallery set has no Graphite reference. *Recommendation:* add the state to the parts that have one in 10.2 (buttons, scroll bars, pop-ups, selection), mark every part "composed" in its record, and write recipes when a capture exists (the G4 runs Tiger; a Jaguar source is still owed).

**P6.0d: Qt menus and XWayland.** ROADMAP open question 2. *Recommendation:* both on, XWayland opt-in; restore Qt's `dbusmenu` through the existing `dbus-bridge`.

**P6.0e: the checklist.** *Recommendation:* write it in §9 before S2 is far along, from the 10.2 user's first hour: log in, set Appearance, Dock and Date & Time, lock and unlock, minimise to the Dock, Exposé, open a GTK and a Qt app, quit and log out.

**P6.0f: carry-over scope** (decided by the owner 2026-12-17): all five S5 items ride along.

## 4. Inherited debt

| Item | From | Where it lands |
|---|---|---|
| Sheets, the Save form and the colour panel are composed, unverified (owner closed Phase 5 on this exception) | PHASE5 | When a Jaguar capture exists (installer or the PowerBook); not before. The colour wheel, picker toolbar and search field are not built |
| Right-to-left text is laid out left to right and said once on stderr | PHASE5 P5.0g | S5 bidi |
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

- [ ] The Jaguar user's checklist below is written (it is) and passes in a real session on Linux and in the jail
- [x] System Preferences opens, lists the panes and loads each; every pane in §2 S2 is built or recorded as moved (24 registered; CDs & DVDs, ColorSync, Internet, QuickTime and Speech stay placeholders, recorded in §10)
- [x] `settings-helper` refuses a caller outside `wheel`; each system-wide change goes through a typed plan (`SettingsHelperTests`; Date & Time and Sharing send plans)
- [x] Greeter with PAM, and screen lock, in a real session (`tools/smoke/greeter.sh`, `tools/smoke/lock.sh`; both ok on Linux and in the jail). Open: switching to another account needs a root loginwindow; the lock has no trigger yet
- [ ] Genie, sheet slide, Dock effects and Exposé within their frame budgets (jail bench). All built (S4); the existing bench lanes (C1, C2, C6) stay within 2σ in the jail with them present, but **no bench lane yet measures an effect running** (the lanes are described in EFFECTS.md, not written)
- [ ] The five Phase 5 carry-overs built, or recorded as moved with the reason. Done: Dock bounce, tile drag, file watching, the `@safe`/`@unsafe` audit, the Terminal inspector and preferences. **Moved to Phase 7, not built:** `applicationDockMenu` (needs an application-to-Dock protocol) and bidi text (UAX #9)
- [x] Foreign-app theme, icons and cursors (GTK 4 checked; GTK 3 and Qt not); Qt menus and XWayland **moved** (P6.0d: opt-in, not built); Graphite **moved** (no references)
- [ ] Every package's tests on Linux and FreeBSD, each under a second; the smokes; the jail bench; library evolution; every reference scene. **Done 2026-12-17:** all tests green on Linux and in the jail, library evolution ok on both, bench within 2σ, 78 of 80 Jaguar scenes PASS. **Open:** `sysprefs-intl-1` and `-5` (recorded FAILs); all ten smokes (session, terminal-session, terminal, services, activitymonitor, textedit-files, gtkchooser, greeter, lock, systempreferences) pass on Linux and in the jail after fixes the jail found: `sethostname`'s `Int32` length, the Finder's Trash state (now always watched; the poll is 10 s), and the lock smoke's start order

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
| 5 | Change the Dock's size and position in Dock preferences | The Dock follows | open (the pane saves; the Dock does not read it yet) |
| 6 | Set the time zone in Date & Time, behind the padlock | A typed plan reaches `settings-helper`; a caller outside `wheel` is refused | test |
| 7 | Click an application tile that is not running | The tile hops until the application is up | test; smoke open |
| 8 | Drag a tile to another place in the Dock | It stays there after a restart of the Dock | test |
| 9 | Create a folder in a Finder window from another program | The Finder shows it without a poll | test (watcher); Finder smoke open |
| 10 | Minimise a window to the Dock and bring it back | Scale or genie effect, then restore | open (effects) |
| 11 | Press the Exposé key | All windows shown, one picked, the rest return | open |
| 12 | Lock the screen and unlock it | Covered, refused wrong password, unlocked by the right one | smoke (`lock.sh`); the trigger is open |
| 13 | Open a GTK and a Qt application | They look like neighbours: theme, icons, cursors; Qt's menus in the bar | open |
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
placeholders (CDs & DVDs, ColorSync, Internet, QuickTime, Speech).
- **With a Jaguar reference, scenes pass:** General, Displays (2), Keyboard (2), Mouse, Energy Saver (2),
  Date & Time (4), Screen Effects (3), Universal Access (4), International 2–4: 23 of 25 `sysprefs-*` scenes PASS,
  every accepted region citing a part record.
- **Known FAIL, recorded:** `sysprefs-intl-1` (about 64 px: the language list's scroll-arrow rows) and
  `sysprefs-intl-5` (the Input Menu table has no flag pictures; its checkboxes, header and scroller differ).
  Their records say so. Left open for the exit checklist.
- **Composed, no reference (REFERENCE-SCREENS §5):** Desktop, Dock, My Account, Accounts, Login Items, Sound,
  Network, Sharing, Software Update, Startup Disk (`refcheck/sysprefs-<id>-composed.md`).
- **Through `settings-helper`:** Date & Time (`setTimeZone`, `setTime`) and Sharing (`setHostName`, `setSharing`),
  by an injected sender and only when unlocked. `setSharing` is still unsupported in the helper, so Remote Login
  reverts; no NTP plan exists.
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
  **Not done:** a trigger (idle time and the Screen Effects hot corner/"require password" setting should start it
  as an on-demand service), and no `--fake-auth` guard beyond it being an argument of the program.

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
  windows and has no F10/F11 or hot corners.

### S5. Audit, Terminal (2026-12-17)
- **Audit:** 62 "storage involving unsafe types" warnings gone: 61 types `@safe`, 1 `@unsafe`, each with its reason
  ([AUDIT-UNSAFE.md](AUDIT-UNSAFE.md)). Verdicts rest on reading each type's storage, init and deinit, not on every method.
- **Terminal:** Inspector (⌘I; Shell, Processes, Emulation, Buffer, Display, Color, Window) and Preferences (⌘,),
  composed, no pictures checked (no scene yet); font, colour and cursor choice and foreground-process lists are
  dimmed or absent. 14 new tests.
- **Still not done from the carry-overs:** `applicationDockMenu` (a protocol between an application and the Dock) and
  bidi text (UAX #9: still the said-once note).

### S6. Foreign-app polish (2026-12-17)
GTK theme "Otorongo-Aqua" (GTK 3 and 4 CSS, 65 images rendered from the Aqua parts), icon theme "Otorongo" (38 icons)
and Xcursor theme "Otorongo" (18 cursors, four sizes), `tools/foreign/install.sh`, [FOREIGN-THEME.md](FOREIGN-THEME.md).
GTK 4 was loaded in a headless compositor and looked right; GTK 3 was never loaded (not installed here); menus,
popovers and scroll bars were not rendered; Qt is documented only. **Qt dbusmenu menus and XWayland are not built**
(P6.0d: opt-in; moved to a later phase). Graphite is not built (P6.0c: needs references).

### Gates run on Linux (2026-12-17)
`tools/dev test`: every package green (the AppKit suite's `theBarDescribesValidatesSubscribesAndChooses` has a
0.5 s deadline and failed once under load: a pre-existing flake to harden); `tools/dev check` ok; all 80 non-Tiger
reference scenes PASS except `sysprefs-intl-1` and `-5` (recorded FAILs); greeter, lock and System Preferences
smokes ok. A screenshot of a real session is in the README (`tools/screenshot-desktop.sh`).
