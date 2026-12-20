# D5 on the Orange Pi 6 Plus: Otorongo on stock FreeBSD (partial)

Backlog row D5. Run 2026-12-20 on the Orange Pi 6 Plus (CIX Sky1) at 192.168.0.20, **stock FreeBSD 16.0-CURRENT** (kernel of
2026-10-11, `GENERIC-HMP-IOMMU`, hostname `opi6plus`), with the owner's authorisation and scope "Otorongo on stock FreeBSD" (not
AbyssBSD on the board). No partition, boot entry, loader or kernel was touched; everything went into the running root
(`/usr/local`, `/var/tmp`, home directories). No `/dev/mem` access.

**Result: all 21 applicable smokes pass headless on the real hardware. The first run of the session on the real display (the
komeda DRM card) reset the board within seconds, so there is no DRM session result. The AbyssBSD metal run is still open.**

## The board as found

* `pkg config ABI` = `FreeBSD:16:aarch64`; repository `pkg+https://pkg.FreeBSD.org/FreeBSD:16:aarch64/latest`; 230 packages; 255 GiB free on `/`.
  Present already: seatd 0.9.3 (`seatd_enable=YES`, `seatd -g video`), libinput 1.31.1, wlroots020 0.20.2, mesa 26.2.2, gtk3, xwayland.
* Loaded modules (`kld_list`): `komeda` (display, `/dev/dri/card0`; the console is `drmfb`, which replaced `efifb` at boot) and
  `panthor` (Mali-G720, `/dev/dri/card1`, `renderD128`). evdev nodes `/dev/input/event0..11`.
* Root: `su root -c '...'` from `jkane` (empty password). No `doas`, no `sudo`; root ssh is refused.

## What was installed, and how to remove it

| What | Where | Removal |
|---|---|---|
| `swift-runtime-6.4.4.pkg` (our package, ABI `FreeBSD:15:aarch64`) | `/usr/local/lib/swift-runtime`, ldconfig hint | `pkg delete swift-runtime` |
| 67 packages from the board's repository, 20 upgraded (log: `~jkane/oto-run/pkg-install.log`): xmessage, kcalc (with KDE Frameworks 6 and Qt6), geany, noto-basic, dejavu; newer cairo, dbus, fontconfig, gtk3, harfbuzz, libinput, mesa, xwayland, seatd... | `/usr/local` | `pkg delete kcalc geany xmessage noto-basic`, then `pkg autoremove`; **the 20 upgrades stay** (ordinary `latest` versions) |
| Otorongo stage tar `otorongo-stage-aarch64.tar` (release cross build 2026-12-19 23:56, contains the `_NET_WM_PID` fix `8b7bb7b5`) unpacked at `/`; `d4-tree-aarch64.tar` (the smoke scripts) | `/usr/local/{bin,libexec/otorongo,libexec/otorongo-smoke,lib/otorongo,share/otorongo,Applications,etc/rc.d/otorongo_*,etc/pam.d/otorongo*,libdata/ldconfig/otorongo,oto-d4}`; GTK theme in `share/themes/Otorongo-Aqua`, `share/icons/Otorongo` | file list in `~jkane/oto-run/stage-files.txt` on the board (`sed 's,^,/,' stage-files.txt \| xargs rm -rf`, run as root); remove the theme and icon directories |
| Working files | `~jkane/otoboard` (tars, package), `~jkane/oto-run`, `/var/tmp/oto-*` | `rm -rf` |

`/etc/rc.conf` is **unchanged** by the installation. (The DRM attempt set `otorongo_session_*` with `sysrc`; the reset lost those
writes, `sysrc otorongo_session_user` now says "unknown variable".) The stage's rc script is the one of 2026-12-19.

**ABI.** `pkg add` of our runtime package fails on the 16 board: `wrong architecture: FreeBSD:15:aarch64 instead of
FreeBSD:16:aarch64`; `IGNORE_OSVERSION=yes` does not cover it. `pkg -o ABI=FreeBSD:15:aarch64 add swift-runtime-6.4.4.pkg` works,
and the libraries (built against the 15.2 sysroot) run on the 16 system. A manifest ABI of `FreeBSD:*:aarch64` would fix it at
the root; not changed here (package owner). `ldd` of every installed program: nothing `not found`.

## Commands

Artifacts as built for D4 on the build server (`~/swift-build/d4-aarch64/{otorongo-stage,d4-tree}-aarch64.tar`,
`~/swift-build/pkgout-runtime-aarch64/swift-runtime-6.4.4.pkg`; recipes in `../d4/AARCH64.md`), copied through the workstation
to `~jkane/otoboard`. On the board, as root:

```sh
export ASSUME_ALWAYS_YES=yes IGNORE_OSVERSION=yes
pkg -o ABI=FreeBSD:15:aarch64 add swift-runtime-6.4.4.pkg
pkg install -y seatd libinput wlroots020 mesa-dri mesa-libs libxkbcommon xkeyboard-config cairo harfbuzz fontconfig freetype2 \
    dejavu pixman wayland jpeg-turbo png hwdata xwayland xmessage dbus gtk3 noto-basic kcalc geany pkgconf libxcb
tar -C / -xf otorongo-stage-aarch64.tar; tar -C / -xf d4-tree-aarch64.tar
service ldconfig restart; sh /usr/local/share/otorongo/stage/finish-stage-guest.sh
OTO_FOREIGN=/usr/local/libexec/otorongo-smoke/otorongo-foreign sh /usr/local/oto-d4/tools/foreign/install.sh /usr/local
cd /usr/local/oto-d4 && OTO_PREFIX=/usr/local WLR_RENDERER=pixman OTO_SMOKE_SLOW=1 OTO_SMOKE_WAIT=15 \
    sh tools/smoke/run-installed.sh -o /var/tmp/oto-results
```

Smokes ran as root, headless, with the **pixman** renderer forced so nothing touched the Mali GPU. `OTO_SMOKE_SLOW=1`: the real
CPUs need none of the stretch D4 used under emulation (`session.sh` passes in 92 s). Logs: [orange-pi/](orange-pi/).

## Smokes

| Smoke | Result | Time |
|---|---|---|
| session.sh | pass | 92 s |
| staged-session.sh | pass | 15 s |
| services.sh | pass | 2 s |
| greeter.sh | pass (fake authenticator) | 24 s |
| lock.sh | pass | 20 s |
| lock-trigger.sh | pass | 15 s |
| dockbounce.sh | pass | 4 s |
| dockhide.sh | pass | 8 s |
| effects.sh | pass | 6 s |
| finder-watch.sh | pass | 2 s |
| hotcorner.sh | pass | 9 s |
| activitymonitor.sh | pass | 9 s |
| systempreferences.sh | pass | 33 s |
| terminal.sh | pass | 1 s |
| terminal-session.sh | pass | 21 s |
| textedit-files.sh | pass | 37 s |
| samples.sh | pass | 9 s |
| xwayland.sh | pass | 27 s |
| xwayland-qt.sh | pass (kcalc on Qt's xcb under Xwayland, menus paired through `_NET_WM_PID`) | 25 s |
| gtkchooser.sh | pass | 23 s |
| gtktheme.sh | pass | 21 s (summary line only; its log was lost in the reset below) |
| vt-session.sh | not run to a result: the DRM session reset the board (next section) | |
| sdk-client.sh | not applicable (needs a native Swift compiler; none exists for aarch64) | |

21 pass, 0 fail, 1 not run (DRM session), 1 not applicable. Not run: the settings-helper rc script and greeter with real PAM
(covered in QEMU by D4 aarch64; the authentication helper was being changed by another agent in this checkout).

## The DRM session: the board reset

One timed run, as agreed: VT 9, 30 s, back to VT 1, plus a 70 s watchdog that switches to VT 1 and stops the session whatever
happens (script: [orange-pi/drm1.sh](orange-pi/drm1.sh)). It started seatd, set `otorongo_session_user=jkane`, `_vt=9`,
`_autologin=YES`, `_args="WLR_DRM_DEVICES=/dev/dri/card0 WLR_RENDERER=pixman"` (the komeda card; pixman, no GPU), and ran
`service otorongo_session onestart`: `loginwindow --activate-vt 9`, then the session under `daemon -u jkane`. Launched about
10:41:34 board time.

**What happened:** the ssh connection and the network vanished at once ("No route to host"); about a minute later the board was
back **after a reboot** (`uptime` 57 s, `last` shows a boot at 10:41). It is on stock FreeBSD (Boot0005; `efibootmgr` unchanged),
`/var/crash` has no new dump, `dmesg` and `/var/log/messages` say nothing about the cause, and the files written in the last
half minute before the reset (the script, `/var/tmp/oto-drm1.log`, the `sysrc` writes, `otorongo_session.log`, `gtktheme.log`)
never reached the disk. No filesystem complaint at boot. So there is no record of how far the session got: the VT switch away from
the `drmfb` console, seatd opening the komeda card, and the compositor's first modeset are all candidates. **No second attempt
was made**, and the board was not power-cycled by me.

Next, for the owner (each failure resets the board): capture the serial console (debug header, 115200 8N1) and go one step at a
time with `sync` between them: (1) only `loginwindow --activate-vt 9` and back; (2) seatd plus a plain `WLR_BACKENDS=drm` client
without the session; (3) the full session. Taking the card from the stock kernel's `drmfb` console is the step AbyssBSD's own
driver was made to survive (D3: "the console returns to the display after a VT switch").

## Defects and findings

1. **`run-installed.sh` stopped seatd.** Its "left running" cleanup killed every process under the install's `bin`, `libexec`,
   `Applications`, which includes `/usr/local/bin/seatd` started by rc long before (`session: left running: ... 3354`). Harmless to
   headless smokes, fatal to a DRM session after them. Fixed: only processes not running before the smoke started are stopped
   (`tools/smoke/run-installed.sh`; syntax-checked, not re-run on the board).
2. **Package ABI** (above): the manifest's ABI blocks `pkg add` on FreeBSD 16.
3. **Reset on the first DRM session** (above). Open; a stock-kernel display or console problem until shown otherwise. Nothing in the
   headless path is implicated.

Not checked: Firefox, GIMP, the Jaguar checklist, audio, GPU rendering (pixman everywhere), a second output, the SMMU.

## Stepwise retry with the serial console (2026-12-20)

Setup: the debug UART (universal asynchronous receiver-transmitter) 2 (`ttyu2`, 115200 8N1, FTDI adapter) was captured on the
workstation. The stock kernel's console is the on-screen terminal only, and `conscontrol add ttyu2` fails ("Device not
configured"), so kernel panic text does not reach the serial port. A mirror script (`orange-pi/mirror.sh`) copied new
`dmesg` lines to `ttyu2` every 0.2 s; progress markers were written there too. `clocal` had to be set on `ttyu2.init` and
`.lock`, or the first write blocks waiting for carrier.

| Step | What ran | Result |
|---|---|---|
| 1 (`step1.sh`) | `loginwindow --activate-vt 9`, 5 s, `--activate-vt 1` | pass: no reset, markers `away rc=0`, `back rc=0` |
| 2 (`step2.sh`) | stock `sway` (not ours) on the board's `seatd`, `WLR_RENDERER=pixman`, `WLR_DRM_DEVICES=/dev/dri/card0`, VT 9, 15 s limit | **the board stopped in the kernel debugger within 30 s and then reset itself**; markers end at `vt9 rc=0`; no kernel message reached the mirror; no crash dump in `/var/crash`; files written after the last `sync` were lost |

Conclusion: the reset is reproduced by stock `sway`, so it is not caused by Otorongo. It comes from `seatd` opening the
`komeda` card and the first modeset (or sway's DRM use) on the stock kernel (`GENERIC-HMP-IOMMU`, October 2026). Not retried
further. To learn the cause, someone must read the debugger screen (`show panic`, `bt`, `show msgbuf`), or the board needs a
kernel with the debugger console on the serial port. The real-display run of Otorongo belongs on AbyssBSD (the display
driver there is ours, `docs/boards/orangepi-6-plus/`), which stays open under D5.
