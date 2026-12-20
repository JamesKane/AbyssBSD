# Ports: building the FreeBSD packages

- Status: first cut, **staged, plist-checked and packaged in the CI jail; not yet installed in a clean jail** (Phase 7 S3)
- Date: 2026-12-17
- Decisions: [PHASE7](PHASE7.md) P7.0b (amended), [ADR-0008](adr/0008-install-layout.md); spike
  [G](spikes/G-static-linking.md) (the Swift runtime)

## 1. Layout

The overlay is `ports/` in this repository. It is a **runtime + devel pair from one source tree** (SwiftPM path
dependencies compile their dependencies from source, so one port per package would rebuild the kits below it):

| Port | Package | Contents |
|---|---|---|
| `x11/otorongo` | `otorongo` | What `tools/stage-install.sh` stages, minus the SDK: `bin/` (`loginwindow`, `WindowServer`, `open`, `otorongo-session`), `libexec/otorongo/` (the session's components), `share/otorongo/LaunchAgents`, `Applications/` (`Finder`, `TextEdit`, `Terminal`, `Preview`, `System Preferences`, `Activity Monitor`); rc.d scripts `otorongo_session`, `otorongo_settings_helper` and `otorongo_authd` (the root PAM helper, `docs/AUTH-HELPER.md`); PAM service sample `etc/pam.d/otorongo.sample` |
| `devel/otorongo-devel` | `otorongo-devel` | The SDK, staged by `tools/stage-sdk.sh`: `bin/otorongo-bundle`, `lib/otorongo/sdk/` (`Modules/*.swiftinterface`, `lib/libAppKit.a`, `include/module.modulemap` and headers, `plugins/AppKitMacros`), `share/doc/otorongo-devel/SDK.md` |
| `x11/otorongo-foreign` | `otorongo-foreign` | `lib/firefox/distribution/policies.json` (`browser.tabs.inTitlebar` = 0, status `default`), the GTK 3/4 theme `Otorongo-Aqua`, the icon and Xcursor theme `Otorongo`, `share/otorongo/foreign/settings.ini`, `share/doc/otorongo-foreign/` (Qt notes, FOREIGN-THEME.md). Options `FIREFOX` (default on: depends on `www/firefox`) and `GIMP` (off: `graphics/gimp-app`) |

`x11/otorongo/Makefile.common` is included by all three: the one source distfile (`GH_ACCOUNT=JamesKane`,
`GH_PROJECT=Otorongo`, version 0.7.0 and a **placeholder tag**), the vendored swift-syntax, the build helper, the licences.
`x11/otorongo` depends on `x11/otorongo-foreign` (so `pkg install otorongo` brings the Firefox policy and the themes);
`devel/otorongo-devel` depends on `x11/otorongo` (the Appearance resource bundle that `otorongo-bundle` reads is linked
into `bin/` by the runtime). No separate meta-port was needed.

Each port runs `swift build -c release` for its own packages (the runtime: shell, services, windowserver, devtools'
`otorongo-bundle`, apps; the SDK: appkit's `AppKit` product and `otorongo-bundle`; foreign: devtools' `otorongo-foreign`),
so the kits compile once per package that has programs. `PREFIX` is passed to `tools/stage-install.sh -p`, so the
installed `otorongo-session` names the right paths. `plist` entries are generated from the staged tree (the theme and font
bundles run to hundreds of files); `check-plist` confirms it.

### swift-syntax, offline

`Packages/otorongo-appkit/Package.swift` uses `.package(path: $OTO_VENDORED_SYNTAX_DIR)` when that variable is set and the
GitHub URL otherwise (the same requirement as before, checked with `swift package dump-package`; the Linux
`tools/dev test appkit` still passes: 621 tests). The ports set it to `${WRKSRC}/vendor/swift-syntax`, which `GH_TUPLE`
extracts from the 604.0.0 tag (the version in `Package.resolved`). The directory must be named `swift-syntax`.

### The Swift runtime

The programs link the Swift runtime and Foundation dynamically. `x11/otorongo` run-depends on **`lang/swift-runtime`**
(the 85 MB subset of the toolchain's shared libraries, in `/usr/local/lib/swift-runtime`, registered with `ldconfig` so the
toolchain's `RUNPATH` does not matter; port in `ports/lang/swift-runtime`; the package for amd64 and aarch64 is made by
`tools/swift-cross/make-runtime-pkg.sh`, see `docs/SWIFT-AARCH64.md`, D8a). `lang/swift6` is a build dependency only.
`devel/otorongo-devel` run-depends on `swift-runtime` as well; a client brings its own compiler.

**The kits are shared libraries.** Every kit package's library product is `.dynamic` (CoreGraphics, OtoPlatform, OtoIPC,
Appearance, and one product each for the text kits, `OtoTextKit`, and for AppKit with its runtime and Wayland client,
`OtoAppKit`: products that share targets would each carry a copy of them, and two copies of a class are two types). A
program that uses a kit's symbols names that product itself, since the linker does not look through a library's own
dependencies. `tools/stage-install.sh` installs the set once, from the shell's build, into `PREFIX/lib/otorongo`; the port
registers that directory with `ldconfig` (`USE_LDCONFIG`), so every program finds the one copy. Each package's build makes
its own copy of the libraries from the same sources, with the same flags and the same exported symbols (checked on five of
them; only paths inside differ), so the programs of all packages run against the one set. The SDK build is unchanged in kind
(`build-sdk.sh` builds `OtoAppKit` with library evolution and still ships a static `libAppKit.a`, a different build from the
installed libraries).

Checked 2026-12-19 in the CI jail (FreeBSD 15.1 amd64, `swift6` 6.4.0): every package's tests pass with the dynamic kits
(integration 54 tests, appkit 576, windowserver 267, shell, apps, devtools, text, coregraphics and the rest; one
`NotificationTests` case failed once in services and passed in six reruns); `ldd` of every staged program names the one set in
`lib/otorongo`; `build-sdk.sh`, `stage-sdk.sh` and `smoke/sdk-client.sh` pass. `tools/ci/build-ports.sh -p -s` with
`-Xswiftc -no-toolchain-stdlib-rpath` (the programs' `RUNPATH` is `$ORIGIN`, no path into the toolchain) with the
`swift-runtime` package installed in the jail: all three ports stage, `check-plist` finds nothing, `stage-qa` reports no
error, the packages build (`otorongo` 4.6 MB, was 10.2 MB; `otorongo-devel` depends on `swift-runtime`), and the headless
session runs from the staged tree (`staged-session: ok`). aarch64: the kits are cross-built into the `otorongo-kits` package and proven in an aarch64 guest (docs/SWIFT-AARCH64.md); the ports build itself is amd64 only.

### The SDK, and what it lacks

`devel/otorongo-devel` ships **`.swiftinterface` files** for the kits (`lib/otorongo/sdk/Modules/`), built by `tools/build-sdk.sh`
(`swift build --enable-parseable-module-interfaces` with `-enable-library-evolution` for every kit, in
`Packages/otorongo-appkit/.build-sdk`), so a client's own Swift 6 compiles them on first use; `libAppKit.a` comes from the
same build. The SDK is checked by compiling and linking `import AppKit` and an `@Responder` class with `swiftc` against the
staged tree with no `.swiftmodule` anywhere (`tools/smoke/sdk-client.sh SDKDIR`: ok on Linux with Swift 6.3.1, and in the jail
with Swift 6.4 on the port's stage). The build pins `--build-system native`: SwiftPM 6.4's default keeps the interfaces under
`Intermediates.noindex`. `SDK.md` has the command line.
The kits' own manifests still ask for library evolution only for CoreGraphics, OtoRuntime and AppKit; the SDK build asks it
of all of them, which needed `@frozen` on a few closed enums (RTF alignment and direction, wire results, the frame buttons)
and the module `OtoAttributes` (it was `OtoAttributeValue`, named like its class, which a swiftinterface cannot spell).
SwiftPM consumption (a `Package.swift` that finds the SDK) is not done.

### Not shipped

- **The `.desktop` to `.app` post-install hook** (FOREIGN-APPS §6, ARCHITECTURE §6.3: a task of the services package):
  nothing in `Packages/*/Sources` implements it. Documented, skipped; the packages need only a `@postexec` line when it
  exists.
- A meta-port, `/Applications`, man pages (S5); aarch64 packages of the desktop (the runtime package exists, the SwiftPM build of the desktop does not run on aarch64 yet).

## 2. Running a session

- `service seatd enable`/`sysrc seatd_enable=YES`; the user must be in group `video`.
- `sysrc otorongo_session_enable=YES otorongo_session_user=NAME otorongo_session_vt=9` (add
  `otorongo_session_autologin=YES` to skip the greeter). The script (`REQUIRE: LOGIN seatd`) makes `/var/run/user/UID`,
  switches to the VT as root with `loginwindow --activate-vt N` (it opens `ttyv(N-1)` first: `vt(4)` switches only to an
  opened window; see `docs/d3/SESSION.md`), waits for `/var/run/seatd.sock`, and starts `otorongo-session` through `daemon -u NAME`, with
  `LIBSEAT_BACKEND=seatd`. Output: `/var/log/otorongo_session.log`.
- `sysrc otorongo_settings_helper_enable=YES` starts the root `settings-helper` (socket
  `/var/run/otorongo/settings-helper.sock`, default of `OTO_SETTINGS_SOCKET`; it serves root and `wheel`).
- `sysrc otorongo_authd_enable=YES` starts the root `auth-helper` (socket `/var/run/otorongo/auth.sock`, `OTO_AUTH_SOCKET`):
  without it the login window and the lock screen, which run as the session user, cannot check a password through
  `pam_unix`. They use it when its socket exists and fall back to PAM in their own process otherwise (`docs/AUTH-HELPER.md`).
- **Not run.** Neither rc script was started (no root in the jail, no display); `sh -n`-level only. How a daemon started by
  `rc` obtains a seat on a VT is exactly what PHASE2 P2.0b (the metal run, Phase 7 S8) has to show.

**PAM.** The login window and the lock screen ask the service `PAM.defaultService()`: `otorongo` when `/etc/pam.d/otorongo` or
`/usr/local/etc/pam.d/otorongo` exists (the port copies its sample to the latter), else `login`; `OTO_PAM_SERVICE` names one
outright. Not yet tried against a real PAM stack with the port installed (the metal run).

## 3. Building

### In the CI jail, unprivileged (what was verified)

```
tools/dev freebsd tools/ci/build-ports.sh -p -s            # all three ports
tools/dev freebsd tools/ci/build-ports.sh -k x11/otorongo-foreign    # one port, keep its work directory
```

`tools/ci/build-ports.sh` (read its header for the options and environment):

1. shallow-clones the FreeBSD ports tree into `~/ports` if it is absent (`git clone --depth 1
   https://git.freebsd.org/ports.git`; the clone of 2026-12-17 was `37e8a0c32`);
2. copies `ports/` to `~/oto-ports/overlay` and makes the source distfile from the synced tree (a tarball without `.build`
   and `.git`, named and laid out as GitHub's `JamesKane-Otorongo-0.7.0_GH0.tar.gz`, so uncommitted work builds;
   `OTO_TARBALL=` takes a `git archive` instead), then `make makesum` (swift-syntax is fetched from GitHub here);
3. for each port: lists the build/library dependencies that are not installed, then `make stage`, `make check-plist`,
   `make stage-qa` and, with `-p`, `make package`, all with `-DNO_DEPENDS BATCH=yes DISABLE_VULNERABILITIES=yes
   PORTSDIR=~/ports OVERLAYS=<copy> DISTDIR=… WRKDIRPREFIX=…`;
4. with `-s`, runs `tools/smoke/staged-session.sh` against the **port's stage** (`OTO_STAGED_PREFIX=`), with the port's source
   tree moved aside so no resource can come from a `.build` directory.

### In poudriere on the build host (the owner's step; not run)

The overlay has no `distinfo` (its checksums belong to a release, not to a local tarball). To release: tag
`v`/`0.7.0` on GitHub (set `DISTVERSION` and, if the tag differs, `GH_TAGNAME` in `Makefile.common`), run
`make -C ports/x11/otorongo makesum`, commit the `distinfo`. Then, with the overlay registered as a ports tree
and the usual jail:

```
poudriere ports -c -p otorongo -m null -M /path/to/Otorongo/ports
poudriere bulk -j 151amd64 -p default -O otorongo x11/otorongo devel/otorongo-devel x11/otorongo-foreign
```

Notes: the `FIREFOX` option is on by default, so the bulk build also builds `www/firefox` (a long build; set
`x11_otorongo-foreign_UNSET=FIREFOX` in the options to leave it out). Poudriere builds without network after fetching the
distfiles (the swift-syntax tarball is a `GH_TUPLE` distfile); that SwiftPM then stays offline is checked in the jail, but
there the network was available (§4). `pkg install otorongo` from the resulting repository is the test the roadmap names, in
a **clean second jail**; poudriere's packages carry the dependencies between the three ports.

## 4. What was verified, and what was not (2026-12-17, jail `otorongo-ci`, FreeBSD 15.1 amd64, `swift6` 6.4.0)

**Built, staged and checked, unprivileged, in the jail** (`tools/ci/build-ports.sh -p -s`; the first run was from an empty
work directory, about 15 minutes for the devel and runtime ports together and 1 minute for foreign; `make stage` of
`x11/otorongo` was repeated once after a product (`defaults`) was added to `tools/stage-install.sh`, which is why the
runtime builds whole packages now):

| Port | `make stage` | `check-plist` | `stage-qa` | `make package` | Package |
|---|---|---|---|---|---|
| `x11/otorongo-foreign` | ok | no issues | clean | ok | 1.1 MB (1.6 MiB installed) |
| `devel/otorongo-devel` | ok | no issues | clean (after turning its `LIB_DEPENDS` into file dependencies) | ok | 8.9 MB (48 MiB installed) |
| `x11/otorongo` | ok (72 files) | no issues | clean (after dropping four redundant `LIB_DEPENDS`) | ok | 10.2 MB (62 MiB installed) |

(`stage-qa` ran without `DEVELOPER=yes`, which only adds the automatic run; the full-log grep for `Warning:` and `Error:` finds none.)

- **The session runs from the port's stage.** `tools/smoke/staged-session.sh` (`OTO_STAGED_PREFIX=`), with the port's
  whole source tree moved aside so that SwiftPM's resource accessor cannot fall back to a `.build` directory, brings up the
  Finder, the menu bar, the Dock and the Finder's desktop from the **stripped** binaries of `${WRKDIR}/stage/usr/local`:
  `staged-session: ok`.
- **The SDK works.** `swiftc` against the staged SDK compiled and linked a program that does `import AppKit` and one that
  expands `@Responder` (the macro plugin loads); the first ran. This was a hand-run check of `SDK.md`'s command line, not a
  script in the tree.
- **No network use by SwiftPM.** The logs have no clone or fetch lines; each package's `.build/workspace-state.json` records
  swift-syntax as a `fileSystem` dependency at `vendor/swift-syntax`, and `.build/checkouts` and `repositories` are empty.
  The jail has network access, so this is evidence, not proof of an offline build; poudriere is the proof.
- **Tests.** `tools/dev test appkit` on Linux (the manifest change): 621 tests pass.

**What needed root, and was therefore not done:** installing anything (`pkg install`, `pkg add`, `service`); a build that
installs missing dependencies (all 16-20 build and library dependencies per port were already in the jail; `make missing`
for the whole tree, including `www/firefox`'s build dependencies, lists about 50 absent ports and is not needed to
stage); registering the packages in a repository. `make package` itself runs unprivileged, but **those `.pkg` files are not
valid for the clean-second-jail test**: `pkg create` could not register the dependencies on the other two ports
(`actual-package-depends: dependency on otorongo>=0.7.0 not registered`; the `otorongo` package lists no dependency on
`otorongo-foreign`, `otorongo-devel` none on `otorongo`) because those were not installed. Poudriere builds the ports in
dependency order and records them.

**Not verified:** an install in any jail, so file ownership, the rc scripts (`otorongo_session`, `otorongo_settings_helper`)
and `etc/pam.d/otorongo` as installed; Firefox reading `lib/firefox/distribution/policies.json` (Firefox is not installed in the
jail; ESR builds use their own directory, `lib/firefox-esr`, and would need a second copy); GIMP; `pkg install otorongo`
pulling `otorongo-foreign`; a poudriere build; the metal run; aarch64; the `www/firefox` option in poudriere. The icon
theme's `icon-theme.cache` is not generated (`gtk-update-icon-cache` is not run). `libdrm`, `libinput` and `libseat` are
not listed as library dependencies of `x11/otorongo` because wlroots brings them.

**Fragilities to know.** The distfile of a local run is a tarball of the working tree, so its checksum changes with every
edit (the script recreates `distinfo` each run). The runtime's build list is whole packages and `tools/stage-install.sh`'s
`put` lines are what the stage needs: a new package there must be added to `OTO_BUILD_STEPS`. `swift build` of all of
`Packages/otorongo-appkit` in release fails (`wc-runloop-probe` uses `@testable import`), which is why the SDK builds the
`AppKit` product only; nothing else is affected.

### Update 2026-12-20: built and installed in an AbyssBSD amd64 guest (D4, D8, D17, D19)

Details, logs and the per-smoke table: [d4/AMD64.md](d4/AMD64.md). In a QEMU/KVM guest of our kernel (FreeBSD 15.2 userland, root,
`tools/ci/build-ports.sh -p -d -i`):

- All four ports (`lang/swift-runtime`, `x11/otorongo-foreign`, `x11/otorongo`, `devel/otorongo-devel`) pass `make stage`,
  `check-plist`, `stage-qa` (no warnings) and `make package`: 11.6 minutes in total. The guest needs swap for the runtime's build
  (our kernel pages nothing out; without a swap file `swift-frontend` is killed).
- The packages are valid: `-i` registers each one, `pkg info -d otorongo` lists `otorongo-foreign` and `swift-runtime`. This
  closes the "not valid for the clean-second-jail test" gap above. `pkg add` of a local file does not fetch dependencies:
  `pkg install` them first.
- Installed on a system with no `.build` directory and no `swift6`: all 21 smokes pass (`OTO_PREFIX=/usr/local`,
  `tools/smoke/run-installed.sh`), plus `vt-session.sh` on a real DRM card, `sdk-client.sh` (with `swift6`) and the Firefox
  policy (read from `lib/firefox/distribution/policies.json`; ESR's second copy is still unproven).
- The rc scripts `otorongo_session` and `otorongo_settings_helper` work. `etc/pam.d/otorongo` is the file consulted, and the
  greeter's real authentication passes as root and **fails for an ordinary user** (`pam_unix` cannot read `master.passwd`):
  needs an owner decision.
- `icon-theme.cache` is made by the `gtk-update-icon-cache` trigger (the port now depends on that package so that it runs after it).
  `libdrm`, `libinput` and `libseat` are not `NEEDED` by any program: no `LIB_DEPENDS`. `libxcb` was added (the WindowServer reads
  `_NET_WM_PID` itself).
