# D5 on the Orange Pi 6 Plus: Otorongo on AbyssBSD (metal)

Backlog row D5. Run 2026-12-20 on the Orange Pi 6 Plus (CIX Sky1) at 192.168.0.20, owner at the machine, **AbyssBSD booted from
the Samsung 990 PRO** (kernel and loader of this repository's main at `f4efea82`), FreeBSD 15.1 userland on `abyssroot`.
Companion of [ORANGE-PI.md](ORANGE-PI.md) (stock FreeBSD 16). Logs: [abyssbsd-metal/](abyssbsd-metal/).

**Result: AbyssBSD boots on the board; all 21 applicable smokes pass headless on it; the session runs on the real display (komeda,
DisplayPort, pixman) and survives a VT switch away and back; the greeter logs the ordinary user in through real PAM and
`otorongo_authd`; Firefox and a GTK 3 program ran against the DRM session without crashing. What the screen showed is not
recorded (see "What the owner must look at").**

## Boot (and the first failure)

* A new EFI entry was made, as the owner decided: **`Boot000C` "AbyssBSD (Samsung)"** = `HD(1,GPT,07f3125d-...)/EFI/BOOT/BOOTAA64.EFI`
  (the `abyssefi` partition `nda1p1`), active, **not in BootOrder** (`efibootmgr -c -b 000C -a ...` then `efibootmgr -o` put
  BootOrder back to `0005, 0004, 0000, 0002, 0003, 0001, 000B`). `Boot0007` is now "Plan R NVMe" (another project's) and was left alone.
  Every boot used `efibootmgr -n -b 000C` (one shot) from stock FreeBSD; a plain `reboot` from AbyssBSD lands in stock FreeBSD.
* Installed on `abyssroot` (`nda1p2`, mounted from FreeBSD): `/boot/kernel/kernel` and the five modules of the same build
  (`amdgpu linlondp nvgpu panthor zfs`, `linker.hints`); the previous kernel is `kernel.prev` (with `*.ko.prev`). Script: the
  commands in "Commands" below.
* **First boot hung after "loader: exiting boot services", with no serial output at all.** Cause: the loader on `abyssefi` was of
  2026-12-13 (128,512 bytes) and the kernel of main; `b6fe1593` (2026-12-18) raised `bootproto::VERSION` to 5, and the kernel
  refuses a hand-off of another version before its console exists. (Inferred from the code and the silence; the board gave no
  output to confirm.) The owner power-cycled it. Fix: the loader of main was installed on `abyssefi`
  (`EFI/BOOT/BOOTAA64.EFI`, SHA-256 `e8a1c6b1...`; the old one is `BOOTAA64.DEC13`). **Kernel and loader must be installed as a
  pair**: `cargo xtask deploy --machine opi6p --loader` (not used here: it needs a running AbyssBSD) does both.
* Second boot (the matching pair): serial excerpt in `abyssbsd-metal/serial-boot.txt`:
  `AbyssBSD loader 0.0.0 (arm64), UEFI 2.70 ... loader: kernel /boot/kernel/kernel from UFS2 ... loader: exiting boot services ...
  AbyssBSD 0.0.0 (arm64) kernel / command line: "boot_multicons=YES boot_serial=YES vfs.root.mountfrom=ufs:/dev/gpt/abyssroot"`.
  `uname -v` = `AbyssBSD 0.0.0 (arm64, 15.2-RELEASE ABI)`, DHCP address 192.168.0.20, ssh by key as root. The ssh host key is new
  (the earlier one in `~/.ssh/known_hosts.abyss` was for another address use). `dmesg`: `komeda4: DisplayPort connected, 1 mode(s),
  first 1680x1050@59`, `komeda4: took over from the firmware framebuffer card`, `panthor0: Mali-G720-Immortalis` attached.
  No panic, SMMU fault or translation fault in the whole `dmesg` (`abyssbsd-metal/dmesg.txt`).

## Packages and install

On AbyssBSD (`pkg config ABI` = `FreeBSD:15:aarch64`, network through `rge0`, the FreeBSD 15 repository): `pkg add swift-runtime-aarch64-6.4.4`
(from `~/abyss/ci/swift/artifacts` on the build server), then `pkg install` of 144 packages (seatd libinput wlroots020 mesa-dri
mesa-libs gtk3 xwayland xmessage kcalc geany noto-basic libxcb **firefox** ...; sway, seatd, wlroots020, gtk3 and mesa were
already there). The Otorongo stage was **rebuilt from this commit** on the build server (the artifacts of 2026-12-19 predated the
authentication helper): `rsync` of `desktop/otorongo` to `~/swift-build/d4-aarch64/otopk-src`, `build-all.sh` (six release
packages, 3 minutes, incremental), `make-otorongo-stage-aarch64.sh`, `make-d4-tree-aarch64.sh`; tars unpacked at `/`,
`finish-stage-guest.sh`, the GTK theme installer, user `oto` (group video).

**Defect fixed:** `tools/swift-cross/make-otorongo-stage-aarch64.sh` did not stage `auth-helper` or the `otorongo_authd` rc script
(the amd64 stage script did), so an aarch64 install had no PAM helper. Both are added. (The script also needs the sources at
`$B/../desktop/otorongo` or `$B/otopk-src`; on the server `~/swift-build/otopk-src` is an older tree, so a symlink
`~/swift-build/desktop/otorongo -> d4-aarch64/otopk-src` was made.)

## Smokes (headless, as root, `OTO_PREFIX=/usr/local WLR_RENDERER=pixman OTO_SMOKE_SLOW=1 OTO_SMOKE_WAIT=15`, `run-installed.sh`)

All 21 pass: session 90 s, staged-session 16, services 2, greeter 24, lock 20, lock-trigger 14, dockbounce 4, dockhide 8, effects 6,
finder-watch 1, hotcorner 10, activitymonitor 9, systempreferences 32, terminal 1, terminal-session 22, textedit-files 36,
samples 9, xwayland 27, xwayland-qt 25, gtkchooser 22, gtktheme 19 (`abyssbsd-metal/smoke-summary.txt`, logs in `smoke/`).
`sdk-client.sh`: not applicable (owner's ruling, no native Swift compiler for aarch64). `vt-session.sh`: next section.

## The DRM session on the real display

`/root/drm.sh` (a 75 s watchdog that switches to VT 1 and stops the session, then `vt-session.sh -u oto -v 9 -k`): seatd, VT 9,
`WLR_DRM_DEVICES=/dev/dri/card1 WLR_RENDERER=pixman`, rc script as user `oto`. Compositor log (`abyssbsd-metal/vt-session.log`):
`WindowServer: serving .../wayland-0 and .../wayland-privileged on DP-1 (drm), renderer pixman`, `session is up (7 of 7 components)`,
then "the seat is away" on VT 1, "output DP-1 is attached" and "the seat is back" on the return: **vt-session.sh: all steps passed**.
While it ran (about 35 s after the switch back): Firefox 162 (`MOZ_ENABLE_WAYLAND=1`, new profile, `about:blank`) and `gtk3-demo`
started against the session and ran until the watchdog ended it (Firefox's content process was up; no crash); the watchdog fired,
the session ended in order ("session ended") and the console came back. The board did not reset (the stock FreeBSD kernel's
komeda/seatd reset in ORANGE-PI.md does not occur on AbyssBSD's own driver).
**What the owner saw: nothing** (black with a signal during the 60 s, then the console framebuffer again). The logs do not say why:
`dmesg` shows `sky1_dp: link up, Rbr x4, 8 bits a component` (the link trained when the session took the card), and the compositor
logs "serving ... on DP-1 (drm), renderer pixman", the output attached again after the VT return, and no error. But neither the
WindowServer nor the komeda driver logs a committed frame, a page flip or a flip timeout, so whether any frame reached the plane is
**unknown**; with pixman the picture goes through a dumb buffer scanned out by komeda's layer, and that path (and the CRTC/plane
state after the modeset) is the first suspect. **Open defect (fixed the same day, see "The black screen, found and fixed" below): the DRM session draws nothing visible on komeda.** Next step: log
flips in the komeda driver and the WindowServer's DRM backend (first flip, flip count, errors), then read them over ssh while the
owner watches. **Screenshot: none.** The WindowServer does not implement wlr-screencopy (`grim`: "compositor doesn't support the screen capture
protocol"); no other capture tool of ours exists for a DRM output on the board. The display's content is known only from logs.

## PAM login through `otorongo_authd`

`sysrc otorongo_authd_enable=YES; service otorongo_authd start`; `greeter.sh` as the ordinary user `oto` (not root, not in wheel) with
`OTO_GREETER_PASSWORD` set: a wrong password first (refused), then the right one (`greeter: ok`, logged in). syslog
(`abyssbsd-metal/authd-syslog.txt`): `denied oto for uid 1001 ...: refused by PAM` twice, then `accepted oto for uid 1001`;
stop and start of the rc script work (`pam-helper.log`). The first aarch64 run of D8's helper.

## C2 (and C1) on the board

C2 (`oto-adversary` flood x6, hard, zombie, deaf, churn beside `oto-present`, against `WindowServer headless --hz 240 --socket`),
run twice on the board's CPUs (script in the commands; the tools are not part of the stage tar, they were copied from the build):
**0 missed flips of 600, healthy client 480 of 480 frames, median interval 4167 us for a 4167 us period**, 1.34 to 1.37 million
adversary commits (limits: at most 3 missed, load arrived, median within 10 %). These are the headless-backend numbers on the board's
CPUs, **not on the DRM output**: the bench harness has no mode that runs on a DRM output, so "C1 and C2 on metal" in the PHASE2 sense
(page flips on real hardware) is **not done**. C1 (`bench-metronome`, `headless`) is not built for aarch64 (the cross build omits those
products); not run.

## The black screen, found and fixed (2026-12-20, owner watching)

Climbing from the bottom of the display stack, the owner reading the monitor at each step (scripts in `~/.cache/opi-black/`):

| Step | What ran | Seen |
|---|---|---|
| 1 | `tests/graphics/kmsflip.c` on `card1` (raw ioctls, dumb buffers, page flips, no libdrm) | test patterns correct |
| 2 | stock Sway, pixman, on the system seatd, VT 1 | the three panels |
| 3 | our session, `otorongo_session_vt=0` (VT 1) | the blue background only, then the pointer not moving |
| 4 | `WindowServer run --frames 300` alone | still running after 2 minutes (300 frames are 5 s), main thread in `ppoll` |

`kmsflip` changed to read the flip event (`kmsev`) showed the cause: **the event's time was 2762.92 s while `CLOCK_MONOTONIC` read
426.37 s.** komeda (and amdgpu's RDNA2 display) stamp the vertical blank with `sched::now_ns()`, the platform counter, which on a board
runs from power-on (through the firmware and every warm reset), while programs read uptime. The WindowServer schedules its next
frame from a present time with the hardware-clock flag, so it computed a deadline 39 minutes away and slept toward it; the screen kept
its first frame. Sway does not schedule from these times, so it drew. In QEMU the counter starts with the machine, which hid it (D3
passed on virtio-gpu, whose events the DRM core's own timer stamps).

Fix, kernel commit `6d761071`: `Kms::vblank` takes a driver's time on the platform clock and moves it onto the uptime clock, as far in
the past as it was; the kernel's `drm::Env.now_ns` is the clock `clock_gettime(CLOCK_MONOTONIC)` reads (`timers::now`), which also lines
up the absolute timeouts of syncobj waits; unit test `vblank_time_moves_to_uptime`. After it, on the board:

| Check | Result |
|---|---|
| `kmsev`: flip event against `CLOCK_MONOTONIC` | 34.601595 against 34.601600 (5 µs) |
| `WindowServer run --frames 300` | 300 frames, **0 missed flips**, period 16.68 ms |
| session on VT 1 | desktop, the pointer follows the mouse, a new Finder window opens (owner) |
| session on VT 9 (rc default) | desktop shown (owner) |
| VT 9, away to VT 1 for 10 s, back | console, then the desktop **with its windows** (owner); log: seat away, DP-1 attached, seat back |
| stop | the screen stayed on VT 9's empty text window (no getty; keyboard seemed dead): rc script fixed (`df413b69`), it gives VT 1 back on stop; checked (owner) |
| stock Sway, GLES on Mali (panthor, harness libdrm) | runs; jellyfish about 4,000 frames a second in the tiled `sway.conf` (a window of about 1.8 times the pixels of `compare.sh`'s 800x600), no GPU faults. Same conditions as November (`tests/graphics/panthor/compare.sh`, `d1b2657`): jellyfish **5,469** unpinned and **5,416** on the big cores (5,155 and 5,144 then), `gl_frames` **0.068 ms** a frame (0.070); no regression |
| `gtk3-demo` and Firefox (`about:policies`) in our session on VT 9 | both up and drawn (owner); **tearing** while Firefox's default-browser prompt was shown: fixed below |

**Tearing, found and fixed** (kernel `7f015e05`): komeda completed a flip at its vertical-blank line (`PL0`, programmed at line 4),
which comes before the frame boundary where the hardware latches the new buffer (`CVAL`). The compositor got the old buffer back a frame
early and drew into it while it was still scanned out. The Linlon DPU specification (03 §3.5.2) names `CVAL` as "flip done". Now a
frame completes pending flips only if the hardware took them, and the latch interrupt completes the rest (`Kms::vblank_with`,
`Kms::flip_done`; test `a_flip_not_taken_at_the_frame_completes_at_the_latch`). On the board: Firefox's prompt, YouTube video (the
Danny Carey "Pneuma" clip) in Firefox inside the Otorongo session, no tearing seen (owner); `WindowServer run --frames 300`: 1 missed
flip (0 before: completing at the latch leaves the compositor slightly less time; watch it).

The same clock fix applies to the X870E's display (RDNA2 passes the same counter time); not run there yet.

A `foot` terminal outlived Sway at the end of a `compare.sh` run and ignored SIGTERM. Reproduced 1 in 4 with Sway and its clients pinned
to the big cores (`cpuset -l 0-1,6-11`, real display, GLES), never unpinned or headless. Not the kernel: its main thread is in libwayland's
`wl_display_read_events`, in `pthread_cond_wait` on the reader condition (libthr's wake word still 0: nobody signalled), and its 12
render threads wait on their semaphore with a count of 0 and the waiters bit set: consistent states, no lost wakeup. libwayland waits
there when it counts another reader that never finishes, a userland accounting race when the compositor goes at an unlucky moment;
SIGTERM goes through foot's own main loop, which is stuck. Left as it is (a client of a dead compositor).

Owner note: Firefox drew its own chrome, not the Aqua theme. Not a problem for now; the browser is to be revisited later (possibly
WebKit with our own skin; backlog D17).

## What the owner must look at

The session was on the board's own monitor for about 35 s; nothing was captured. Please check by eye (the session is a few minutes of
`vt-session.sh -k`, or `service otorongo_session onestart` with `otorongo_session_user=oto`):

1. Menu bar, Dock and Finder desktop draw correctly at 1680x1050, with the clock, on VT 9; the mouse and keyboard work (libinput on the real USB devices).
2. Ctrl-Alt-F1 and back keeps the windows.
3. Firefox and `gtk3-demo` windows have Otorongo frames and the theme; Firefox renders a page (it needs `about:blank` replaced; the network works).
4. The Jaguar checklist (PHASE6 section 9, PHASE7 section 7): log in through the greeter with a real account, Appearance, Dock and Date & Time panes, lock and unlock,
   minimise, Exposé, a GTK and a Qt app, `otorongo-bundle` of a sample opened from Finder, quit and log out.

## Not done

* A screenshot of the DRM output; GPU rendering (pixman only; the Mali path is later); a second output; monitor unplug.
* C1 and C2 on the DRM output (no harness mode); C1 at all on aarch64.
* The Jaguar checklist needs a person (list above). Firefox beyond "starts and runs 35 s".
* The 21 smokes ran headless (pixman, headless backend), as in ORANGE-PI.md.

## Commands (the one-shot boot)

```sh
# workstation: cargo xtask build --arch aarch64 --release  -> target/aarch64-unknown-none-softfloat/release/out/{kernel,*.ko,linker.hints}
#                                                            target/aarch64-unknown-uefi/release/loader-efi.efi
# board, stock FreeBSD, as root (su root -c): mount /dev/nda1p2 /mnt; cp -p kernel kernel.prev (and *.ko to *.ko.prev); copy the new kernel,
#   modules and linker.hints; sync; umount.  mount -t msdosfs /dev/nda1p1 /mnt; cp loader to EFI/BOOT/BOOTAA64.NEW, sync, mv over BOOTAA64.EFI; umount.
efibootmgr -c -b 000C -a -L "AbyssBSD (Samsung)" -l /dev/nda1p1:/EFI/BOOT/BOOTAA64.EFI   # once; then efibootmgr -o 0005,0004,0000,0002,0003,0001,000B
efibootmgr -n -b 000C; shutdown -r now        # one boot of AbyssBSD
# workstation: serial: stty -F /dev/ttyUSB0 115200 cs8 -cstopb -parenb raw -echo clocal; timeout 900 cat /dev/ttyUSB0 > serial.log
#   wait: ssh -o UserKnownHostsFile=~/.ssh/known_hosts.abyss root@192.168.0.20 uname -v   (contains AbyssBSD; never uname -s)
# from AbyssBSD: reboot  (lands in stock FreeBSD)
```
Only one reader should hold `/dev/ttyUSB0` (a second `cat` takes half the bytes).

## The reboot after the last round

The board went to stock FreeBSD at 11:08 board time because the run ended with a deliberate `reboot` from AbyssBSD (the way
back to stock FreeBSD), not a crash: no `PREVLOG.TXT` on `abyssefi`, `LOGRING.TXT` says only "starting the kernel", no new dump in
`/var/crash` or on `abyssdump`, and the C2 runs had finished before. The serial capture of that session was cut at 05:31 workstation
time because a second `cat` shared the port.

## How the board was left

Stock FreeBSD 16.0-CURRENT running at 192.168.0.20, default boot Boot0005, BootNext cleared, BootOrder unchanged. `abyssroot` holds the tested kernel and
modules (`kernel.prev` is the one of 2026-12-13), the matching loader is on `abyssefi` (`BOOTAA64.DEC13` is the old one), and the
Otorongo install, Firefox, user `oto` (password `otopw-test-1`, change it), `otorongo_authd_enable=YES`, `seatd_enable=YES`
and `otorongo_session_args` in AbyssBSD's `/etc/rc.conf`. `Boot000C` stays for the next run.
