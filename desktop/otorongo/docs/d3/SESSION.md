# D3: the WindowServer's session on a VT, and outputs that come back (compositor side)

Backlog row D3 ([`docs/RELEASE2-BACKLOG.md`](../../../../docs/RELEASE2-BACKLOG.md)). This file is the compositor and
session code's side: design, what changed, how to test a VT switch in a guest, risks. The guests' own results are in
`AMD64.md` and `AARCH64.md` beside it (not edited here). Developed on Linux with headless tests; **nothing here has run
against real DRM yet.**

## Audit (what was wrong)

wlroots 0.20 destroys every DRM `wlr_output` when the seat is paused (a VT switch) and announces new ones on resume;
an unplugged monitor is the same pair for one output (ADE-LESSONS wlroots 1). Before this change:

| # | Gap | Effect |
|---|-----|--------|
| 1 | `LayerSurface.outputName` read `handle.output->name`; wlroots does **not** clear that pointer | use after free on every `arrangeLayers` while away and after the return (found with the stand-in VT: the pointer was still non-nil after the destroy) |
| 2 | `Toplevel.outputsOn` kept destroyed `wlr_output` pointers | `wl_surface.leave` sent to a freed output; a new output at the same address would never get `enter` |
| 3 | `Server.outputArrived` returned early for a same-name return | wlroots' output layout (dropped on destroy) never got the output back (xdg-output, output management), windows got no `enter`/scale, layers stayed unbound, no layer rearrangement |
| 4 | `WlrootsOutput.detach` kept buffers, commit sequence slots; `attach` kept the damage ring | stale buffer ages (addresses reused by the new swapchain) can leave old pixels on screen; stale flip feedback |
| 5 | No notion of pause vs unplug; an unplugged display's windows were stranded off screen | |
| 6 | Seat kept `consumedKeys`, held button, switcher state across a pause; clients kept the Ctrl and Alt of Ctrl-Alt-Fn | stuck modifiers after the return |
| 7 | rc: `vidcontrol -s 9 </dev/console` (EINVAL for a VT with no open window, never waited) | the seat daemon bound the session to the wrong VT, or the switch silently failed |

## Design

**A display is its name.** `Server.outputs` (the `WlrootsOutput`, its clock, its scene), `compositor.layout` (its
`DisplayBox`), the windows in layout coordinates and the layer surfaces' `homeName` all outlive any one `wlr_output`.
Nothing keeps a `wlr_output` pointer past wlroots' destroy signal.

* `WlrootsSession` gains `paused` (`!wlr_session.active`, which wlroots clears before it emits the signal that destroys
  the outputs; a flag for the stand-in) and `onSessionActive(Bool)` (the real `wlr_session.events.active`, same seam for
  the stand-in). On DRM the backend's own listener of that signal was registered first: when `onSessionActive(false)`
  runs the outputs are already destroyed, and when `onSessionActive(true)` runs the new ones are already announced.
  Loss is decided by `paused` at the moment of the destroy, not by the signal order. The *settle* step (matching what was announced to what waits, giving up on what did not return) does depend on order: if outputs were announced since the pause (`announcedSincePause > 0`) it settles at once; if none were (a backend that signals first, or nothing returned) it waits `Server.settleGraceFrames` (30) frames, so a late announcement is matched by name and nothing is moved or closed. Tested with `standInVTBack(lateActive: true)`. A log line `display X is gone` right after a switch means the announcement came later than the grace.
* **Lost while paused** (`Server.parkedForPause`): the display keeps its place in the layout, its windows and its
  layers; the layer surface's `output` is set to nil (*parked*, not closed), `outputsOn` is emptied. Nothing is drawn
  (`WlrootsOutput.submit` has no output).
* **Lost while the seat is ours** (a monitor unplugged; `Compositor.removeDisplay`): the display leaves the layout
  (`Server.absent[name]` keeps its box and index), its windows move to the main display keeping their offset from the
  display's corner and a reachable title bar (`Toplevel.displaced` remembers the old position), maximised/fullscreen
  windows are refitted, layer surfaces the client placed nowhere (`followsMain`) follow the main display, those it
  placed there are closed (as sway does). **The last display is never removed** (a layout is never empty: KVM switches and
  monitor power cycles drop the only output); it waits.
* **Same name returns** (`Server.reattach`): the new `wlr_output` is attached to the same `WlrootsOutput` (scene and
  clock kept; damage ring reset; frames restart), layers rebound (`outputReturned`), the display re-added to the
  layout at its old place if it had been removed (`restoreDisplay`: windows the person has not moved since go home;
  an old main display is main again and the menu bar follows), `outputsChanged` re-adds it to wlroots' layout,
  republishes output management and re-sends `enter`; `arrangeLayers` lays the bars out again.
* **Back under another name** (`DP-1` → `DP-2`): outputs announced after a pause that name no display are held until
  `onSessionActive(true)`; **one waiting display and one unmatched output are the same display** (`renameDisplay`:
  layout, scene, layers, remembered windows). Otherwise each is a new display (to the right of the others) and each
  display still waiting did not come back and is removed as an unplug. The same rule applies without a pause when the
  only waiting display is the last one (a monitor swapped). There is no matching by make/model/serial yet.
* **Seat** (`Seat.sessionPaused` / `sessionResumed`): ends a move/resize in progress, the application switcher,
  forgets keys whose release the compositor owed (`consumedKeys`), the held button, touch points; a keyboard
  announced by the backend tells its client that no modifier is down. libinput's own suspend/resume is wlroots'
  (its backend listens to the same signal and re-announces devices); the seat already forgets a destroyed device's
  listeners and re-enters the keyboard focus when a keyboard is attached.
* **Ctrl-Alt-Fn**: unchanged; xkb's `XF86Switch_VT_n` → `Session.changeVT` → `wlr_session_change_vt` → seatd. Now logged
  (`session: asked the seat daemon for VT n` / `refused`). A switch with no session (headless, nested) leaves the key
  to the client.
* **The VT for an rc-started daemon.** rc runs `loginwindow --activate-vt N` **as root** before `daemon -u USER`
  (the user cannot open `/dev/ttyvN`). It opens the target's own device (`ttyv8` for VT 9; hex numbering), reads
  `VT_GETACTIVE`, `VT_ACTIVATE`s through it, polls `VT_GETACTIVE` up to 5 s (`VT_WAITACTIVE` cannot time out), logs
  each step to `/var/log/otorongo_session.log`, and refuses to start the session if it fails. Then it waits for
  `/var/run/seatd.sock`. Holding the VT afterwards is seatd's job (it opens the VT's device for its session);
  the script holds nothing. `loginwindow --vt-active` prints the active VT.
  AbyssBSD's `sys/vt/src/lib.rs` (`proc_window_switch`) refuses an unopened window with EINVAL, as FreeBSD does.

* **The session lock** (`ext-session-lock`): wlroots destroys a lock surface with its output; `LockSurfaceEntry.outputName` is now read once at creation. Scenes stay locked across a pause, and a display that appears while locked is born locked (`Server.addOutput`; before, `Stage.adopt` did not copy the lock, so a new display showed the desktop). The lock client (`oto-lock`) must make a lock surface for the re-announced `wl_output`; not checked on the client side.
* **Where the log lines come from**: `ServerLog.say` writes to fd 2; loginwindow starts WindowServer with its own stderr (`Spawn` `.inherit`), and rc's `daemon -o` collects it in `/var/log/otorongo_session.log`.

## What changed (files, under `desktop/otorongo/`)

* `Packages/otorongo-windowserver/Sources/WindowServerCore/`: `Backend.swift` (pause seam, `paused`, stand-ins
  `standInVTAway/Back(rename:dropping:)`, `standInUnplug`, `standInPlug`, `WlrootsOutput.detach/attach/rename`),
  `OutputLoss.swift` (new: `outputLost`, `outputReturned`, `removeDisplay`, `restoreDisplay`, `renameDisplay`,
  `sessionPaused/Resumed`), `Server.swift` (output matching and the settle step), `LayerShell.swift`
  (`homeName`, `followsMain`, no dangling read), `Toplevel.swift` (`displaced`), `Displays.swift`
  (`insert`, `index`, `rename`), `Seat.swift` (pause/resume).
* Tests: `Tests/WindowServerCoreTests/SessionPauseTests.swift` (14 tests, 0.4 s together; checked to fail without
  the fix, and run clean under `swift test --sanitize=address`), `Harness` takes `outputs:` in `CompositorTests.swift`.
* `Packages/otorongo-platform/Sources/COtoPlatform/oto_platform.c` (+ header, `Platform.openTerminal/activateTerminal/activeTerminal`): the `vt(4)` calls in C. `Packages/otorongo-shell/Sources/LoginWindowCore/VirtualTerminal.swift` (+ `loginwindow --activate-vt N`,
  `--vt-active`), `Tests/LoginWindowCoreTests/VirtualTerminalTests.swift` (8 tests with a stand-in `vt(4)`).
* `ports/x11/otorongo/files/otorongo_session.in` (rc: the VT step, seatd socket wait; `otorongo_session_vt=0` skips).
* `tools/smoke/vt-session.sh`.

## How to test a VT switch in a guest

As root over ssh (not on the console being switched), with the `otorongo` package, `seatd` and a user in group `video`:

```sh
sysrc seatd_enable=YES && service seatd start
sh /path/to/tools/smoke/vt-session.sh -u USER -v 9      # 5 steps, prints PASS/FAIL per step and the log tail
```

By hand:

```sh
/usr/local/bin/loginwindow --vt-active                  # the VT in front (1 at boot)
/usr/local/bin/loginwindow --activate-vt 9              # the steps are printed; must say "active after N ms"
sysrc otorongo_session_enable=YES otorongo_session_user=USER otorongo_session_autologin=YES otorongo_session_vt=9
service otorongo_session start; tail -f /var/log/otorongo_session.log
/usr/local/bin/loginwindow --activate-vt 1              # away: log "session: the seat is away", WindowServer stays up
/usr/local/bin/loginwindow --activate-vt 9              # back: "the seat is back", "output NAME is attached", frames resume
```

From the keyboard: Ctrl-Alt-F1 (a QEMU monitor `sendkey ctrl-alt-f1`) switches away through the compositor itself
(`session: asked the seat daemon for VT 1`), then `loginwindow --activate-vt 9` from an ssh session switches back.
Expected log words (WindowServer writes them to stderr, `daemon -o` collects them): `session: the seat is away`,
`output NAME is attached`, `session: the seat is back`; **never** an abort in `wlr_output_finish`, `closed`, or a
second `outputs` line for a name that was there before.

What to read when it fails: the `loginwindow --activate-vt` lines (which of open / `VT_GETACTIVE` / `VT_ACTIVATE` /
the wait failed, with errno); `fstat /dev/ttyv8` (who holds the VT); `service seatd status` and seatd's own log; whether
`vt(4)` is in `VT_PROCESS` mode on the VT in front (a compositor that never released it makes the wait time out).

## Known risks for the real-DRM guests (not provable headless)

1. **wlroots' order and behaviour on DRM are from the notes, not from a run.** If outputs are *not* destroyed on pause
   (only disabled) nothing here parks, `submit` commits are refused while the master is away, and `onSessionActive(true)`
   invalidates every scene, so frames resume; watch for a refusal flood in the log (`commitsRefused`).
2. **seatd on FreeBSD and the VT.** The compositor's Ctrl-Alt-Fn goes through seatd's `switch_session`, which does its
   own `VT_ACTIVATE`; if seatd opens the *current* VT's device rather than the target's, VT 9+ targets fail with EINVAL
   there (ADE-LESSONS 2) and only VT 1 to 8 with a getty would be reachable by key. The script's `--activate-vt` works
   around it for switching *back* from outside; a fix would be in our seatd port.
3. **Which VT seatd binds the session to** (the one in front when the client opens the seat, assumed). If the session
   lands on the wrong VT, `--activate-vt` ran too late or seatd was started in the wrong mode.
4. **Unbuilt on FreeBSD:** the terminal calls are C (`oto_vt_open/activate/active` in `COtoPlatform/oto_platform.c`, using `sys/consio.h`'s own `VT_ACTIVATE` and `VT_GETACTIVE`; Linux gets `ENOTTY` stubs). **Build `otorongo-platform` and `otorongo-shell` on FreeBSD first**; the Linux unit tests prove the order of steps and the ioctl encoding (`0x20047605`, `0x20047606`, `0x40047607`, same as `lib/base/abi/src/consio.rs`), not the FreeBSD call.
5. **A compositor in `VT_PROCESS` mode keeps the VT**: switching away from VT 9 asks libseat to release; wlroots acks
   inside the active signal. A hung compositor blocks every switch (the kernel's dead timer eventually forces it).
6. Rename adoption is one-to-one by count; no make/model/serial matching, so two displays swapping connectors across
   a pause are seen as the same two (by name) with no swap. A docked laptop with two outputs that return under new
   names both become new displays, and the old two are removed (windows move to the main display).
7. Explicit-output layer surfaces of a display that is gone for good are closed (code path not covered by a test: the test client names no output); the Otorongo shell's own bars name
   no output, so they follow the main display. Other clients (waybar-like) must recreate.
8. Held modifiers: the zeroing on keyboard (re)announcement assumes libinput re-announces keyboards after resume;
   with a backend that keeps its devices, `Seat.sessionResumed` zeroes them for the focused client.
