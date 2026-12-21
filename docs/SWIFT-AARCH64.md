# Swift for aarch64: cross-building from our amd64 toolchain (D2a)

Ruling (2026-12-19): the aarch64 Swift toolchain is built from the Swift 6.4.4 sources with our own
amd64 `swift6` as the host compiler. No third-party binary toolchain enters the chain. Native
self-hosting (the compiler running on aarch64) follows later.

## Status

| Milestone | State |
|---|---|
| M1: aarch64 runtime SDK (stdlib, concurrency, regex, observation, synchronization, dispatch) | **Done 2026-12-19.** A cross-compiled program (actors, task group, regex literal, `Synchronization`) runs on aarch64 AbyssBSD under QEMU |
| M2: Foundation (with FoundationEssentials, Internationalization, Networking, XML, ICU), Dispatch overlay, XCTest, swift-testing for aarch64 | **Done 2026-12-19.** On aarch64 AbyssBSD in QEMU an XCTest run (JSON with ISO dates, German date formatting through ICU, XML parsing, file I/O: 4 cases) and a swift-testing run (3 tests, one parameterised) pass |
| M3: the compiler itself for aarch64, run in the guest | **Done 2026-12-19.** `swiftc` 6.4.4 (cross-built `swift-frontend`, `swift-driver`, clang 21, lld) runs on aarch64 AbyssBSD in QEMU and compiles and runs a hello program (1 s), and a Foundation, `Codable`, task-group program with `-O` (14 s under emulation) |
| M4: Otorongo packages built and tested in an aarch64 guest | **Built: all 13 packages (2026-12-19; the 13th, `otorongo-samples`, was built and run with the toolchain from the from-empty build). Tests on the Orange Pi 6 Plus (stock FreeBSD 16.0-CURRENT, 2026-12-19): all pass except two tests of `integration`'s `WorkspaceTests` (below)** |
| M5: repeatable CI recipe and package | **Done 2026-12-19.** `build-all.sh` ran from an empty `~/swift-build` to a toolchain tar that passes the guest smoke test (below) |

## Repeatable build (M5)

One command on the build server (FreeBSD 15.2 amd64 with `pkg install swift6 cmake ninja python312 git rsync pkgconf`,
`doas`, about 60 GB free, 20 threads):

```sh
sh tools/swift-cross/build-all.sh        # or: build-all.sh 06-llvm   to redo from a step on
```

It writes `~/swift-build/swift-aarch64-freebsd15.2.tar` (about 1.2 GB) and its `.sha256`. Each step leaves a stamp in
`~/swift-build/stamps`, so an interrupted run resumes. The steps are the recipes below, in order:
`01-sources` (`prepare-sources.sh`), `02-stdlib`, `03-sdk`, `04-libraries`, `05-packages`, `06-llvm`, `07-configure`,
`08-compiler`, `09-driver`, `10-package`.

What makes it repeatable:

- `sources.lock` pins every source repository to a commit (Swift 6.4.4 and the 2026-12-04 snapshot of its companions,
  LLVM from `swift-6.4.x-DEVELOPMENT-SNAPSHOT-2026-11-30-a`, libxml2 2.11.5, curl 8.9.1, swift-syntax twice: the compiler's
  and Otorongo's 604.0.0). `prepare-sources.sh` fetches exactly those commits and refuses a checkout at another one.
  Checked from an empty directory on 2026-12-19: all repositories fetch, our patch applies, 2.3 GB.
- `base.sha256` pins FreeBSD 15.2-RELEASE arm64 `base.txz` to the SHA-256 in the release's own `MANIFEST`
  (`3728bedd…22c5`); the sysroot built from the download is byte-identical to the one used so far.
- Our changes to upstream are `0001-freebsd-cross-arch.patch`, `0002-libdispatch-freebsd-timers.patch`, the llbuild
  manifest edit in `build-driver.sh`, and the `wchar.h` workaround header.
- `smoke-guest.sh TAR`, run as root in an aarch64 AbyssBSD guest, mounts a tmpfs on `/opt`, unpacks the tar, compiles and
  runs a hello program and a Foundation, `Codable`, task-group program built with `-O`, and prints `smoke test passed`.
  Passed 2026-12-19, also on the tar from the from-empty run.

A complete run from an empty `~/swift-build` was done 2026-12-19 (the old tree set aside): it needed three fixes that
the earlier hand-built tree had hidden (the `wchar.h` workaround in the build tree's resource directory, the
`swift-toolchain-sqlite` checkout that llbuild wants beside it, fetched by its tag `1.0.9` because no branch names that
commit), then built through all ten steps in one run of about 70 minutes of compiling after the fixes (the first
failing run had already built the standard library). The resulting tar, SHA-256 `71e7622f…c6ae`, passed
`smoke-guest.sh` in an aarch64 AbyssBSD guest.

`build-all.sh` is called by the CI job below; signing or publishing the tar anywhere is not done.

## Continuous integration

On the build server, pushing a tag `swift/<name>` to `~/abyss/repo.git` runs `tools/swift-cross/ci.sh` through the existing
`tools/ci/post-receive` hook (the same one that runs `exit/*` tags; same lock, same log directory, log ends in `PASS` or
`FAIL`; docs/BUILD-AND-TEST.md §5):

1. `build-all.sh`, resuming from its step stamps. `ci.sh` first hashes the inputs (`sources.lock`, `base.sha256`, the
   patch, the workaround header and every build script) and, if they differ from the last run's, drops the stamps so the
   whole toolchain is rebuilt. `SWIFT_CI_CLEAN=1` forces that.
2. `smoke-qemu.sh`: `cargo xtask image --arch aarch64 --root board` with a CI-only ssh key (`~/abyss/ci/swift/key`),
   boots it under QEMU 11 (user-mode network, a forwarded port), copies the tar in, runs `smoke-guest.sh`, and stops that
   QEMU by the process id of this run's own disk copy. It exits 0 only if the guest printed `smoke test passed`.
3. `make-pkg.sh` packs the tar as a pkg(8) package, `swift-aarch64` 6.4.4 (ABI `FreeBSD:15:aarch64`, prefix
   `/usr/local/swift6-aarch64`, 264 MB), and the guest smoke test also runs `pkg add` on it (onto a tmpfs) and compiles
   and runs a program with the installed toolchain (`package smoke test passed`).
4. Keeps the tar as `~/abyss/ci/swift/artifacts/swift-aarch64-freebsd15.2-<commit>.tar` with its `.sha256` and the `.pkg` (`swift-aarch64-6.4.4-<commit>.pkg`), each with a `.sha256` (the three latest of each).
   Skipping step 2 (`SWIFT_CI_SMOKE=0`) builds without keeping.

Checked 2026-12-19 on the build server: `ci.sh` end to end against the from-empty tar (stamps resumed, guest smoke test
passed, artifact kept), `smoke-qemu.sh` seven times in a row, and the hook with stand-in jobs for both tag kinds. A
smoke test that compared JSON text failed one run in four (Swift's `JSONEncoder` orders keys differently in each process);
it sorts them now. Not run: a tag push through the real hook (that needs the commit in the server's repository, which the
owner pushes), and a from-nothing run through `ci.sh` (`build-all.sh` itself ran from empty, above).

## The runtime package (D8a)

`make-runtime-pkg.sh aarch64|amd64` makes `swift-runtime`, the answer to Q4: only the shared libraries a Swift program
needs at run time (`libswiftCore`, `_Concurrency`, `_StringProcessing`, `_RegexParser`, `Synchronization`, `Observation`,
`Glibc`, `SwiftOnoneSupport`, `RegexBuilder`, `Distributed`, `Dispatch`, `libdispatch`, `BlocksRuntime`, Foundation,
FoundationEssentials, FoundationInternationalization and the ICU data), no compiler and no SDK. About 85 MB installed and
16 to 18 MB as a package. It installs into `/usr/local/lib/swift-runtime` and registers the directory with `ldconfig`
(`/usr/local/libdata/ldconfig/swift-runtime` and a post-install step), so the loader finds the libraries whatever `RUNPATH`
the toolchain wrote into a program; nothing needs `LD_LIBRARY_PATH` or the toolchain. The aarch64 package (6.4.4, ABI
`FreeBSD:15:aarch64`) comes from our own tar; the amd64 one (6.4.0, `FreeBSD:15:amd64`) from the installed stock `lang/swift6`.
FoundationNetworking and FoundationXML are not in it (they need libcurl and libxml2); a program that links them needs
those and a later package.

Checked 2026-12-19: in the aarch64 QEMU guest `smoke-guest.sh` installs the toolchain package, builds a program, **unmounts
the toolchain**, installs only `swift-runtime` and runs the program (`ldd` resolves every library to
`/usr/local/lib/swift-runtime`; no `not found`); after `pkg delete swift-runtime` the program no longer starts, so the pass
is not an accident (`runtime package smoke test passed`). On amd64, a program built by `lang/swift6` ran inside a chroot
holding only the base libraries it names and the runtime package (installed with `pkg -r`, hints made with `ldconfig`),
and failed with "Shared object libFoundation.so not found" once that library was removed. `ci.sh` builds both packages,
runs the guest test with the aarch64 one and keeps all of them with their `.sha256` (three latest of each kind). The
Otorongo overlay's `x11/otorongo` now run-depends on `swift-runtime` (`lang/swift-runtime`, a port in
`desktop/otorongo/ports/lang/swift-runtime` that copies the libraries from the toolchain), not on `lang/swift6`;
`devel/otorongo-devel` run-depends on `swift-runtime` too: the compiler a client uses is the client's choice. The port was
staged, checked (`check-plist`, `stage-qa`) and packaged with `make package` against a ports checkout on the build server (not
in a poudriere jail), and a program ran against its stripped libraries. Otorongo's own kits (CoreGraphics, the text kits, Appearance, AppKit and the platform and IPC libraries) are shared
libraries too, installed once in `/usr/local/lib/otorongo` (desktop/otorongo/docs/PORTS.md). On aarch64 they are the `otorongo-kits` package
(`make-kits-pkg.sh`: the six libraries from a cross-built release build of the shell package, ABI `FreeBSD:15:aarch64`,
4 MB, depends on `swift-runtime`, registered with `ldconfig`). Cross-building them needed two changes in
`build-package.sh`: `-Xcc -fPIC` (clang does not make position-independent code for aarch64 FreeBSD by default, and a shared
library needs it) and `-Xlinker -L` to the package prefix (a program linking a kit also names `-lxkbcommon` and the like).
Checked 2026-12-19: in the aarch64 guest `kits-guest.sh` installs only `swift-runtime` and `otorongo-kits` (no toolchain),
runs `oto-dockshot` (the Dock drawn through AppKit, CoreGraphics, the text kits and Appearance into a PNG) with `ldd` showing
the kits from `/usr/local/lib/otorongo` and Swift from `/usr/local/lib/swift-runtime`, and the PNG is written; after
`pkg delete otorongo-kits` the program no longer starts (`kits package smoke test passed`). `ci.sh` runs the cross-build, the
package and this test and keeps `otorongo-kits-aarch64-0.7.0-<commit>.pkg`. Not done: the desktop's own ports build for
aarch64 (a native SwiftPM build in the guest or on the board), FoundationNetworking and FoundationXML.

Publishing the tar and the package outside the build server (a package repository with `pkg repo`, a release page, signing) is not done: it needs a place to host them and a signing key, which are the owner's to choose.

## Recipe (M1), on the build server (FreeBSD 15.2 amd64)

1. `pkg install swift6 cmake ninja python312 rsync` (stock quarterly `swift6` 6.4.0 is the host compiler).
   `build-script` wants `python3` on `PATH`: link `python3.12` as `python3` in a private `bin/`.
2. `swift/utils/update-checkout --clone --tag swift-6.4.4-RELEASE --skip-history --skip-repository swift-sdk-generator`.
3. aarch64 sysroot: `./lib ./usr/lib ./usr/include ./libexec` from the official FreeBSD 15.2-RELEASE arm64 `base.txz`.
4. Work around the clang 21 and libc++ `wchar.h` module clash (also done by the FreeBSD port): copy
   `extra-swift-wchar.h` to `llvm-project/llvm/include/wchar.h`, `swift/stdlib/public/SwiftShims/swift/shims/wchar.h`,
   and `<build>/lib/swift/wchar.h`.
5. Apply `0001-freebsd-cross-arch.patch` to the `swift` checkout. It does four things:
   - `SWIFT_SDK_FREEBSD_ARCHITECTURES` lets the FreeBSD SDK list more architectures than the host's;
   - the non-Mach-O "universal library" step copies the first input instead of failing with several;
   - `execinfo` is linked by name, so each architecture finds it in its own sysroot (`find_library` found the host's);
   - the external libdispatch build gets the target triple and sysroot for a cross-built architecture.

   Apply `0002-libdispatch-freebsd-timers.patch` to the `swift-corelibs-libdispatch` checkout. libdispatch arms every
   timer as a one-shot `EVFILT_TIMER` with `NOTE_ABSTIME`, the deadline counted on the timer's own clock. FreeBSD reads
   an absolute deadline as wall-clock time (`kern_event.c`, `timer2sbintime` less the boot time), so a deadline on the
   uptime or monotonic clock, a few thousand seconds, is long past: the timer fires at once, libdispatch finds it not
   yet due and arms it again, and the process spins a whole core for as long as any such timer is pending. The patch
   keeps `NOTE_ABSTIME` for wall-clock timers only and gives the others as a delay. Found on the Orange Pi 2026-12-20
   (SystemUIServer and System Profiler at 78 % CPU each); FreeBSD's own `swift6` package (amd64) has the same bug: a
   pending five-second `asyncAfter` costs it 2.2 s of CPU in 3 s. amd64's `swift-runtime` package and the installer's
   bundles therefore carry a patched libdispatch from `build-dispatch-amd64.sh` in place of the package's (2026-12-21:
   the idle installer used half a core on the X870E).
6. `build-stdlib.sh` runs `build-script` with the host tools and `-DSWIFT_SDK_FREEBSD_ARCHITECTURES=x86_64;aarch64`,
   `-DSWIFT_SDK_FREEBSD_ARCH_aarch64_PATH=<sysroot>`. About 15 minutes on 20 threads.
7. `assemble-sdk.sh` makes `sdk-aarch64` (sysroot plus the built libraries and modules). Compile with
   `swiftc -target aarch64-unknown-freebsd15.2 -sdk sdk-aarch64 -resource-dir sdk-aarch64/usr/lib/swift`,
   driven by the host 6.4.0 `swiftc` (the new `swiftc`'s runpath finds an unsuffixed library of the wrong
   architecture; the installed `.so` files under `lib/swift/freebsd/` are those of the first input, not aarch64).
8. Ship `sdk-aarch64/usr/lib/swift/freebsd/aarch64/*.so` to the guest (we used `/opt/swift-aarch64/lib` with an rpath).

A regex literal needs `-enable-bare-slash-regex`. The standalone `swift/Runtimes/{Core,Overlay,Supplemental}` CMake
route also works for the runtime (`Resync.cmake` first; `swiftc`'s implicit host `-L` needs a private `-resource-dir`),
but the classic `build-script` route gives the complete set in one run.

## Recipe (M2)

`build-libraries.sh` (with `env.sh`) builds, in order, libxml2, curl (against the sysroot's OpenSSL), the libdispatch
Swift overlay, Foundation (swift-corelibs-foundation with swift-foundation, its ICU and collections checkouts),
swift-testing, and XCTest, all with the host 6.4.0 `swiftc` against `sdk-aarch64`, then merges them into the SDK.
The macro plug-ins (`libFoundationMacros.so`, `libTestingMacros.so`) are the host package's: they run inside the
host compiler, so they are not cross-built. Compile test programs with `-plugin-path` set to that directory.
swift-testing's entry point from a plain executable is `Testing.__swiftPMEntryPoint()`. Ship every `.so` of
`sdk-aarch64/usr/lib/swift/freebsd/aarch64` plus `libxml2` and `libcurl`; the guest's base supplies OpenSSL and zlib.

## Recipe (M3: the compiler for aarch64), on the build server

Everything is cross-built from the amd64 toolchain; scripts in `tools/swift-cross/`, run in this order after M1 and M2:

1. `build-llvm.sh`: Swift's LLVM, clang and lld for aarch64 (with the host's tablegen tools), installed into `tc-aarch64`.
2. `fetch-packages.sh`: now also fetches `libuuid` and `sqlite3` for aarch64 (the compiler and llbuild link them).
3. `build-swift-compiler.sh`: cmark, then the compiler with the standard library in one cmake build whose
   Swift compiler is the native 6.4.4 one (`BOOTSTRAPPING_MODE=BOOTSTRAPPING` with `SWIFT_NATIVE_SWIFT_TOOLS_PATH`; the
   native 6.4.0 package compiler is refused: "differs from the Swift compiler in SWIFT_NATIVE_SWIFT_TOOLS_PATH"). Run
   `ninja swift-frontend` with `LD_LIBRARY_PATH` set to the native tree's `lib/swift/freebsd/x86_64`. The script builds a
   private resource directory `res-cross` (aarch64 libraries in the place of the unsuffixed x86_64 ones) and puts it
   first in the link search path, because the compiler's own cmake adds the native tree's directory first.
4. `build-driver.sh`: `swift-driver` as a SwiftPM package for aarch64; llbuild's manifest hard-codes the host's
   `/usr/local` for FreeBSD, so it is patched to read `CROSS_PREFIX`.
5. `assemble-toolchain.sh`: `toolchain-aarch64.tar` (1.2 GB: `bin/`, `sdk/`). Extract at `/opt` (a tmpfs) in the guest;
   `export PATH=/opt/toolchain-aarch64/bin:$PATH LD_LIBRARY_PATH=/opt/toolchain-aarch64/sdk/usr/lib/swift/freebsd`, then
   `swiftc -sdk /opt/toolchain-aarch64/sdk file.swift`.

Traps: the wchar.h workaround header must have **no include guard** (copies in the LLVM include directory, the Swift
shims, each resource directory and the SDK chain with `include_next`; a guard makes the second copy swallow the first
one's `include_next`); `swift-autolink-extract` and `swift-symbolgraph-extract` are symlinks to `swift-frontend`, not to
the driver; the driver warns "Unable to locate libSwiftScan" and falls back to the frontend scanner (the scan library is not
built yet); the driver has no rpath, hence `LD_LIBRARY_PATH`.

## Recipe (a package)

`build-package.sh PACKAGE_DIR SCRATCH --build-tests` runs SwiftPM's native build system with `--triple`, `--sdk`,
the SDK's resource directory, the host macro plug-ins and `--sysroot` for both compiler and linker (without the
linker flag the link takes the host's `crt1.o`). SwiftPM's default build system refuses an SDK directory
("unable to resolve run destination SDK"); registering a Swift SDK bundle would avoid the deprecated native one.
Run the test bundle in the guest with `LD_LIBRARY_PATH=/opt/swift-aarch64/lib`; the runner takes `--testing-library
xctest` (default) or `swift-testing`, so run both.

## Otorongo on aarch64 (M4), 2026-12-19

All twelve packages cross-build (`build-package.sh`, SwiftPM's native build system with a Swift SDK bundle from
`make-swift-sdk.sh`; the AppKit macros are built for the host with swift-syntax 604.0.0). Their libraries come from
FreeBSD's own aarch64 packages (`fetch-packages.sh`: wayland, xkbcommon, pixman, jpeg, cairo, harfbuzz, freetype,
fontconfig, wlroots and their dependencies; 78 shared libraries in the closure). Test run in an aarch64 AbyssBSD
guest under QEMU **without hardware acceleration** (an x86_64 host runs the aarch64 guest by emulation, 4 CPUs):

| Package | XCTest | swift-testing |
|---|---|---|
| platform | 25 pass | 44 pass |
| ipc | 42 pass | 79 of 81 pass; two have time budgets: 1.4 s against 0.5 s, and a reply wait |
| coregraphics | none | 56 pass |
| text | 12 pass | 81 pass |
| appearance | none | 54 pass |
| services | none | 278 pass |
| appkit | none | 621 of 623 pass; a 900 ms layout budget and a 20 ms run-loop timer check |
| apps | none | 222 pass |
| samples | none (all swift-testing) | 20 tests in 4 suites pass |
| shell | none | 295 of 296 pass; a helper thread must answer within 0.5 s |
| integration | none | 54 pass |
| devtools | none | 60 pass |
| windowserver | none | 20 to 37 of 271 fail, a different set each run (Wayland round trips and menu animation frames); once a failed animation test was followed by an index-out-of-range trap |

The failures that remain fail the same way in isolation (ipc, appkit, shell) or vary from run to run
(windowserver), and each one is a time budget or a frame-timing wait. That fitted emulated CPUs; it was
confirmed on the Orange Pi (next section). The test environment needed seven things the packages do not set up by themselves:
sources at their build-time path (tests find fixtures through `#filePath`), `.build/debug` links for the test
helper programs, fontconfig's configuration (`FONTCONFIG_FILE`), xkeyboard-config's data (`XKB_CONFIG_ROOT`),
an absolute path to the test binary (one test refuses a relative `argv[0]`), a `tmpfs` for the binaries (the board
image's root has 512 MiB spare), and `LD_LIBRARY_PATH`.
`stage-tests.sh` collects the binaries and libraries; `run-tests-guest.sh` runs them.

### The same tests on the Orange Pi 6 Plus, 2026-12-19

The same cross-built binaries ran natively on the board under its stock FreeBSD 16.0-CURRENT (12 CPUs, 32 GB; the
user allowed installing software on it, not overwriting its partitions; everything is under `~/otoboard` and
`~/swift-build/otopk-src` in the user's home). Results, first run: platform, ipc, coregraphics, text, appearance,
services, apps, devtools, windowserver (271, against 20 to 37 failing under emulation) and samples pass completely, so
the QEMU failures of ipc and windowserver were emulation. Four packages still failed, and they were **debug-build time
budgets that are too short even on real hardware** (the tests' own bounds, not the code under test), plus one crash in
swift-corelibs-foundation:

- shell: a helper thread had 0.5 s to draw and answer (now 10 s); appkit: a 20 ms run-loop wait for a timer to go
  (now waits up to 5 s for it);
- integration: `line`, `said` and `watcherLine` waited 0.6 to 0.9 s for a window's first frame (now 10 s; the waits
  return as soon as the condition holds, so passing runs are as fast as before), `Process.awaitExit` gave up after one
  second and then hit Foundation's `terminationStatus` trap (now 30 s), and the menu bar and workspace tests had waits
  of 0.3 to 0.8 s (now 10 s);
- swift-corelibs-foundation: when a swift-testing expectation fails on a value that holds a run-loop source, describing
  it crashes in `CFRelease` (`__CFRunLoopSourceCopyDescription`), which kills the test process and hides the failure.
  Not ours; worth a bug report upstream.

After those changes every suite passes on the board when run on its own (shell 296, appkit 623, integration: drag 8,
layer 8, live app 2, live menu bar 9, notification 1, pasteboard 5, samples 4, window 15, workspace 2).

`WorkspaceTests.lsdStartsAnApplicationWithAFileAndAnotherIsDeliveredToIt` first failed because of the board's test
setup, not the product: the application `lsd` launches (a copy of `IntegrationApp` as `Other.app/Run`) died at start
with "could not load resource bundle ... otorongo-appearance_Appearance.resources", which SwiftPM's accessor looks for
next to the executable and then at the build-time scratch path (`~/swift-build/otopk/nn-integration/<triple>/debug`).
That path has to exist on the machine that runs the tests: link it to the staged test directory. (`OTO_IT_STDERR=<file>`
now sends every helper process's standard error there instead of to `/dev/null`; that is how this was found.)

Whole-package runs were not stable at first: with a package's suites running in parallel on 12 cores, `integration`
(54 tests) and `windowserver` (271) each failed about half the runs, with four issues, a different set each time. Two
causes, both in the tests:

- `integration`: nine suites each start their own window server and applications, and their frame and focus waits
  missed their bounds when all ran at once. The suites now sit in one serialized `Sessions` suite (as the wlroots suites
  of `windowserver` sit in `Wlroots`): 4 of 4 whole runs pass, in 85 s instead of 30 s.
- `windowserver`: the harness serves frames at 1 kHz, and `spin` gave up after 120 frames, that is 120 ms, so a layer-shell
  popup or a keyboard-focus change that needs a few more milliseconds was missed on a fast core (`LayerPopupTests` failed
  by itself about half the runs). The default is now 1200 frames, and the real-time `ConductorTests` joined `Wlroots`:
  4 of 4 whole runs pass (271 tests, 28 s), and `LayerPopupTests` 6 of 6 alone.

The board also showed that FreeBSD's `timeout(1)` waits for every descendant: a test run that dies leaves its helper
daemons (`lsd`, `notifyd`, the sample apps), and `timeout` then never returns. `run-tests-guest.sh` is fine in the
guest; on a board, stop the helpers by process id.

## Open points

- M3 leaves out: `libSwiftScan`, SwiftPM and llbuild in the guest (so `swift build` there), the sourcekit pieces, macros in the guest
  (the macro plug-in host libraries are in `sdk/usr/lib/swift/host` but untested), and a run of the compiler's own tests.

- The sysroot's `base.txz` checksum was not compared to a published file; pin it when the CI recipe is written.
- The classic install tree holds only the first architecture's libraries in the unsuffixed directory; a packaging
  step must take the aarch64 ones from the build tree (see `assemble-sdk.sh`).
- `otorongo-samples` builds and its tests pass; the four sample apps themselves (CurrencyConverter, Tally, Scribble, TextTools) were not launched on aarch64 (needs a window server session in the guest). Off macOS the package does not use `samples/otorongo-actions`.
- The deprecated native build system is used because swift-build could not find swift-syntax's modules while building the
  host macros (`no such module SwiftCompilerPlugin`); that deserves a SwiftPM bug report.
- 6.4.4 has no official FreeBSD toolchain; the port is 6.4.3. We build 6.4.4 sources with a 6.4.0 host compiler.
