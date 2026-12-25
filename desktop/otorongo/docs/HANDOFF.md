# Handoff: where Otorongo stands (2026-12-01)

Read this first when resuming, then [CLAUDE.md](../CLAUDE.md) (rules and
working practices) and the phase plans it points to.

**Update 2026-12-17 (last of the day): Phase 7 is built except what needs the owner; everything is pushed (`8e516ab`).**
Read [PHASE7.md](PHASE7.md) §9 (the progress log) first. Done: S1 staged install (`tools/stage-install.sh`, `otorongo-session`,
`tools/smoke/staged-session.sh`, which also passes in the jail with every `.build` hidden), S2 `otorongo-bundle` (+ SwiftPM plugin,
Linux only) and thin `make-*-app.sh`, S3 ports overlay (`ports/`: `x11/otorongo`, `devel/otorongo-devel`, `x11/otorongo-foreign`; stage,
check-plist, stage-qa pass in the jail; [PORTS.md](PORTS.md)), S5 docs (Coming from Cocoa, API coverage, user guide, man pages),
S6 samples (Tally, Scribble, TextTools; two-SDK test ran on the Mac Studio), S7 (hot corners, Dock auto-hide, RTF direction, "never" corner
holds back idle, GTK 3 menu and popover smoke, effect-lane 2σ gates live). Also: the `defaults` tool, Undo/Redo through the window,
Finder's Applications place, System Preferences… menu item, PAM service `otorongo` (falls back to `login`), and an SDK that ships
`.swiftinterface` files (`tools/build-sdk.sh`, `tools/smoke/sdk-client.sh`; module `OtoAttributeValue` is now `OtoAttributes`).

**Waiting on the owner (nothing here can be done from the dev box):**
1. `pkg install xmessage kcalc` on the build host (root), for the XWayland and Qt smokes: **S4** (Firefox policy, GIMP, Qt, XWayland jail smokes) is not started because of it.
2. A poudriere run, or a root install in a clean jail, to prove `pkg install otorongo`: the unprivileged `.pkg` files carry no inter-port dependencies.
3. A release tag, then `make makesum` for `distinfo` (the overlay has none).
4. **S8:** the metal run (PHASE2 P2.0b, abyss-build RX 6750 XT, DRM through seatd, a VT) and the 1.0 exit checklist. Do not claim 1.0 before it.
5. Decide: ship the 85 MB shared Swift runtime port with the kits as shared libraries (spike G), or keep the run dependency on `swift6`.
6. Decide: an Exposé choice in the Screen Effects pane (hot corner value 3 is hand-set today).

**Still open, small:** the `.desktop` to `.app` post-install hook is unbuilt; SwiftPM consumption of the SDK (a `Package.swift` that finds it);
GTK menus exported to the bar and Qt-on-Wayland-without-KDE menus are unchecked; the side-edge Dock has no Jaguar reference; Graphite and
Highlight tints are composed; aarch64 waits for a FreeBSD `swift6` aarch64 package.

**Lessons from today:** the jail runs `tools/dev build` before any smoke (smokes use `.build/debug`); the jail has no `/run/user`, so use
`OTO_SMOKE_DIR=/var/tmp/...` there; `tools/ci/build-ports.sh` now cleans first (kept work dirs stage stale files); the jail sync excludes `.build-sdk`;
SwiftPM 6.4 defaults to the swiftbuild system (the SDK build pins `--build-system native`); do not run two `tools/dev test` at once (they block on the
`.build` lock); about eleven `otorongo-appsPackageTests.xctest` processes from `scratch-term` have been hung for hours on the Linux box (stale, safe to kill).
The jail holds ~2.7 GB of ports work (`~/ports`, `~/oto-ports`) and release `.build` directories.

**Update 2026-12-17 (end of day): Phase 6 is built and gated** (see PHASE6.md §9 and §10): 24 preference panes, settings-helper, greeter with PAM, screen lock, window effects and Exposé, GTK/icon/cursor themes, Dock bounce and drag, file watching, `@safe` audit, Terminal inspector and preferences, our panther mark, and a README screenshot (`tools/screenshot-desktop.sh`). Tests, ten smokes, library evolution and the bench are green on Linux and in the jail. **Not built (moved on):** `applicationDockMenu`, bidi, Qt menus/XWayland, Graphite, five placeholder panes, the Dock sending tile rectangles for minimise, screen-lock trigger. Two recorded FAILs: `sysprefs-intl-1` and `-5`. **Nothing is pushed; ask the owner.**

**Update 2026-12-17 (very newest): Phase 6 is drafted** in [PHASE6.md](PHASE6.md) (System Preferences first; the five Phase 5
carry-overs ride along). §3's decisions (P6.0a to e) wait for the owner's ruling; then S1.

**Update 2026-12-17 (newest of all): Phase 5 is complete.** Every §9 box in PHASE5 is ticked. Gates run on Linux and in
the jail: tests (none near a second), `tools/dev check`, seven smokes, library evolution (the script now builds `CGJPEG`),
jail bench C1-C6, and 52 Jaguar scenes. P5.0i riders other than Force Quit moved to Phase 6 (Dock bounce and tile drag,
file watching, spatial windows, the `@safe` audit). Tiger comparison scenes `refcheck/scenes/tiger-*.plist` read
`OTO_REFERENCE_DIR=~/.cache/otorongo/reference/tiger-104` and fail by design: seeds for a later Tiger theme (themes will be
per big-cat version). Nothing is pushed: ask first.

**Update 2026-12-17 (older): Open/Save panels and sheets pass a real session.** `tools/smoke/textedit-files.sh`
(Save sheet, Open panel, Save-changes sheet through the virtual keyboard) is ok on Linux and in the jail, and
found four real faults (no document controller on the responder chain; a document's undo groups never closed
per event; the Save name field not first responder; extension rule), fixed with tests. Details: PHASE5 §10,
"T3, real-session pass". Still unverified against a reference: sheets, the Save form, the colour panel (G4).

**Update 2026-12-17 (newest): T7b, Preview, is built and committed with its decoders.**
`CGImage.decode` (CoreGraphics, `ImageDecoding.swift`) sniffs PNG (cairo), JPEG (libjpeg-turbo through
`CGJPEG`, new jail package `jpeg-turbo`), GIF and TIFF (Swift, from bytes; TIFF: raw, PackBits, LZW with
predictor; grey, bilevel, palette, RGB(A)); `NSImage(data:)` uses it. Licence note: LICENSES.md.
`PreviewCore` (layout arithmetic, document, window with zoom in/out/actual/fit and quarter turns, menus),
`Preview`, `tools/make-preview-app.sh`; 9 + 7 tests, Linux and jail green. **No reference screen**: no
refcheck record yet (a composed record is owed); the menu is inferred. Not done: a real-session run,
EXIF orientation, PDF (deferred by P5.0c). T7a's refcheck failures are listed in the entry below.

**Update 2026-12-17 (newest): T7a, Activity Monitor, passes its reference checks.**
`activitymonitor-tasks-1/2/3` are **PASS with accepted deviations** (records `refcheck/activitymonitor-tasks-*.md`,
rows in `scenes.md`): accepted are the lights, the 13x22 stepper (`stepper@timedate-1`, deviation added), the
scroller thumb ends, the tab ends and junction (`tabs`, label widths) and the open disclosure (`disclosure@tasks-1`,
now checked against `tasks-2`); text areas are masked. Fixes on the way: the list's frame has no top line under a
header, the header corner is 16 wide with the part re-measured (`listheader.corner`, its golden re-frozen),
the grip is two 2-row bars, rows are 18 with a one-pixel gap under the selection
(`selectionLeavesGapBelow`). `tools/smoke/activitymonitor.sh` (headless session; both apps idle, no spinning core)
is ok on Linux and in the jail. Still owed: PHASE5 section 9/10 ticks, a composed record for Preview and Services.

**Update 2026-12-17 (latest): Phase 5 T6, Services, is built, uncommitted.** ([PHASE5 §10](PHASE5.md), "T6"):
`lsd` reads `NSServices`; `ServiceWire` is one more method on every app's `menus.*` service;
AppKit has the Services menu, `validRequestor` and the requestor protocol; TextEdit provides
"New Window Containing Selection" and Terminal/TextEdit text views are requestors.
`tools/smoke/services.sh` is the round trip in a real session (Linux and jail, both ok); the
tests are green on both. **Next: T7** (see PHASE5 §2). Open: the composed record for the
Services menu, and a provider that returns data.

**Update 2026-12-17 (later): Phase 5 T5, Terminal, is built.** ([PHASE5 §10](PHASE5.md), "T5"):
ADE's Swift emulator core brought across as `TerminalEngine` (xterm subset, bytes in),
`TerminalSession` (pty, read source, replies, resize, kill on close), `TerminalView`
(`commandprompt`'s 6 × 14 grid, the 0x55 cursor, selection, copy and bracketed paste),
the window, menus and app, in `otorongo-apps`; `terminal-appkit` passes (17 accepted);
`tools/smoke/terminal.sh` shows `vi` and `top` drawing correctly on Linux **and in the
jail**. **Found on the way:** the jail host now runs FreeBSD 15.2, where closing a
`pdfork` descriptor no longer kills or reaps (PHASE1's 15.1 finding); `oto_child_release`
does both itself now. The jail had to be started after the host's reboot
(`ssh abyss-build 'sh /tmp/make-jail.sh start'` after copying `tools/ci/make-jail.sh`).
Terminal also ran **as the real program in a real headless session**
(`tools/smoke/terminal-session.sh`, Linux and jail), which found that **Control chords
never reached applications** (fixed in `WaylandBackend.key`) and, in the clean full build,
hidden strict-safety warnings in T3's `Sheets.swift` (fixed). **Not done:** TextEdit has
no real-session run yet (its checklist box stays unticked; Terminal's is ticked), the
Terminal inspector and preferences, `make-terminal-app.sh` through lsd. **Next:** T6
(Services), or TextEdit's real-session run.

**Update 2026-12-17: Phase 5 T4, TextEdit, is built, uncommitted and unpushed**
([PHASE5 §10](PHASE5.md), "T4"). New: `OtoRTF` (RTF as bytes), `NSTextStorage(rtf:)`
and `rtf(from:)`, `NSRulerView`, the Format actions on `NSTextView`, the package
`otorongo-apps` (`TextEditCore`, `TextEdit`, `oto-texteditscene`), and the scene
`texteditor-appkit` (passes with 18 accepted). Linux is green (`tools/dev test`, every
package); the jail has run T4's packages (text, appkit, apps, shell: green). **Not done:** TextEdit as a process in a
real session (no smoke; `tools/make-textedit-app.sh` is untried there), the rest of
Jaguar's ruler strip (point field, line spacing, locks, tab types), dragging ruler
markers. Also fixed on the way: an unmarked unsafe use in `WaylandClient/TextInput.swift`
(T1's) that made `tools/dev test` stop at `otorongo-samples`. **Next:** T5 (Terminal) or T6
(Services); the Services exit uses a TextEdit provider (P5.0e), so T6 is unblocked.
Everything below this paragraph dates from before T4.

**Update 2026-12-02:** Phase 5 has begun. Its scope is ruled ([PHASE5](PHASE5.md))
and **T1, the text system, is built** (`UndoManager`, attributed storage,
layout manager, `NSTextView`, `NSFontManager`, the field editor on it, text-input
v3): see PHASE5 §10 for what it does, what was left out and what was run. It is
in the working tree, uncommitted and unpushed.

**Update 2026-12-02 (later):** T2 is committed (`6170141`). **T3, documents,
panels and sheets, is built and uncommitted** ([PHASE5 §10](PHASE5.md), T3):
sheets and drawers, `otorongo-window-v1` (XML, server, client), the Open and
Save panels (the Open one checked against `openfile`, with masks), the
`NSDocument` family, the colour and font panels, and the portal FileChooser
with its `oto-filechooser` program. **Not verified:** sheets, drawers, the colour
and font panels have no reference; `oto-filechooser` must be on `PATH` or named by
`OTO_FILECHOOSER`.

## 1. State in one paragraph

Phases 0 and 1 are done. Phase 2 (WindowServer) is complete headless and
nested, with its **hardware exit open**. Phase 3 (AppKit core) is complete on
Otorongo, with the **Mac half of the two-SDK test partly run**. Phase 4 (the
shell): **stages S1 (groundwork), S2 (the menu bar) and S4 (pasteboard and
services) are done**, S3 (the Dock) but for what its notes moved on, and
**S5 (the Finder)** to its checklist (PHASE4, end of §12's S5 notes). All
is on local `main`; compare with `origin/main` before saying what is pushed
(agents don't push). On
2026-11-30 the owner set the goal of finishing the phase. Since that day
benches run in the jail only. Ask before pushing.

## 2. Waiting on the owner

| Item | What to do | Where it is recorded |
|---|---|---|
| **Two-SDK test, Mac half** (PHASE3 exit 3) | The first run (2026-11-29) built with no errors and converted correctly. Left: rebuild clean with the `@MainActor` fix and send the log and `swift --version` (the isolation diagnostics were warnings although the package uses tools 6.2; why isn't established, so "no errors" doesn't yet show it passes Swift 6's rules); the console line; `samples/TWO-SDK.md` steps 3–7; its API table in Quick Help (written from memory, unverified) | [PHASE3 §12](PHASE3.md), [samples/TWO-SDK.md](../samples/TWO-SDK.md) |
| **Transform order on a Mac** | Print `t.transform(NSPoint(x: 3, y: 3))` after `t = NSAffineTransform(); t.translateX(by: 10, yBy: 2); t.scale(by: 2)`. Linux gives (26, 10) | [PHASE4 §10](PHASE4.md) |
| **A hidden app's windows on a Mac** | Print `window.isVisible` from `applicationDidHide`. Otorongo says false, unverified; if a Mac says true, both of AppKit's hide paths change | [PHASE4 §11](PHASE4.md) |
| **The system-menu mark** (P4.0e) | **Settled 2026-12-17:** the owner supplied the blue panther head; it is `Themes/Aqua/Marks/otorongo-{256,32}.png` (cut out of the supplied image), drawn by `Appearance.mark(points:)` in the system menu and the login window | [PHASE4 §3](PHASE4.md) |
| **A Jaguar source for unverified shell screens** | The Apple menu, the Dock's menu and labels, and ⌘-Tab are composed. A screenshot or a 10.2.8 capture of each would settle them | `refcheck/system-menu.md`, `dock-menu.md`, `dock-label.md`, `command-tab.md` |
| **The Finder's limits** | Accept or change the limits decided when it was closed, among them: a move between volumes that can't take everything keeps the original too; two names for one file (one through a link) may be worked on together. btrfs is out of scope by your ruling | `docs/reviews/2026-12-01-file-operations.md` |
| **Jaguar sources for the Finder** | Selected icons, a name being edited, a drop highlight, a full Trash and icons put by hand are composed, with no second source or 10.2 capture tried | `refcheck/finder-composed.md` |
| **FreeBSD toolchain bugs** | Decide whether to report the two spins upstream | [PHASE4 §11](PHASE4.md), S2.8 |
| **Phase 2 hardware run** (PHASE2 exits 2, 5 metal half, 7) | Deferred by the owner (P2.0b) until a machine is set up: Firefox and geany on DRM, C1/C2 on metal, a VT switch. ADE found C2 doesn't hold on amdgpu under floods: measure first | [PHASE2 §3, §12](PHASE2.md) |

**Decided 2026-11-30:** dynamically linked LGPL is fine; and a protocol is
an interface, so GTK menus stay in the phase, from our own BSD-2 description
of `gtk_shell1` (ADR-0002, amendments); nothing about them waits on the
owner. A bundle's executable is in `Contents/FreeBSD`; and the choices marked
Proposed up to the owner's first ruling that day are accepted, to be reworked
later if need be.

## 3. Next: after S6

**S6 (foreign menus) is finished** (2026-12-01): the D-Bus codec, our own
`gtk_shell1`, `dbus-bridge`, and the in-window menu strip; verified on both
hosts by the session smoke with a real GTK application
([PHASE4 S6](PHASE4.md)). **S7** (2026-12-02) added portals, notifications and Qt menus
to the bridge ([PHASE4 S7](PHASE4.md)). Owner's decisions: the end of PHASE4 S6 and
the `docs/phase4-s7-*.md` notes.

**The Finder** was finished on 2026-12-01: browser windows, the desktop,
opening, file operations and the Trash, dragging, and remembered icon places.
What it lacks beside a Mac's is listed in
[refcheck/finder-composed.md](../refcheck/finder-composed.md); its screens
with no reference are composed and want a second source or a 10.2 capture.
One test (`theFoldersFileTakesAnyNameAndGoesWhenNotNeeded`) needs user
extended attributes where the tests' temporary files are; the move across
two file systems is tested only where `XDG_RUNTIME_DIR` is on another than
`TMPDIR` (its path through a test's hook runs on both hosts). Left of it: the Force Quit window (the Dock's, D4); file watching (it looks
every two seconds); spatial windows (D14); column view (D13, built in Phase 5 T2: see PHASE5 §10). Its review
findings are all fixed or decided limits
([reviews/2026-12-01-file-operations.md](reviews/2026-12-01-file-operations.md),
"Every finding left over"); **the limits were accepted by the owner on 2026-12-01.** A window on a hung
volume shows nothing until it answers, and the rest of the Finder goes on.
The AppKit and opening gaps its reviews listed are fixed too, in three rounds
of review ([finder-appkit](reviews/2026-12-01-finder-appkit.md),
[opening](reviews/2026-12-01-opening.md)); what was not done is listed in the
opening review.

**Code review of the whole tree (2026-12-01):** all 10 findings verified and
fixed ([reviews/2026-12-01-code-review.md](reviews/2026-12-01-code-review.md)).
Strict memory safety is now on for every Swift target that can have it, and
the build fails on an unmarked unsafe use. Left: 58 types with unsafe storage
want an audit for `@safe` or `@unsafe`.

**What follows was written before the Finder.**

S1–S4 are on local `main`, with the follow-up from
`phase4/s3-followup`: the Dock's magnification and S3.8. What else left S3, and
to where, is at the end of PHASE4 §12's S3 notes. S5.1–S5.3 (scrolling, the
table and outline views) are on `main`. `phase4/s6-dbus` has the D-Bus codec (S6.1) and is behind
`main` (merge it in first). S4.0 is measured (text copies both ways with
`geany`); S4.1 (`NSPasteboard`), S4.2 (`pbs`), S4.3 (`notifyd`) and S4.4
(on-demand services) are on `main`.
S5.4 (the toolbar) and S5.5 (dragging, and `NSWorkspace` with S3.5) are on
`main` too. Open Cocoa findings: reviews/.
Read first: the Fable review of Cocoa compatibility
([reviews/2026-11-30-cocoa-compatibility.md](reviews/2026-11-30-cocoa-compatibility.md),
§3 on S3, and what PHASE4 §11 lists as left of its "must change now"), and
S2's notes for S3: the bar's ⌘-Tab stand-in must go when the Dock binds the
shell protocol, and a live test that starts another process has little
headroom under 1 s in the jail.

The two-program workspace test (`oneProgramOpensAnotherHearsItComeAndQuitsIt`)
takes 0.73–0.76 s in an idle jail, near the limit; if it crosses 1 s, take
out its second opening.

The menu bar's clock test (`theClockComesToTheRightEndAndOpens`) failed now
and then (about one run in ten, with the other integration suites beside it).
It was not a slow start, as was thought: `SampleTests` sets `OTO_RUNTIME_DIR`
in the test process for a moment, a session started then copied it into its
program's environment, and the program (the bar) looked for its sockets in the
other test's directory, which was removed. Sessions no longer pass it on
(`Session.inheritedEnvironment`); the test hasn't failed since in 40 runs of
the package.

**Still flaky, found while chasing that, not caused by it** (**Proposed:**
leave): `PasteboardServerTests.takesTheSelectionThereIsAndKeepsItWhenItsOwnerGoes`
failed twice in 40 runs of the whole integration package (a pipe read from
`pbs` came back empty, though the copy was read first), never in 40 runs of its
suite alone. It uses `pbs`, which the Finder work doesn't touch. A copy kept
after its owner goes may be lost under load: worth a look when S4 is next
touched.

**Load tests:** don't run `tools/dev bench` on the Linux box (owner,
2026-11-30). Use the jail. **Don't use `/tmp` there either** (memory-backed):
`TMPDIR=~/.cache/otorongo-tmp`.

[PHASE4](PHASE4.md) also has the stages (§2), the decisions (§3), the
inherited debt with the stage that pays each item (§4) and S1's results and
open points (§10). Check each new AppKit class's spelling against Apple's
public documentation.

**After a fork, call nothing in a library for the first time:** on FreeBSD
even `write` can hang the child on the linker's lock (found and fixed
2026-11-30, PHASE4 §12; `oto_spawn.c` says the rule). `main` doesn't have the
fix until S3 merges.

**The FreeBSD toolchain spins** (swift6 6.4.0, FreeBSD 15.1): Foundation's
waiting run loop and pending libdispatch timers each keep a processor busy.
AppKit waits in `poll` there (`RunLoopWait.swift`); don't use `asyncAfter` or
dispatch timers in anything that runs on FreeBSD, and don't judge a timing
there from code that waits in `RunLoop.run`. Details in PHASE4 §11 (S2.8).
**Owner:** report upstream?

## 4. Open gaps (known, recorded)

- **No gallery reference** (REFERENCE-SCREENS §5 records): traffic-light
  hover and pressed symbols, inactive and menu shadows, pointers, the default
  button's pulse (drawn still), caret blink rate, vertical slider, disabled
  menu-item grey, Graphite, small and mini sizes, sheets.
- **ABI:** the library-evolution check covers CoreGraphics only; AppKit's
  emitted interface isn't verified (`-no-verify-emitted-module-interface`).
- **AppKit deviations:** window position is a placement hint only (Wayland);
  screens report 1024×768 until a configure carries bounds; no beep;
  clipboard in-process; small and mini controls draw the regular parts.
  `NSImage` and `NSBezierPath` drawing is main-actor here; the Apple pages
  read for S1.3 show no such isolation, so code valid on a Mac could fail to
  build here. `NSAffineTransform.set()` also drops the backing scale, so on a
  2× display later drawing is in pixels.
- **Window server tests crashed intermittently (fixed 2026-12-19).** The `WindowServerCoreTests` runner exited with
  signal 11 on FreeBSD (about half the runs in the jail, about one in ten on AbyssBSD's kernel). Cause: `XWaylandTests`
  (two of its tests build a whole headless `Server`) and `SkeletonTests` (a display and a headless backend) were outside
  the serialized `Wlroots` suite, so they overlapped its sessions, and wlroots keeps process-wide state. The crash was in
  `wlr_buffer_try_from_resource`, which walks wlroots' global list of buffer-resource interfaces, an entry of which had
  been overwritten. Serial runs and a `Wlroots`-only filter: 0 crashes in 40 and 60 runs; with `XWaylandTests` added:
  21 in 40. Both suites now sit in `extension Wlroots`: 0 in 100 full runs. Rule: any test that makes a wlroots
  display, backend or server belongs in `Wlroots`.
- **Timing headroom:** two integration tests took 0.96–0.99 s in the jail
  (traffic-light hover and press), at the edge of the one-second rule.
  `theClockComesToTheRightEndAndOpens` allows the clock's helper 0.6 s and
  has failed now and then, mostly just after a build (2026-11-30: three times
  seen, once failing a full run on Linux; four reruns then passed; with the
  drag tests beside it, twice more in full Linux runs and once in six reruns.
  Alone it takes 0.27 s. A failure showed the bar had said nothing yet, so
  the 0.6 s was its whole start: now 0.8, as the file's other tests allow).
- **WindowServer:** input-method keyboard grab and candidate popups, gesture
  and tablet routing, and display sleep are deferred (P2.7).

## 5. How to resume work

```sh
tools/dev test                          # every package, Linux
tools/dev freebsd 'tools/dev test'      # the same in the jail (abyss-build, 192.168.0.31)
tools/dev freebsd 'tools/dev bench'     # frame-contract benches: in the jail only
tools/check-library-evolution.sh        # kit ABI check
tools/smoke/session.sh                  # a real loginwindow session, end to end
Packages/otorongo-devtools/.build/debug/otorongo-refcheck scene refcheck/scenes/<name>.plist
```

Rebuild `otorongo-appearance`, `-appkit`, `-windowserver`, `-integration` and
`-devtools` before running live scenes: a stale RefCheckApp or WindowServer
binary carries an old theme and fails falsely.

## 6. Lessons that cost time (add to these, don't repeat them)

- **Forks:** give each its own files, a worktree, and Linux only; one agent at
  a time uses the jail. Merge, then run the full suite on both hosts yourself
  before claiming anything. Reports overclaim; check rows against what was
  run.
- **Stray processes:** forks' tests leave WindowServers, apps and spinning
  test runners behind, and Claude Code's sourcekit-lsp indexes every worktree
  (it reached 14 GB once). Kill by PID with `xargs` (zsh doesn't word-split
  `$var`; `pkill -f` kills its own shell). Check abyss-build too.
- **Unix socket paths** are limited to about 108 bytes: use short runtime
  directories under `/run/user/$UID`, never the scratchpad.
- **Foundation on these toolchains:** after `dispatchMain()` main-queue
  sources never fire while `RunLoop.current` turns; `Timer(timeInterval:
  repeats:block:)` fires at once; requests outside event handlers need a
  flush. `SOCK_STREAM` is an enum on glibc, an integer on FreeBSD.
- **Measure CPU from outside** (`ps`). A probe that reports from a
  `Timer(timeInterval:repeats:block:)` exits at once and proves nothing.
- **`pkill -f` and `pgrep -f` can match their own shell:** use a `[x]`
  pattern. A `timeout` on `swift test` leaves the test process running.
- **wlroots' seat:** `notify_enter` drops the held buttons on a focus
  change. Keeping an implicit grab is the compositor's job.
- **After a merge that adds files to a package,** the first
  `tools/dev build` may fail in a package that depends on it, saying the new
  types aren't in scope: build again (seen on Linux, 2026-11-30; the cause
  wasn't looked into).
- **A failed session test hangs `swift test`** (`LoginWindowCoreTests`,
  seen 2026-11-30): it leaves `FakeWindowServer` running and the command
  doesn't return, though the test has failed (the likely reason is that the
  stray process holds the output pipe; not checked). Run with
  `stdbuf -oL` and a `timeout` to see the failure, then kill the stray.
- **Linux green is not green:** an arc bug passed on Linux and failed in the
  jail, because two roundings of one point were equal on one libm only.
  Compare computed coordinates with a tolerance, or compute them once.
- **A fork's skipped tests:** its worktree has no WindowServer build, so live
  tests don't run there. Rerun after merging with everything built.
- **A test client's idle traffic:** ours commits bare on every frame callback,
  as real apps may. "The next commit" is not "the next new content".
- **Evidence beats memory:** the Firefox/`GTK_CSD` claim (a reused profile)
  and the `sendAction` semantics (the owner's Mac run) were both wrong until
  checked. Verify against the real thing.
- **Accepted differences** must cite an existing part record that documents
  the deviation (its strict verdict may be FAIL; PHASE4 P4.0f); two references agreeing against us means our part is wrong
  (the checkbox mark).
