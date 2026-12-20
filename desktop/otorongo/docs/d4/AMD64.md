# D4 on amd64: the ports build and the smoke scripts in an AbyssBSD guest

Backlog row D4 (`docs/RELEASE2-BACKLOG.md`); D8, D17 and D19 are checked in the same guest. Run 2026-12-20. The owner's ruling: the
ports build runs in the amd64 guest (this file); aarch64 runs only the smokes (`AARCH64.md`).

**Result: the four ports build in the guest from the ports tree (about 12 minutes, KVM, 8 CPUs), their packages install on a clean
system with `pkg add`, and all 21 smokes pass against the installed system with no `.build` directory on the machine
(`find / -xdev -name .build` finds none); plus `vt-session.sh` on a real DRM card and `sdk-client.sh`.** The Firefox policy is read.
PAM login for a session started as an ordinary user works through the privileged helper `otorongo_authd` (see "D8"). Logs: [amd64/](amd64/).

## Setup (local, KVM)

- Image (build server, our kernel, FreeBSD 15.2 userland, board root): `ABYSS_ROOT_FREE=24g ABYSS_REMOTE_DIR=abyss/d4-amd64-src
  cargo xtask --remote image --arch x86_64 --release --root board --authorized-key "$(cat d4_key.pub)"`, 35 GB root image.
- Guest: `ABYSS_QEMU_EXTRA="-device virtio-gpu-pci,id=video0 -device virtio-keyboard-pci,id=vkbd,display=video0 -device
  virtio-mouse-pci,id=vmouse,display=video0" cargo xtask run --arch x86_64 --release --disk disk-board.img --forward 2381:22 --qmp
  /run/user/1000/d4a.qmp --mem 12G --smp 8 --no-vga`. Key-only ssh. A user `oto` (group `video`) runs the session and the smokes.
- Base packages from the FreeBSD 15 quarterly repository: `pkg` bootstrapped; `swift6` 6.4.0 (the stock package); `git`, `rsync`,
  `gmake`, `cmake`, `ninja`, `python3`; the runtime libraries; `seatd`; and for the foreign-application smokes `xmessage`, `kcalc`,
  `firefox`, `gtk3`, `geany`, `foot`, `xprop`, `xwininfo`. A shallow clone of the ports tree (`b34f6a261`) is `~/ports`.
- **A 10 GiB swap file** (`truncate -s 10g /swapfile; mdconfig -a -t vnode -f /swapfile; swapon /dev/md0`) had to be added for the
  `x11/otorongo` build: without swap the kernel kills `swift-frontend` ("out of swap space", the first build died with a
  half-written `.d` file) because **our kernel does not page anonymous memory and has no swap by default** (`docs/SWAP.md`). With
  12 GB and 8 jobs the compile of swift-syntax and the shell package needs more than that; the swap file stayed almost unused
  (under 100 MB) in the runs that passed. It is a guest setting, not a port one. See "What is left".

## The ports build

```sh
cd ~/otorongo && sh tools/ci/build-ports.sh -p -d -i        # as root: -d installs missing dependencies from pkg, -i registers each package
```

| Port | `make stage` | `check-plist` | `stage-qa` | `make package` | Package |
|---|---|---|---|---|---|
| `lang/swift-runtime` | ok | no issues | clean | ok | 18.5 MB |
| `x11/otorongo-foreign` | ok | no issues | clean | ok | 1.1 MB |
| `x11/otorongo` | ok | no issues | clean | ok | 4.6 MB |
| `devel/otorongo-devel` | ok | no issues | clean | ok | 9.3 MB |

Time: 05:30:33 to 05:42:07, 11.6 minutes for all four (the first run from an empty work directory: 12 minutes; the build server's
jail needed about 25). `stage-qa` was run without `DEVELOPER=yes`: its output has no `Warning:` or `Error:` line
(`amd64/ports-build.log`). No network use besides `pkg` and the ports tree.

`build-ports.sh` changed for this (D4): the default ports are the four above in dependency order; `-d` installs the build, library
and run dependencies of each port as root (it checks with `pkg query -e "%o = ORIGIN" %n`: `pkg info -qO` answers yes for any
origin on pkg 2.9); `-i` runs `pkg add -f` on each package right after it is made, so the next port's `pkg create` can register its
dependency (this closes the gap in `PORTS.md` §4: `pkg info -d otorongo` now lists `otorongo-foreign` and `swift-runtime`); the
dependencies' work directories are kept (`-DNOCLEANDEPENDS`).

## Clean install

Packages made above, then: `pkg delete -f otorongo-devel otorongo otorongo-foreign swift-runtime swift6; pkg autoremove`, the work
directories removed, `find / -xdev -path ~/ports -prune -o -name .build -print` empty, `pkg info | grep swift` empty. Then
`pkg install` of the dependencies (a local `pkg add` does not fetch missing dependencies: "Missing dependency 'cairo'"; the names
come from `pkg info -dF FILE.pkg`) and `pkg add` of the four files. `pkg info -d otorongo` lists `otorongo-foreign` and
`swift-runtime`; `pkg check -d` is clean. The smoke helpers (virtual keyboard and pointer, menu client, file chooser, the three
samples and their resource bundles: 13 files) are in `/usr/local/libexec/otorongo-smoke`, made by `tools/smoke/install-helpers.sh`
from the ports' own work directory before it was removed.

## The smokes against the installed system

```sh
su oto -c 'cd ~/otorongo && OTO_PREFIX=/usr/local sh tools/smoke/run-installed.sh -o ~/res'      # as the session's user, not root
sh tools/smoke/vt-session.sh -u oto                                                              # as root, from ssh
sh tools/smoke/sdk-client.sh /usr/local/lib/otorongo/sdk                                         # with swift6 on PATH
```

`OTO_PREFIX` makes every smoke take its programs from `bin`, `libexec/otorongo`, `Applications/*.app/Contents/*/NAME` and the
helpers (`tools/smoke/lib-products.sh`); `staged-session` runs with `OTO_STAGED_PREFIX=/usr/local`. Final run, packages built from
`8b7bb7b5`:

| Smoke | Result | Time | Notes |
|---|---|---|---|
| session | pass | 89 s | menus (GTK, Qt), notifications, portals, Dock, Finder, the clock |
| staged-session | pass | 9 s | |
| services | pass | 2 s | |
| greeter | pass | 12 s | fake authenticator; with real PAM as root: pass (below) |
| lock | pass | 10 s | |
| lock-trigger | pass | 14 s | |
| dockbounce | pass | 4 s | |
| dockhide | pass | 8 s | |
| effects | pass | 5 s | |
| finder-watch | pass | 2 s | |
| hotcorner | pass | 9 s | |
| activitymonitor | pass | 9 s | |
| systempreferences | pass | 22 s | |
| terminal | pass | under 1 s | |
| terminal-session | pass | 11 s | |
| textedit-files | pass | 25 s | |
| samples | pass | 9 s | `otorongo-bundle` makes the three sample bundles in the guest |
| xwayland | pass | 27 s | `xmessage` |
| xwayland-qt | pass | 25 s | `kcalc`; needs the `_NET_WM_PID` fix below |
| gtkchooser | pass | 11 s | `gtk3` |
| gtktheme | pass | 17 s | the installed `otorongo-foreign` theme |
| vt-session | pass | | real DRM card (virtio-gpu), rc script, `seatd`, VT 9, away to VT 1 and back, "all steps passed" |
| sdk-client | pass | 2.8 s | `sdk-client: ok 0`: a program built against `/usr/local/lib/otorongo/sdk` with the stock `swift6` |
| Firefox policy | pass | | `about:policies` in headless Firefox 162 lists `browser.tabs.inTitlebar` from `lib/firefox/distribution/policies.json` (`amd64/firefox-policies.png`) |

No smoke is not applicable on amd64. 24 of 24 pass: 21 from `run-installed.sh`, `vt-session`, `sdk-client` and the Firefox policy.
(The ESR build reads `lib/firefox-esr/distribution`: not installed here, so the second copy for ESR is still unproven.)

## D8: the rc scripts and PAM

- **`otorongo_settings_helper`**: `sysrc otorongo_settings_helper_enable=YES; service otorongo_settings_helper start` leaves a running
  daemon and `/var/run/otorongo/settings-helper.sock` (mode 0666). A plan (time zone, host name) sent by root: status 0, and
  `/etc/localtime` and `hostname` change; from `oto` outside `wheel`: status 1 "not permitted", nothing changes; with `oto` added to
  `wheel`: status 0; a zone name `../etc`: status 2 (bad field). Verified on the first install and the final one (start, status, stop).
  The client was a ten-line C program speaking `PlanWire` (there is no command line client).
- **`otorongo_session`**: started by rc in `vt-session.sh` (`otorongo_session_autologin`): `loginwindow` takes VT 9, starts the seven
  components, "session is up (7 of 7 component(s) running)"; `service otorongo_session stop` ends it.
- **`etc/pam.d/otorongo`**: installed as a sample and copied by the package's finish script. `greeter.sh` with a real account
  (`OTO_GREETER_PASSWORD=...`) as root: the right password starts the session, a wrong one is refused; a temporary `pam_deny` in
  the file made the right password fail, so this file is the one consulted. As the unprivileged `oto` this failed (`pam_unix`
  cannot read `master.passwd`); the owner chose a privileged helper, below.
- **`otorongo_authd`** (the helper, 2026-12-20, `docs/AUTH-HELPER.md`): `sysrc otorongo_authd_enable=YES; service otorongo_authd start`
  leaves a daemon and `/var/run/otorongo/auth.sock` (mode 0666, in a root-owned 0755 directory). **`greeter.sh` with
  `OTO_GREETER_PASSWORD` as the ordinary user `oto` passes with a real PAM conversation**: the wrong password is refused (syslog:
  `denied oto for uid 1001 pid ...: refused by PAM`), the right one logs in (`accepted oto ...`); with the helper stopped the same
  run fails (the stale socket makes the client fall back to PAM in its own process, which cannot read the password database), so the
  helper is what makes it work. `service otorongo_authd stop` and `restart` are clean (no process, no socket file left after the
  fix to `stop_postcmd`). Log: [amd64/pam-helper.log](amd64/pam-helper.log). Packages were built in the guest by `build-ports.sh`
  (this also caught a FreeBSD-only compile error that Linux did not show: `SOCK_SEQPACKET` is an enum there, so the socket is made in C).
  Not run in the guest: the lock screen (same `PAM.authenticate`, same path), a hung conversation's kill at 15 seconds and the limit of
  8 (unit tests cover the decisions and the codec; the child, kill and busy paths are in `auth-helper/main.swift` only).

## D19

- `icon-theme.cache` is made by the `gtk-update-icon-cache` package trigger when `otorongo-foreign` is installed *after*
  `gtk-update-icon-cache`; the port now says `RUN_DEPENDS+= gtk-update-icon-cache` so that the order is guaranteed. After the clean
  install the file is there (5160 bytes).
- `libdrm`, `libinput` and `libseat`: not needed. `readelf -d` of `bin/WindowServer`, `bin/loginwindow`, `lib/otorongo/*.so` and
  `libexec/otorongo/*` lists no `NEEDED` entry for any of them (wlroots loads them). What *was* missing is `libxcb.so` (below),
  now in `LIB_DEPENDS`.
- The release build of the whole `otorongo-appkit` package still fails (`wc-runloop-probe` uses `@testable import`): not touched; the
  ports build the products, not the package.

## Defects found and fixed

1. **A descriptor closed before its last use (optimised builds).** An `OwnedFD` is closed after its last use, and passing `.raw` as
   that last use closes it before the call runs: the call got `EBADF` (the menu bar's clock: `sendmsg: Bad file descriptor`,
   "no clock in the bar"). Fixed with `let fd = ….release(); defer { close(fd) }` in the log out, hot corner, services, menu and
   settings clients (`46a1f6db`); the other agent fixed the menu extras and the bridge senders (`d1f4ec75`).
2. **Programs outlived their compositor.** AppKit applications kept running after the WindowServer went, and held the session's
   pipes open (`services` and `dockbounce` hung: on FreeBSD `timeout(1)` waits for every descendant). `NSApplication` now ends the
   process when the compositor closes the connection (`46a1f6db`); `run-installed.sh` uses a watchdog, not `timeout(1)`, and
   reports and stops programs of the install left running.
3. **`otorongo-bundle` failed with EPERM for a non-root user** copying files that root owns (everything under `/usr/local`):
   Foundation's `copyItem` calls `fchown(fd, 0, 0)` and `extattr_list_fd`. `BundleCore` has its own `copyTree` (links, modes, no
   owner), with a test (`46a1f6db`). This made `samples` fail.
4. **`/run/user` does not exist on FreeBSD**: `staged-session`, `hotcorner`, `lock-trigger` fall back to `/var/tmp`.
5. **`xwayland-qt`: Qt's menus under XWayland were never paired on FreeBSD** (`names no process (pid 0)`): the Xwayland package's
   resource extension gives wlroots no peer pid (the other agent's diagnosis, `AARCH64.md`), and `_NET_WM_PID` is on the window
   (63032 in the guest). `tw_xsurface_pid` now reads that property over its own connection to the X server (libxcb; the CWlroots
   target links it, `LIB_DEPENDS` has `libxcb.so`) when wlroots has none. It is the client's claim and still only a claim: the
   bridge accepts the registration only if the kernel's pid for the registering connection equals it (`8b7bb7b5`). **This is the
   "read `_NET_WM_PID` in the WindowServer" option of `AARCH64.md`; the aarch64 smoke should pass with it** (not run there).
6. **`libdispatch: BUG … kevent delete: Bad file descriptor`** (in `/var/log/messages`, Terminal and SystemUIServer, at the end of
   a session): a dispatch source was cancelled (asynchronously) while its descriptor was closed at once. Terminal's sources and
   SystemUIServer's folder watcher now keep their descriptors until the cancel has run (`7c7aa0ee`). Terminal's message did not come
   again in the final run; **SystemUIServer's still did once** (05:45:22, from the Wayland connection's source in `WaylandBackend`):
   fixed the same way in the working tree (the connection source has a duplicate, closed by its cancel handler); the 623 AppKit tests
   pass on Linux, **not re-run in the guest**. The message is a warning at the end of a session, not a failure.
7. **Packaging**: `otorongo-foreign` depends on `gtk-update-icon-cache` (D19); `build-ports.sh` as above.

## What is left

- **PAM as an ordinary user: done** (`otorongo_authd`, above). Open there: the hung-conversation and busy paths in a guest, aarch64.
- **Memory.** The `x11/otorongo` build needs swap in the guest (above), because our kernel pages nothing out; `docs/SWAP.md` and the
  release-2 item on swap cover it. 12 GB without swap is not enough for 8 jobs of the Swift compiler.
- Re-run the guest once with the `WaylandBackend` fix (defect 6) and check `/var/log/messages` for dispatch warnings; the aarch64
  smoke `xwayland-qt` with the `_NET_WM_PID` fix; Firefox ESR's second copy of the policy; a poudriere build.
- `install-helpers.sh` was run from the ports' work directory of the build before the last two source commits (neither touches a
  helper); the helpers are not part of any package, and the smokes want them beside the install.
- The smokes ran on the guest's single copy of the tools, `rsync`ed from this tree; `run-installed.sh` needs nothing else from it.
