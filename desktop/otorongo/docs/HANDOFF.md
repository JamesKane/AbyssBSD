# Handoff: where Otorongo stands (2026-11-29)

Read this first when resuming, then [CLAUDE.md](../CLAUDE.md) (rules and
working practices) and the phase plans it points to.

## 1. State in one paragraph

Phases 0 and 1 are done. Phase 2 (WindowServer) is complete headless and
nested, with its **hardware exit open**. Phase 3 (AppKit core) is complete on
Otorongo, with the **Mac half of the two-SDK test partly run**. Phase 4 (the
shell) is planned, with its decisions settled, and **stage S1 (groundwork) is
done**. S1 and the first part of S2 are on `main`: the owner had S2.0–S2.2 and
S2.4 merged mid-stage (`f48ff8e`, 2026-11-30), and `origin/main` is there too
(pushed that day, not by an agent). **`f48ff8e` has a regression**: ⌘H leaves the
hidden application in front with no window. S2.7 fixes it on the local branch
`phase4/s2-hide`, which is not merged yet.
On the final S1 code, every
package's tests, `tools/smoke/session.sh`,
`tools/check-library-evolution.sh` and `tools/dev bench` pass on Linux and in
the FreeBSD `otorongo-ci` jail. The 25 reference scenes were last run in
Phase 3; the goldens pass unchanged. No worktrees or forks are open. Ask before
pushing.

## 2. Waiting on the owner

| Item | What to do | Where it is recorded |
|---|---|---|
| **Two-SDK test, Mac half** (PHASE3 exit 3) | The first run (2026-11-29) built with no errors and converted correctly. Left: rebuild clean with the `@MainActor` fix and send the log and `swift --version` (the isolation diagnostics were warnings although the package uses tools 6.2; why isn't established, so "no errors" doesn't yet show it passes Swift 6's rules); the console line; `samples/TWO-SDK.md` steps 3–7; its API table in Quick Help (written from memory, unverified) | [PHASE3 §12](PHASE3.md), [samples/TWO-SDK.md](../samples/TWO-SDK.md) |
| **Transform order on a Mac** | Print `t.transform(NSPoint(x: 3, y: 3))` after `t = NSAffineTransform(); t.translateX(by: 10, yBy: 2); t.scale(by: 2)`. Linux gives (26, 10) | [PHASE4 §10](PHASE4.md) |
| **A hidden app's windows on a Mac** | Print `window.isVisible` from `applicationDidHide`. Otorongo says false, unverified; if a Mac says true, both of AppKit's hide paths change | [PHASE4 §11](PHASE4.md) |
| **GTK menus' licence** (P4.0a) | Decide before S6 | [PHASE4 §3](PHASE4.md) |
| **The system-menu mark** (P4.0e) | Supply or approve one before S2 ends | [PHASE4 §3](PHASE4.md) |
| **Phase 2 hardware run** (PHASE2 exits 2, 5 metal half, 7) | Deferred by the owner (P2.0b) until a machine is set up: Firefox and geany on DRM, C1/C2 on metal, a VT switch. ADE found C2 doesn't hold on amdgpu under floods: measure first | [PHASE2 §3, §12](PHASE2.md) |

## 3. Next: Phase 4 stage S2, the menu bar

**In progress**: its work items are [PHASE4](PHASE4.md) §11. S2.0, S2.1, S2.2
and S2.4 are done and merged, and the drag-and-release bug is fixed. S2.7
(Hide) is done on branch `phase4/s2-hide`; merge it to fix `main`'s
regression.
S2.3 (the shell client and the bar's logic) is done on `phase4/s2-client`,
which is built on `phase4/s2-hide`. **Next:** S2.5 (read S2.3's notes in
PHASE4 §11 first: what is untried under Wayland, and ⌘-Tab), then S2.6, S2.8
and S2.9. The shell protocol stays at version 1 in S2.

[PHASE4](PHASE4.md) also has the stages (§2), the decisions (§3), the
inherited debt with the stage that pays each item (§4) and S1's results and
open points (§10). Check each new AppKit class's spelling against Apple's
public documentation.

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
- **Timing headroom:** two integration tests took 0.96–0.99 s in the jail
  (traffic-light hover and press), at the edge of the one-second rule.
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
- **wlroots' seat:** `notify_enter` drops the held buttons on a focus
  change. Keeping an implicit grab is the compositor's job.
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
