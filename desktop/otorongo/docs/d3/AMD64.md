# D3 on AbyssBSD amd64: WindowServer on our DRM, libinput, seatd and evdev (QEMU guest)

Backlog row D3, the amd64 guest. 2026-12-19/20. The compositor and VT design is in `SESSION.md`; this is what ran.
**Packages used were built before the session agent's code (b3a8d95f, 875f7426, ea631727): see "Not proven".**

## Setup (all local, KVM)

- Image: `ABYSS_ROOT_FREE=6g ABYSS_REMOTE_DIR=abyss/d3-amd64-src cargo xtask --remote image --arch x86_64 --release --root board
  --authorized-key "$(cat d3_key.pub)"`, copied with `rsync -S`. Key-only ssh (`BatchMode yes`), forward 2371 to 22.
- QEMU: `ABYSS_QEMU_EXTRA="-device virtio-gpu-pci,id=video0 -device virtio-keyboard-pci,id=vkbd,display=video0
  -device virtio-mouse-pci,id=vmouse,display=video0" cargo xtask run --arch x86_64 --release --disk disk-board.img
  --forward 2371:22 --qmp /run/user/1000/d3-amd64.qmp --mem 4G --smp 4 --no-vga`. 4 CPUs, 4 GB, `virtio-gpu` as the only card.
  `input-send-event` takes a *display* as `device=`: the virtio inputs are bound to it with `display=video0`
  (`device=vkbd` kills QEMU).
- Packages in the guest: `pkg install -r FreeBSD-ports seatd libinput wlroots020 mesa-dri mesa-libs xwayland hwdata dejavu
  noto-basic cairo fontconfig` (ABI `FreeBSD:15:amd64`, quarterly) then `pkg add` swift-runtime, otorongo-foreign, otorongo,
  otorongo-devel. `ldd WindowServer` finds everything.
- `pw useradd oto -m -G video`; `sysrc seatd_enable=YES otorongo_session_enable=YES otorongo_session_user=oto
  otorongo_session_autologin=YES otorongo_session_args=WLR_RENDERER=pixman`.
- Helpers here: `qmp.py` (screendump, key, relative move, click through QMP), `start-session.sh`, `evcaps.c` (what an evdev
  node advertises), `vtq.c` (active VT and the window's mode).

## Results

| Step | Result |
|------|--------|
| 3. DRM backend, menu bar, Dock | **PASS.** `WindowServer: serving ... on Virtual-1 (drm), renderer pixman`, all 7 session components up, started by `service otorongo_session start` (rc path, `oto` in group `video`, VT 9 held). `session-drm.png`. seatd debug log: `Created VT-bound seat`, `Setting process switching to 1`, `Setting KD graphics state to 1`, opens `card0` and `event0..3` for the client |
| 4. Input through evdev, libinput, seatd | **PASS** with `virtio-mouse` and `virtio-keyboard`. `libinput debug-events` sees `POINTER_MOTION`, `POINTER_BUTTON`, `KEYBOARD_KEY` from the kernel's evdev; WindowServer holds `event0..3` (fstat); pointer moves, a click on File opens the menu (`input-menu.png`), Super+N opens a Finder window (`input-window.png`) |
| 5. VT switch away and back | **PASS after a kernel fix** (below), with the *old* binary: away shows the text console (`vt-away-console.png`), WindowServer stays up, back to VT 9 shows the same session with the Finder window and menu bar (`vt-before.png`, `vt-after.png`), and pointer and menu work afterwards (`vt-after-input.png`). seatd: `Releasing VT`, `Disabling client`, `Acking VT release`, `Closing device event0..3` |

## Found, fixed

1. **rc script (committed ce7d2512).** `service otorongo_session start` failed twice. (a) `rc.subr` treats `${name}_user` as the user to run
   the command as and wraps it in `su -m`; `daemon -u` then fails with `initgroups: Operation not permitted`
   (`daemon: failed to set user environment`). The script now copies the account to `session_user` and unsets
   `otorongo_session_user`. (b) `daemon(8)` opens its `-p` pid file and `-o` log after dropping privileges: `Permission denied`;
   the script now creates both and hands them to the user. Both hit the committed 875f7426 version too (its `echo >>logfile`
   as root makes the log root's). The rc check ran on the previous script version with the VT step skipped
   (`otorongo_session_vt=0`, VT held by hand, see below); 875f7426's `loginwindow --activate-vt` was not in the packages.
2. **Kernel (committed 529bf189): the display kept the compositor's last frame after a VT switch away.** `vt` drew the console
   into its own framebuffer but the virtio-gpu scanout still showed WindowServer's buffer: `DrmDriver::last_close` (console
   comes back) ran only when the last file on the card closed. `drm_fb_helper` on Linux and drm-kmod restore the console
   mode when a text window is switched to and no master holds the card. Now `vt` flags a switch to a non-graphics window, its
   flush thread tells the host (`Host::text_window_shown`), the kernel calls `drm::console_returned()`: each card that had a
   master since the console last had the display and has none now (seatd dropped it) gets `last_close`. Once per
   handover, nothing for text-to-text switches. Test: `a_text_window_gives_the_console_back_once_the_master_has_let_go`;
   `cargo xtask check` clean, boot cases `x86_64-virtio-gpu` and `x86_64-console` pass.

## Found, not fixed (owners)

- **QEMU's virtio tablet kills input.** `libinput error: event3 - QEMU Virtio Tablet: kernel bug: device failed touchpad
  sanity checks`, and WindowServer then held *no* input device (fstat). Cause: the tablet advertises `ABS_X/ABS_Y`, `BTN_LEFT`
  and `BTN_TOUCH`; libudev-devd (ports, from xf86-input-evdev's rules) classifies that as a touchpad. Our driver forwards
  the device's configuration unchanged, as FreeBSD's `vtinput` does, so stock FreeBSD does the same. Use `virtio-mouse`,
  or a USB tablet. For the real run: a device libinput refuses should not take the others with it (wlroots; see below).
- **No renderer without `WLR_RENDERER=pixman`.** On `virtio-gpu` (no render node) WindowServer aborts with `could not create a
  wlroots renderer`; `otorongo_session_args=WLR_RENDERER=pixman` works. For `Backend.swift` (session agent): fall back to pixman when
  `wlr_renderer_autocreate` fails. wlroots' log is silenced (`tw_log_silence`) so the cause is invisible; an
  `OTO_WLR_LOG=debug|error` switch would have saved an hour.
- **The VT must be in front before seatd opens the seat** (seatd binds the seat to the active VT at that moment). `vidcontrol -s 9
  </dev/console` fails, and `vidcontrol -s 9 </dev/ttyv0` works only while something holds `/dev/ttyv8` open (a `sleep` here); the switch is
  not instant, so `rc` must wait (what 875f7426 does with `--activate-vt`).
- `oto-menuextra-clock: system(sendmsg: Bad file descriptor)` in the log; the menu bar shows no clock. For the shell owner.
- libinput's first pointer event prints a time of `+4294967.295s` (evdev event time of the first event looks like -1 ms).

## Second run: the session agent's code (packages of 2026-12-19 21:07, main with 875f7426, ea631727, ce7d2512, 529bf189, b2b53bdc)

Same guest, new packages with `pkg add -f`, `otorongo_session_vt=9`, **no** `otorongo_session_args` (no `WLR_RENDERER`), kernel with the console fix.

| Item | Result |
|------|--------|
| `sh tools/smoke/vt-session.sh -u oto -v 9 -k` | **PASS, "all steps passed"** (`vt-session-smoke.txt`): seatd up, `loginwindow --activate-vt 9`, rc starts the session, away to VT 1, back to VT 9 |
| `loginwindow --activate-vt N` | **PASS.** `vt 9: opened /dev/ttyv8`, `VT 1 is active`, `VT_ACTIVATE asked`, `active after 0 ms`; `--vt-active` prints 9 / 1. The rc script ran it as root before `daemon -u`; the session started on VT 9 |
| rc script (ce7d2512 fix) | **PASS.** `service otorongo_session start` runs as `oto`, log and pid file owned by the user |
| Renderer fallback (b2b53bdc) | **PASS.** Without `WLR_RENDERER` the log says `... on Virtual-1 (drm), renderer pixman` |
| New log lines | **PASS**: `WindowServer: session: the seat is away (VT switched out); outputs and input devices released`, `WindowServer: output Virtual-1 is attached`, `WindowServer: session: the seat is back` |
| Parked layer surfaces, windows | **PASS.** After away and back the menu bar, Dock, desktop picture and an open Finder window are all there, SystemUIServer, Dock, Finder still the same processes; no abort in `wlr_output_finish` (`after-compositor-vt.png`). Pointer and menus work afterwards |
| Ctrl-Alt-F1 through the compositor | **PASS**: log `session: asked the seat daemon for VT 1`, then `the seat is away`; VT 1 shows the console (`ctrl-alt-f1-console.png`, kernel fix); `loginwindow --activate-vt 9` brings the session back. Notes: QMP wants qcodes `ctrl`, `alt` (not `ctrl_l`), pressed one at a time (`chord.py`); the F1 reaches the text console as `^[OP` after the switch (visible in the capture, harmless) |
| Finder resource bundle lookup | The amd64 package works: `Finder.app/Contents/Resources/otorongo-appearance_Appearance.bundle` is a symlink to `libexec/otorongo/`, SwiftPM names it `.bundle` on FreeBSD (`tools/stage-install.sh`). A `truss` of a started Finder shows no failing probe for it, and the theme draws. The aarch64 `.resources` name comes from the cross-built SwiftPM (naming differs from the native FreeBSD one); root cause not found here and not fixed |

Still open: the menu-bar clock (`oto-menuextra-clock: system(sendmsg: Bad file descriptor)`), the virtio tablet (libinput rejects it, use `virtio-mouse`), not tried: a monitor unplug and replug, renamed connectors, a second display, the lock screen with a re-announced output.
