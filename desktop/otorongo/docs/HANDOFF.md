# Handoff: where Otorongo stands (2026-11-28)

Read this first when resuming, then [CLAUDE.md](../CLAUDE.md) (rules and
working practices) and the phase plans it points to.

## 1. State in one paragraph

Phases 0 and 1 are done. Phase 2 (WindowServer) is complete headless and
nested, with its **hardware exit open**. Phase 3 (AppKit core) is complete on
Otorongo, with the **Mac half of the two-SDK test waiting for the owner**.
Everything is committed on `main` (the code as of `9b631e0`, plus this
handoff); nothing has been pushed (ask before pushing). On `9b631e0`, every package's tests,
`tools/check-library-evolution.sh` and `tools/dev bench` pass on Linux and in
the FreeBSD `otorongo-ci` jail, and all 25 reference scenes pass
`otorongo-refcheck`. No worktrees or forks are open.

## 2. Waiting on the owner

| Item | What to do | Where it is recorded |
|---|---|---|
| **Two-SDK test, Mac half** (PHASE3 exit 3; partly run 2026-11-29, see PHASE3 §12 row 3: rebuild, steps 3–7 and the API table remain) | On a Mac, from the repo root: `swift build --package-path Packages/otorongo-samples` first (Swift 6 language mode; send the full output), then `samples/TWO-SDK.md`'s steps, confirming each API in its table with Xcode's Quick Help (the table is from memory, marked unverified). Record the result in PHASE3 §12 row 3. The action-path probe already passed on the Mac (P3.0b). | [PHASE3 §12](PHASE3.md), [samples/TWO-SDK.md](../samples/TWO-SDK.md) |
| **Phase 2 hardware run** (PHASE2 exits 2, 5 metal half, 7) | Deferred by the owner (P2.0b) until a machine is set up: Firefox and geany on DRM, C1/C2 on metal, a VT switch. ADE found C2 doesn't hold on amdgpu under floods: measure first. | [PHASE2 §3, §12](PHASE2.md) |

## 3. Next phase

**Update 2026-11-29:** [PHASE4.md](PHASE4.md) is written and its decisions are
settled (its §3). Start with stage S1. Its §4 lists inherited debt, some of it
beyond §4 below.

**Phase 4, the shell** ([ROADMAP](ROADMAP.md)): SystemUIServer (menu bar,
Apple menu, extras), Dock, Finder, `lsd`, `pbs`, `notifyd`, `.desktop` →
`.app` synthesis, `dbus-bridge` GTK menus. Start as before: inventory the ADE
sources (`aqua`'s MenuBar/Dock/Finder are behaviour specs, not code;
`dbusmenus`), write `docs/PHASE4.md`, put the decisions to the owner, commit,
then work in parallel worktrees.

Phase 4 starts from these known needs (PHASE3 §12 "learned"):

- `Spawn.supervised` passes one descriptor; SystemUIServer is both a
  privileged shell client and a service, so it needs several.
- The menu bar consumes `otorongo-shell-v1.focused` (address now filled) and
  MenuWire (describe, validate on open, activate, subscribe); the in-window
  menu strip for other compositors arrives with it (P3.0c).
- The pasteboard is in-process only until `pbs`.
- C6 (shell responses within 2 frames) becomes measurable; the input →
  vblank stamp is already recorded.
- `gtk_shell1` needs a licence decision (its XML is LGPL) before GTK global
  menus.
- A Firefox `distribution/policies.json` (`browser.tabs.inTitlebar` = 0)
  ships with the Phase 7 packages (P2.0c, owner's decision).

## 4. Open gaps (known, recorded)

- **Missing AppKit classes:** `NSImage` and `NSBezierPath` were in Phase 3's
  scope and are not in the tree (`NSAffineTransform` is Foundation's).
- **No gallery reference** (REFERENCE-SCREENS §5 records): traffic-light
  hover and pressed symbols, inactive and menu shadows, pointers, the default
  button's pulse (drawn still), caret blink rate, vertical slider, disabled
  menu-item grey, Graphite, small and mini sizes, sheets.
- **ABI:** the library-evolution check covers CoreGraphics only; AppKit's
  emitted interface isn't verified (`-no-verify-emitted-module-interface`).
- **AppKit deviations:** window position is a placement hint only (Wayland);
  screens report 1024×768 until a configure carries bounds; no beep;
  clipboard in-process; small and mini controls draw the regular parts.
- **Timing headroom:** the slowest test is 0.94 s in the jail (integration
  hover-light test), close to the one-second rule.
- **WindowServer:** input-method keyboard grab and candidate popups, gesture
  and tablet routing, and display sleep are deferred (P2.7).

## 5. How to resume work

```sh
tools/dev test                          # every package, Linux
tools/dev freebsd 'tools/dev test'      # the same in the jail (abyss-build, 192.168.0.31)
tools/dev bench                         # frame-contract benches (release builds)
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
- **Evidence beats memory:** the Firefox/`GTK_CSD` claim (a reused profile)
  and the `sendAction` semantics (the owner's Mac run) were both wrong until
  checked. Verify against the real thing.
- **Accepted differences** must cite an existing part record that documents
  the deviation (its strict verdict may be FAIL; PHASE4 P4.0f); two references agreeing against us means our part is wrong
  (the checkbox mark).
