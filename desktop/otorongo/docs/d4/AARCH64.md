# D4 on aarch64: the smoke scripts in an AbyssBSD guest

Backlog row D4 (`docs/RELEASE2-BACKLOG.md`). The owner's ruling: the ports build runs in the amd64 guest (`AMD64.md`); on
aarch64 only the **smoke scripts** run, against the cross-built install in a QEMU guest of our kernel. Run 2026-12-20,
QEMU 11.1.3 (TCG, no KVM), 4 CPUs, 4 GiB, board-root image of this repository's HEAD (`cargo xtask --remote image --arch aarch64
--release --root board`), FreeBSD 15.2 userland, packages from the FreeBSD 15 aarch64 repository.

**Result: all 21 applicable smokes pass; 1 (the SDK client) is not applicable.** The Qt menu smoke failed in the first run and
passes since the amd64 agent's fix (`8b7bb7b5`, see "What failed"). The session on a real DRM card (`vt-session.sh`, virtio-gpu, seatd, libinput) passes; the settings
helper's rc script and the PAM login (greeter, real account) pass (D8). All results come from one run of all smokes in one guest,
logs in [aarch64/](aarch64/).

## Results

Every smoke ran as root in the guest against the installed system (`OTO_PREFIX=/usr/local`, programs from `bin`, `libexec/otorongo`,
`Applications/`, helpers from `libexec/otorongo-smoke`; nothing read from a `.build` directory), headless unless noted, with
`OTO_SMOKE_SLOW=3` (every `sleep` and time limit three times longer; see "The slow-CPU knob"). Times are wall clock in the guest.

| Smoke | Result | Time | Notes |
|---|---|---|---|
| session.sh | pass | 278 s (180 s in an earlier run) | does **not** pass at `OTO_SMOKE_SLOW=1` (typed keys and clicks outrun the Finder: 7 of its checks fail on timing alone) |
| staged-session.sh | pass | 30 s | `OTO_STAGED_PREFIX=/usr/local OTO_SMOKE_WAIT=30` (its own knob; 8 s default is too short, 10 s flaked) |
| services.sh | pass | 8 s | |
| greeter.sh | pass | 57 s | fake authenticator; a second run with real PAM (`OTO_GREETER_PASSWORD`, root's real password): pass, 56 s |
| lock.sh | pass | 45 s | fake authenticator |
| lock-trigger.sh | pass | 38 s | |
| dockbounce.sh | pass | 10 s | |
| dockhide.sh | pass | 24 s | |
| effects.sh | pass | 22 s | the 150 ms scale-effect checks hold under emulation |
| finder-watch.sh | pass | 6 s | |
| hotcorner.sh | pass | 27 s | |
| activitymonitor.sh | pass | 28 s | |
| systempreferences.sh | pass | 83 s | |
| terminal.sh | pass | 2 s | runs the cross-built `oto-terminalsmoke` (no `swift build`); vi and top |
| terminal-session.sh | pass | 50 s | |
| textedit-files.sh | pass | 94 s | |
| samples.sh | pass | 30 s | Tally, Scribble, TextTools bundles made in the guest by `otorongo-bundle` |
| xwayland.sh | pass | 81 s | `pkg install xmessage xwayland`; frame counts and `timeout` scaled by the knob |
| gtkchooser.sh | pass | 52 s | `pkg install gtk3`; the C test program is built by the base system's `cc` in the guest |
| gtktheme.sh | pass | 52 s | theme installed first (`tools/foreign/install.sh /usr/local`, as the otorongo-foreign package does) |
| vt-session.sh | pass | 12 s | **real DRM** (virtio-gpu card 1, pixman renderer), rc script, seatd, VT 9, switch to VT 1 and back; "all steps passed" |
| xwayland-qt.sh | pass (second run, 76 s) | 76 s | failed in the first run (X window with no process id); passes with `8b7bb7b5` (`_NET_WM_PID` read over libxcb; `pkg install libxcb`): `service: menus.kcalc_w1.3041`, logs `aarch64/*.rerun.log` |
| sdk-client.sh | not applicable | | needs the SDK (`devel/otorongo-devel`) and a native Swift compiler in the guest; there is no compiler build for aarch64 |

Also checked (D8, aarch64):

* `otorongo_settings_helper` rc script: `sysrc otorongo_settings_helper_enable=YES; service otorongo_settings_helper start` leaves a
  running daemon and `/var/run/otorongo/settings-helper.sock` (mode 0666). A plan to set the host name sent by root: status 0 and
  `hostname` changed; the same plan from user `oto` (not in `wheel`): status 1, "not permitted", host name unchanged. `stop` ends
  the daemon (the socket file stays; the next `start` removes it, as the script's prestart does). The client was a ten-line C program
  speaking `PlanWire` (there is no command line client).
* `etc/pam.d/otorongo` (the stage installs `otorongo.sample` and the finish script copies it, as the port's `@sample` does):
  `greeter.sh` with a real account and `OTO_GREETER_PASSWORD`: a wrong password is refused, the right one starts the session
  (`aarch64/greeter-pam.log`). It must run as root (like `loginwindow` at login): as `oto`, `pam_unix` cannot read
  `master.passwd`. The lock screen uses the same `PAM.authenticate`; `lock.sh` still uses its fake authenticator.
* `otorongo_session` rc script on a real DRM card: `vt-session.sh` (above). The compositor log says `(drm), renderer pixman`; the
  libinput line "QEMU Virtio Tablet: kernel bug: device failed touchpad sanity checks" is the known D3 finding (USB tablet and virtio keyboard work).

## What failed, and why

**xwayland-qt.sh: fixed by the amd64 agent's commits `8b7bb7b5`/`2c14c421`** (`tw_xsurface_pid` falls back to the window's
`_NET_WM_PID` over the WindowServer's own libxcb connection). Re-run on aarch64 after rebuilding the programs from main and
`pkg install libxcb`: xwayland-qt, xwayland, gtkchooser and gtktheme all pass (76, 81, 53, 49 s, `OTO_SMOKE_SLOW=3`). The first-run analysis follows.

**xwayland-qt.sh as first found (not the guest's fault).** kcalc on Qt's xcb platform maps under Xwayland and registers its
dbusmenu with the registrar (`registrar: window 4194311 of :1.1`), but no menu service appears. The WindowServer now says why
(`XWayland: X window 4194311 (kcalc) names no process (pid 0): its menus are not looked for`): wlroots takes an X window's process
id only from the X server's XRes extension (`xwm.c`, `read_surface_client_id`; it reads `_NET_WM_PID` but "intentionally ignores"
it), the X server asks the kernel through `getpeereid`, and FreeBSD's `x11-servers/xwayland` package is built with that path
(`nm -D Xwayland` imports `getpeereid`, not the `LOCAL_PEERCRED`/`cr_pid` branch of `GetLocalClientCreds`), which has no process id.
A test client (`xcb_res_query_client_ids` on kcalc's window) returns no ids, while `_NET_WM_PID` on the window is right
(22494). Our kernel is not the cause: `getsockopt(LOCAL_PEERCRED)` returns the right `cr_pid` on accepted and connected sockets
(checked with a small C program). The bridge's pairing deliberately requires the registrar's connection pid to equal the window's pid
(`Bridge.pairX11Windows`: "an X window id is known to every X client"), so no Qt-on-X11 menu can be paired on FreeBSD with this
Xwayland package. The smoke had never run before (jails had no kcalc, D17), so this is a finding, not a regression. Options for
the owner: patch the Xwayland port's `HAVE_XUCRED_CR_PID` (the smaller change: XRes then answers), read `_NET_WM_PID` in the
WindowServer through its own X connection, or accept a registration whose window has no pid when its connection's uid matches
(weaker). Nothing was changed in the pairing rule.

## Defects found and fixed

1. **Finder's resource bundle** (the D3 left-over). SwiftPM's generated `Bundle.module` looks for `otorongo-appearance_Appearance.resources`
   beside the `.app` and then at the absolute path of the build (`resource_bundle_accessor.swift:12`, "could not load resource bundle:
   from /usr/local/Applications/Finder.app/... or /home/.../release/..."), but `otorongo-bundle` puts it in `Contents/Resources`.
   The amd64 jail only worked because the build tree was still there. Fixed at the root, `Appearance.resourceBundle`: look in
   `Contents/Resources` of the running application first (`.bundle` and `.resources` both), then `Bundle.module`
   (`a12ff055`). The workaround in `finish-stage-guest.sh` (links beside the `.app`) is gone. The cross build names the bundles
   `.resources`, the native amd64 build `.bundle`.
2. **The menu bar clock never drew** (the D3 `sendmsg: Bad file descriptor`). `OwnedFD` is closed after its last use, which for
   `runExtra(on: bar.raw)` is *before the call*: the first send used a closed descriptor, in an optimised build. `runHelper` takes
   the descriptor with `release()` (`d1f4ec75`). The amd64 agent fixed the same pattern in six other places (`46a1f6db`); this run
   fixed two more: `BridgeSender.deliver` (the WindowServer's messages to the dbus-bridge) and `LaunchWire.call` (`e5c76630`).
3. **session.sh and the GTK theme smoke assumed a bare tree.** With an install in sight, lsd found TextEdit for the text file the
   smoke opens from the desktop (instead of the smoke's own reader) and TextEdit then took the keys meant for the Finder; GTK read
   Adwaita from the system's GSettings schemas instead of `settings.ini`. Fixed in the smokes: lsd is given a directory with the
   Finder (and SystemPreferences) bundle only; GTK is given a data directory with the theme and icons only.
4. **Timing assumptions of fast CPUs** (below): a knob, not an edit of the logic.
5. **xwayland.sh, xwayland-qt.sh**: the server's `--frames` count and the clients' `timeout` are fixed numbers; both now scale.
6. **Diagnostics**: the WindowServer logs a failed message to the bridge and an X window with no pid; the bridge logs each X window
   it is told of and each registration it does not pair, with both process ids. (They found the pid problem above.)

Smoke assumptions found and fixed by the amd64 agent in parallel (shared files, `lib-products.sh` and the `OTO_PREFIX` support):
the application name with a space (`Activity Monitor.app`), the installed layout. This run added to `lib-products.sh` the slow-CPU
knob and `oto_scale`.

## The slow-CPU knob

`OTO_SMOKE_SLOW=N` (in `tools/smoke/lib-products.sh`, sourced by every smoke that drives a session): `sleep` becomes a shell
function that sleeps N times as long, so every fixed pause, poll loop (they count sleeps) and `{ sleep …; printf …; } | point`
pipeline stretches; `oto_scale N` multiplies counts and time limits that are not sleeps. N=3 passes everything that can pass here.
The scripts' own knobs (`OTO_SMOKE_WAIT`, `OTO_SMOKE_WINDOW_WAIT`) are used where they exist. Without the knob, session.sh fails
on seven timing checks under TCG (clicking the desktop icon before the Finder has drawn, and so on); hotcorner, services, dockbounce,
dockhide, effects, finder-watch, lock, greeter, terminal-session and textedit-files passed at the defaults (with `OTO_SMOKE_WAIT=15`
where they have it) in the first pass.

## Reproducing it

On the build server (Swift cross toolchain in `~/swift-build`), sources rsynced to `~/swift-build/d4-aarch64/otopk-src`:

```sh
# six packages, release, one scratch directory each (absolute paths: a relative scratch path is resolved inside the package)
for p in windowserver shell services devtools apps samples; do
  sh tools/swift-cross/build-package.sh $T/otopk-src/Packages/otorongo-$p $T/$p -c release & done; wait
sh tools/swift-cross/make-otorongo-stage-aarch64.sh   # the install as a tar: bin, libexec/otorongo, lib/otorongo, Applications inputs,
                                                       # rc scripts, LaunchAgents, pam sample, libexec/otorongo-smoke (helpers, otorongo-foreign)
sh tools/swift-cross/make-d4-tree-aarch64.sh           # tools/ of Otorongo (the smoke scripts) as a tar for /usr/local/oto-d4
ABYSS_ROOT_FREE=6g ABYSS_REMOTE_DIR=abyss/d4-aarch64-src cargo xtask --remote image --arch aarch64 --release --root board --authorized-key "$(cat KEY.pub)"
```

On the workstation: boot the image (`cargo xtask run --arch aarch64 --release --smp 4 --mem 4G --disk DISK --forward 2244:22 --qmp /run/user/1000/d4a.qmp --usb --virtio-gpu`),
copy `swift-runtime-6.4.4.pkg` (`make-runtime-pkg.sh aarch64`) and the two tars, and in the guest as root:

```sh
export ASSUME_ALWAYS_YES=yes IGNORE_OSVERSION=yes
pkg add swift-runtime-6.4.4.pkg
pkg install -y seatd libinput wlroots020 mesa-dri mesa-libs libxkbcommon xkeyboard-config cairo harfbuzz fontconfig freetype2 \
    dejavu pixman wayland jpeg-turbo png hwdata xwayland xmessage dbus gtk3 noto-basic kcalc geany pkgconf   # 144 + 79 packages
tar -C / -xf otorongo-stage-aarch64.tar; tar -C / -xf d4-tree-aarch64.tar
service ldconfig restart; sh /usr/local/share/otorongo/stage/finish-stage-guest.sh      # .app bundles (otorongo-bundle), pam service
OTO_FOREIGN=/usr/local/libexec/otorongo-smoke/otorongo-foreign sh /usr/local/oto-d4/tools/foreign/install.sh /usr/local   # GTK theme
cd /usr/local/oto-d4 && OTO_PREFIX=/usr/local OTO_SMOKE_SLOW=3 sh tools/smoke/session.sh     # and the others; staged-session: OTO_STAGED_PREFIX=/usr/local
# the DRM session
pw useradd oto -m -G video -s /bin/sh; sysrc seatd_enable=YES otorongo_session_args="WLR_DRM_DEVICES=/dev/dri/card1"; service seatd start
OTO_PREFIX=/usr/local sh tools/smoke/vt-session.sh -u oto -v 9
```

(`pkg install` of 144 packages took about 25 minutes over QEMU's user network; all of this ran in 1 guest of 1 GiB of root.)

## What is left

* The virtio tablet is still rejected by libinput (D3), and the menu-bar clock now draws, but the D3 screenshots were not retaken.
* `sdk-client.sh` has no aarch64 run until a native compiler build of the SDK exists in the guest.
* The smokes' `OTO_SMOKE_SLOW` does not reach `vt-session.sh` and `staged-session.sh` (they have their own waits, which sufficed).
* Not tried on aarch64: Firefox policy and GIMP (the rest of D17), the SMMU (`--iommu`).
