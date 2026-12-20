# D3 on aarch64: WindowServer on AbyssBSD's own DRM, libinput, seatd and evdev (QEMU guest)

Backlog row D3 (`docs/RELEASE2-BACKLOG.md`). The compositor and VT design is in [SESSION.md](SESSION.md). This file is the
aarch64 guest's result, 2026-12-20. Source: commit `ea631727` plus the fix below.

**Result: steps 3, 4 and 5 pass** in a QEMU aarch64 guest running our kernel (AbyssBSD, FreeBSD 15.2 userland) under
emulation (QEMU 11.1.3, TCG, no KVM, 4 CPUs, 4 GiB).

| Step | Result | Evidence |
|---|---|---|
| 3 WindowServer on the guest's DRM card, from seatd, started by the rc script on VT 9 | pass | log: `serving ... on Virtual-1 (drm), renderer pixman`; `aarch64/01` |
| 4 input through QMP, evdev and libinput | pass (USB devices and the virtio keyboard; the virtio tablet is rejected by libinput, below) | `02` (pointer opened the File menu), `03` (Command-N opened a Finder window) |
| 5 VT switch away and back | pass | log lines below; `04` before and `05` after are pixel-identical; `06` pointer and menu work after the return |

Screenshots are in [aarch64/](aarch64/): `01-desktop-drm.png` (menu bar, desktop, Dock), `02-menu-open-pointer.png`,
`03-finder-window-keyboard.png`, `04-before-vt-switch.png`, `05-after-vt-switch-back.png`, `06-menu-after-return.png`.

## What ran

* Display: `virtio-gpu-pci` (`vtgpu0`, `/dev/dri/card1`, 1280x800) beside the firmware's `ramfb` (`card0`); `WLR_DRM_DEVICES=/dev/dri/card1`
  in `otorongo_session_args`. wlroots 0.20.2 (package `wlroots020`), libinput 1.31.1, seatd 0.9.3, Mesa 26.2.2, all from the FreeBSD 15 aarch64 repository.
* Input devices (`xtask run --usb`): USB keyboard, tablet and mouse on xHCI (`hkbd`, `hms`), virtio keyboard and tablet (`vtinput`). evdev nodes `/dev/input/event0..6`.
* Session: `seatd_enable=YES`; `otorongo_session_enable=YES otorongo_session_user=oto otorongo_session_vt=9 otorongo_session_autologin=YES`;
  the rc script from the stage (`/usr/local/etc/rc.d/otorongo_session`), user `oto` in group `video`. `service otorongo_session start`
  makes `loginwindow --activate-vt 9` (opens `/dev/ttyv8`, `VT_ACTIVATE`, waits), waits for `/var/run/seatd.sock`, and runs
  `daemon -u oto`. Components that came up: bootstrapd, WindowServer, notifyd, dbus-bridge, pbs, SystemUIServer, Dock,
  NotificationBanner, Finder, lsd (7 of 7 plus lsd). The compositor log says `(drm)`, never headless.
* VT switch: `loginwindow --activate-vt 1` (and the compositor's own Ctrl-Alt-F1 through seatd) away, `--activate-vt 9` back. Log:
  ```
  WindowServer: session: asked the seat daemon for VT 1          (Ctrl-Alt-F1)
  WindowServer: session: the seat is away (VT switched out); outputs and input devices released
  WindowServer: output Virtual-1 is attached
  WindowServer: session: the seat is back
  ```
  Twice by each route; no abort, one `outputs` line per return, the Finder window and menu bar intact, pointer and keyboard working afterwards.

## Reproducing it

On the build server (Swift cross toolchain at `~/swift-build`; sources are a `git archive HEAD` of `desktop/otorongo` in `~/swift-build/otopk-src`):

```sh
# 1. cross-build the five packages in release (one scratch directory each; ~10 minutes, 20 threads)
for p in windowserver shell services devtools apps; do
  sh tools/swift-cross/build-package.sh ~/swift-build/otopk-src/Packages/otorongo-$p ~/swift-build/d3-aarch64/$p -c release &
done; wait          # the scratch path must be absolute
# 2. assemble the install tree as a tar to unpack at / in the guest
sh tools/swift-cross/make-otorongo-stage-aarch64.sh     # -> ~/swift-build/d3-aarch64/otorongo-stage-aarch64.tar (57 MB)
# 3. the board-root image with room for packages
ABYSS_ROOT_FREE=6g ABYSS_REMOTE_DIR=abyss/d3-aarch64-src cargo xtask --remote image --arch aarch64 --release --root board --authorized-key "$(cat KEY.pub)"
```

On the workstation: boot with `tools/swift-cross/d3-guest-boot.sh` (QEMU on `127.0.0.1:2233`, QMP socket
`/run/user/1000/d3a.qmp`; `--virtio-gpu` now gives the device `id=gpu0` so `screendump` can name it), then in the guest as root:

```sh
pkg add swift-runtime-6.4.4.pkg                  # tools/swift-cross/make-runtime-pkg.sh aarch64
env ASSUME_ALWAYS_YES=yes IGNORE_OSVERSION=yes pkg install -y seatd libinput wlroots020 mesa-dri mesa-libs libxkbcommon \
    xkeyboard-config cairo harfbuzz fontconfig freetype2 dejavu pixman wayland jpeg-turbo png
tar -C / -xf otorongo-stage-aarch64.tar
service ldconfig restart
sh /usr/local/share/otorongo/stage/finish-stage-guest.sh     # makes /usr/local/Applications/*.app with the installed otorongo-bundle
pw useradd oto -m -G video -s /bin/sh
sysrc seatd_enable=YES otorongo_session_enable=YES otorongo_session_user=oto otorongo_session_vt=9 \
      otorongo_session_autologin=YES otorongo_session_args="WLR_DRM_DEVICES=/dev/dri/card1"
service seatd start; service otorongo_session start
```

QMP: `python3 tools/swift-cross/d3-qmp.py screendump FILE.ppm gpu0`, `... key meta_l n`, `... move X Y` (0 to 32767), `... click`
(`QDEV=video0` sends to the virtio devices instead of the USB ones).

**Stage design.** `make-otorongo-stage-aarch64.sh` repeats `tools/stage-install.sh`'s layout (bin, lib/otorongo with the one set of kits
taken from the shell build, libexec/otorongo, resource bundles, `otorongo-session`, the lsd agent plist) plus the two rc scripts. The
`.app` bundles need `otorongo-bundle`, an aarch64 program that cannot run on the amd64 host, so the tar carries their inputs (the built
applications and resource bundles, the `make-*-app.sh` wrappers) in `share/otorongo/stage/` and `finish-stage-guest.sh` runs the
installed tool once in the guest. Third-party libraries (wayland, wlroots, cairo...) come from the guest's pkg repository, not the tar
(`ldd` of every installed program shows no `not found` after the `pkg install` above). The Swift runtime is the `swift-runtime` package.

## Defects found and what was done

1. **Renderer on a card with no GPU path** (fixed, `WindowServerCore/Backend.swift`): on the virtio-gpu 2D card `wlr_renderer_autocreate`
   fails ("could not create a wlroots renderer", WindowServer exits). The Sway acceptance uses the pixman renderer for the same reason.
   Now, when it fails and `WLR_RENDERER` is unset, the backend sets `pixman` and tries once more. Cross-built and run in the guest
   without `WLR_RENDERER`: the session comes up identically. The Linux test suite was not run for this change (it is in the init path only).
2. **SwiftPM resource accessor** (worked around in `finish-stage-guest.sh`): programs inside `Finder.app` look for
   `otorongo-appearance_Appearance.resources` beside the `.app` (`resource_bundle_accessor.swift:12`), but `otorongo-bundle` puts it in
   `Contents/Resources`. The finish script links each one into the app directory too. Not understood why the amd64 jail does not need it
   (Foundation 6.4.4 in the aarch64 runtime against 6.4.0 there?); `otorongo-bundle` or the accessor wants a proper fix by the owner of devtools.
3. **rc script from before ea631727** wrapped the command in `su -m` (rc.subr's `${name}_user`), making `daemon -o` fail with "open: Permission
   denied"; fixed upstream in `ea631727` (the stage has the fixed script).
4. **The virtio tablet is rejected by libinput** ("QEMU Virtio Tablet: kernel bug: device failed touchpad sanity checks"). Its evdev
   capabilities (ABS_X/Y 0..32767, BTN_LEFT..EXTRA, BTN_TOUCH, REL_WHEEL) match what QEMU's device reports; libinput's classification comes from
   libudev-devd, which we did not change. The USB tablet and the virtio keyboard work, so the run does not depend on it. Not checked against stock FreeBSD.
5. **Menu bar clock**: SystemUIServer's `oto-menuextra-clock` logs `system(sendmsg: Bad file descriptor)` and the clock does not draw
   (visible in the screenshots: no time at the right of the menu bar). Not investigated.
6. **QMP screendump** of the first display (`ramfb`) stays black; the virtio-gpu card needs `device=gpu0`.

## Left

* Not done on aarch64: the greeter and PAM login (autologin only), the lock screen across a VT switch, an unplug/replug of an output (QEMU cannot do it), the `smoke/vt-session.sh` script (the same steps were run by hand), a run with the SMMU (`--iommu`).
* GPU rendering (Mesa on virtio-gpu 3D) is not tried; the software renderer carries the desktop.
* The `.pkg` form of the Otorongo stage (the tar is the unit here); the otorongo-kits package was not used (the kits come from this build's shell, for the same source as the programs).
* The tablet and clock items above.
