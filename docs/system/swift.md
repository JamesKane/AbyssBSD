# Swift on AbyssBSD

Status: built

Swift userland (the Otorongo desktop and the installer) runs on AbyssBSD on `x86_64` and `aarch64`. This covers
the aarch64 toolchain cross-build, the runtime packages and the test procedure.

## 1. Sources of the toolchain

| Architecture | Toolchain | Runtime package |
|---|---|---|
| `x86_64` | FreeBSD's `lang/swift6` (6.4.0) | `swift-runtime` 6.4.0, from the installed package |
| `aarch64` | Built from Swift 6.4.4 sources with our amd64 toolchain (no third-party binary enters the chain) | `swift-aarch64` and `swift-runtime` 6.4.4 |

There is no official FreeBSD Swift 6.4.4 toolchain or any FreeBSD `aarch64` one. A native self-hosting compiler
on aarch64 is not built.

On `x86_64`, `swift6` installs and runs Foundation, Dispatch, concurrency, Unix sockets, TCP, processes and
kqueue sources. Its `Glibc` module lacks `sysctl`, `sysctlbyname`, `CTL_KERN` and the `CMSG_*` macros; programs
need shims (Otorongo has them).

## 2. Building the aarch64 toolchain

### 2.1 One command

On the build server (FreeBSD 15.2 amd64; `pkg install swift6 cmake ninja python312 git rsync pkgconf`, `doas`,
about 60 GB free, 20 threads):

```sh
sh tools/swift-cross/build-all.sh        # or: build-all.sh 06-llvm   to redo from a step on
```

It writes `~/swift-build/swift-aarch64-freebsd15.2.tar` (about 1.2 GB) and `.sha256`. Each step leaves a stamp
in `~/swift-build/stamps`, so an interrupted run resumes. Steps: `01-sources` (`prepare-sources.sh`),
`02-stdlib`, `03-sdk`, `04-libraries`, `05-packages`, `06-llvm`, `07-configure`, `08-compiler`, `09-driver`,
`10-package`. A from-empty run takes about 70 minutes of compiling.

### 2.2 What makes it repeatable

- `sources.lock` pins every source repository to a commit (Swift 6.4.4 and its companions, LLVM, libxml2, curl,
  swift-syntax for the compiler and for Otorongo). `prepare-sources.sh` refuses a checkout at another commit.
  `swift-toolchain-sqlite` is fetched by tag `1.0.9`, since no branch names its commit; llbuild needs it beside.
- `base.sha256` pins FreeBSD 15.2 arm64 `base.txz` to the release's `MANIFEST` checksum.
- Changes to upstream: `0001-freebsd-cross-arch.patch`, `0002-libdispatch-freebsd-timers.patch`, the llbuild
  manifest edit in `build-driver.sh`, and the `wchar.h` workaround header.
- `smoke-guest.sh TAR`, as root in an aarch64 AbyssBSD guest, unpacks onto a tmpfs at `/opt`, builds and runs a
  hello program and a Foundation, `Codable`, task-group program with `-O`, and prints `smoke test passed`.

### 2.3 Continuous integration

Pushing a tag `swift/<name>` to `~/abyss/repo.git` on the build server runs `tools/swift-cross/ci.sh` through
`tools/ci/post-receive` ([build and test](../dev/build-and-test.md)):

1. `build-all.sh`, resuming from stamps. A change in `sources.lock`, `base.sha256`, the patch, the header or a
   build script drops them; `SWIFT_CI_CLEAN=1` forces that.
2. `smoke-qemu.sh`: boot an aarch64 image (`cargo xtask image --arch aarch64 --root board`, key
   `~/abyss/ci/swift/key`) under QEMU 11, run `smoke-guest.sh`, stop that QEMU by process id.
3. `make-pkg.sh`: package the tar as `swift-aarch64` 6.4.4 (ABI `FreeBSD:15:aarch64`, prefix
   `/usr/local/swift6-aarch64`), and check `pkg add` in the guest.
4. Keep the three latest tar and packages with `.sha256` in `~/abyss/ci/swift/artifacts`. With
   `SWIFT_CI_SMOKE=0` nothing is kept.

Publishing outside the build server (a repository, signing) is not set up: it needs a host and a key.

## 3. Runtime and kit packages

`make-runtime-pkg.sh aarch64|amd64` makes **`swift-runtime`**: the shared libraries a Swift program needs at run
time (`libswiftCore`, `_Concurrency`, `_StringProcessing`, `_RegexParser`, `Synchronization`, `Observation`,
`Glibc`, `SwiftOnoneSupport`, `RegexBuilder`, `Distributed`, `Dispatch`, `libdispatch`, `BlocksRuntime`,
Foundation, FoundationEssentials, FoundationInternationalization and ICU data), with no compiler or SDK. About
85 MB installed, 16 to 18 MB packaged.

- It installs into `/usr/local/lib/swift-runtime` and registers it with `ldconfig`
  (`/usr/local/libdata/ldconfig/swift-runtime`), so no `LD_LIBRARY_PATH` is needed whatever `RUNPATH` a
  program has.
- FoundationNetworking and FoundationXML are not in it (they need libcurl and libxml2).
- Otorongo's `x11/otorongo` and `devel/otorongo-devel` run-depend on it, through the port
  `desktop/otorongo/ports/lang/swift-runtime`, not on `lang/swift6`.

**`otorongo-kits`** (`make-kits-pkg.sh`): the six kit libraries in `/usr/local/lib/otorongo`, depending on
`swift-runtime`. See `desktop/otorongo/docs/dev/packaging.md`. Cross-building them needs `-Xcc -fPIC` (clang does not
make position-independent code for aarch64 FreeBSD by default) and `-Xlinker -L` to the package prefix (a
program linking a kit also names `-lxkbcommon` and the like).

The `otorongo` package for aarch64 comes from `make-otorongo-pkg-aarch64.sh`: the cross-built stage, bundled on
the server with `otorongo-bundle --architecture aarch64`.

## 4. Recipes

`build-all.sh` runs these; they are the reference for changing it.

### 4.1 Standard library and SDK

1. Host compiler: stock `swift6`. `build-script` wants `python3` on `PATH` (link `python3.12` in a private
   `bin/`).
2. `swift/utils/update-checkout --clone --tag swift-6.4.4-RELEASE --skip-history --skip-repository swift-sdk-generator`.
3. Sysroot: `./lib ./usr/lib ./usr/include ./libexec` from FreeBSD 15.2 arm64 `base.txz`.
4. clang 21 and libc++ clash over `wchar.h`: copy `extra-swift-wchar.h` to `llvm-project/llvm/include/wchar.h`,
   `swift/stdlib/public/SwiftShims/swift/shims/wchar.h` and `<build>/lib/swift/wchar.h`. The header must have
   **no include guard**: the copies chain with `include_next`, and a guard makes the second swallow the first's.
5. `0001-freebsd-cross-arch.patch` (in `swift`): lets the FreeBSD SDK list more architectures
   (`SWIFT_SDK_FREEBSD_ARCHITECTURES`); copies the first input for the non-Mach-O "universal library" step;
   links `execinfo` by name; passes triple and sysroot to the external libdispatch build.
6. `0002-libdispatch-freebsd-timers.patch` (in `swift-corelibs-libdispatch`, see §6).
7. `build-stdlib.sh`: `-DSWIFT_SDK_FREEBSD_ARCHITECTURES=x86_64;aarch64`,
   `-DSWIFT_SDK_FREEBSD_ARCH_aarch64_PATH=<sysroot>`. About 15 minutes.
8. `assemble-sdk.sh` makes `sdk-aarch64`. Compile with `swiftc -target aarch64-unknown-freebsd15.2 -sdk
   sdk-aarch64 -resource-dir sdk-aarch64/usr/lib/swift`, using the host 6.4.0 `swiftc` (the new `swiftc`'s
   runpath finds wrong-architecture libraries). The classic install tree holds only the first architecture's
   libraries in the unsuffixed directory; packaging takes the aarch64 ones from the build tree.

### 4.2 Libraries

`build-libraries.sh` (with `env.sh`) builds libxml2, curl (against the sysroot's OpenSSL), the libdispatch Swift
overlay, Foundation (with swift-foundation, ICU, collections), swift-testing and XCTest, and merges them into the
SDK. Macro plug-ins (`libFoundationMacros.so`, `libTestingMacros.so`) run inside the host compiler and are the
host package's; pass `-plugin-path`. swift-testing's entry point from a plain executable is
`Testing.__swiftPMEntryPoint()`. A guest needs every `.so` of `sdk-aarch64/usr/lib/swift/freebsd/aarch64` plus
`libxml2` and `libcurl`. A regex literal needs `-enable-bare-slash-regex`.

### 4.3 The compiler for aarch64

1. `build-llvm.sh`: Swift's LLVM, clang and lld for aarch64 into `tc-aarch64`.
2. `fetch-packages.sh`: also `libuuid` and `sqlite3` for aarch64.
3. `build-swift-compiler.sh`: cmark, then compiler and standard library in one cmake build with the native 6.4.4
   compiler (`BOOTSTRAPPING_MODE=BOOTSTRAPPING`, `SWIFT_NATIVE_SWIFT_TOOLS_PATH`; the 6.4.0 package is
   refused). Run `ninja swift-frontend` with `LD_LIBRARY_PATH` on the native tree's `lib/swift/freebsd/x86_64`.
   A private `res-cross` resource directory with aarch64 libraries goes first in the link search path.
4. `build-driver.sh`: `swift-driver` as a SwiftPM package; llbuild's manifest hard-codes `/usr/local`, patched to
   read `CROSS_PREFIX`.
5. `assemble-toolchain.sh`: `toolchain-aarch64.tar` (`bin/`, `sdk/`). In the guest:
   `export PATH=/opt/toolchain-aarch64/bin:$PATH LD_LIBRARY_PATH=/opt/toolchain-aarch64/sdk/usr/lib/swift/freebsd`,
   then `swiftc -sdk /opt/toolchain-aarch64/sdk file.swift`.

Traps: `swift-autolink-extract` and `swift-symbolgraph-extract` are symlinks to `swift-frontend`, not the
driver; the driver warns "Unable to locate libSwiftScan" and uses the frontend scanner; it has no rpath.

### 4.4 A SwiftPM package

`build-package.sh PACKAGE_DIR SCRATCH --build-tests` uses SwiftPM's native build system with `--triple`,
`--sdk`, the SDK's resource directory, host macro plug-ins and `--sysroot` for compiler and linker (without the
linker flag the link takes the host's `crt1.o`). The default build system refuses an SDK directory, and fails to
find swift-syntax while building host macros; a Swift SDK bundle (`make-swift-sdk.sh`) is used for the
Otorongo packages, whose libraries come from FreeBSD's aarch64 packages (`fetch-packages.sh`). Run test
bundles with `LD_LIBRARY_PATH`; the runner takes `--testing-library xctest` (default) or `swift-testing`, so run
both.

## 5. Running Otorongo's tests on aarch64

`stage-tests.sh` collects binaries and libraries; `run-tests-guest.sh` runs them. All 13 packages cross-build.
The suites pass on an Orange Pi 6 Plus under FreeBSD; under emulated QEMU, tests with time budgets and frame
waits fail. The setup a test machine needs:

- sources at their build-time path (fixtures are found through `#filePath`);
- `.build/debug` links for helper programs;
- `FONTCONFIG_FILE` and `XKB_CONFIG_ROOT`;
- an absolute path to the test binary;
- a tmpfs for the binaries if the root is small;
- `LD_LIBRARY_PATH`;
- the build-time scratch path (`~/swift-build/otopk/nn-integration/<triple>/debug`) linked to the staged test
  directory, or a launched app dies looking for its resource bundle. `OTO_IT_STDERR=<file>` collects helpers'
  standard error.

FreeBSD's `timeout(1)` waits for every descendant, so a dead test run leaves daemons and `timeout` never
returns. Stop helpers by process id.

## 6. Known traps

| Trap | Detail |
|---|---|
| libdispatch spins on FreeBSD | It arms timers as `EVFILT_TIMER` with `NOTE_ABSTIME` on the timer's own clock; FreeBSD reads an absolute deadline as wall-clock time, so an uptime or monotonic deadline fires at once and a core spins. The patch keeps `NOTE_ABSTIME` for wall-clock timers only. `lang/swift6` has the bug too, so amd64's `swift-runtime` and the installer's bundles carry a patched library from `build-dispatch-amd64.sh` |
| `Process.terminationStatus` | Traps if the process has not been awaited |
| swift-corelibs-foundation | Describing a failed expectation on a value holding a run-loop source crashes in `CFRelease` |
| Pseudo-terminal spawn | A revoke by the exiting session leader flushes unread output, even if the parent still holds the slave (stock FreeBSD too). The child must wait until the parent has closed the slave before it runs |
| wlroots tests | Suites that bring up wlroots must run serialized; in parallel its global buffer-interface list is corrupted |

## 7. Not built

- `libSwiftScan`, SwiftPM and llbuild in an aarch64 guest (`swift build` there), sourcekit, macros in the guest,
  and a run of the compiler's own tests.
- Otorongo's ports build for aarch64.
- FoundationNetworking and FoundationXML in the runtime package.
- The four sample applications have not been launched on aarch64.
