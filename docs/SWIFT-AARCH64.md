# Swift for aarch64: cross-building from our amd64 toolchain (D2a)

Ruling (2026-12-19): the aarch64 Swift toolchain is built from the Swift 6.4.4 sources with our own
amd64 `swift6` as the host compiler. No third-party binary toolchain enters the chain. Native
self-hosting (the compiler running on aarch64) follows later.

## Status

| Milestone | State |
|---|---|
| M1: aarch64 runtime SDK (stdlib, concurrency, regex, observation, synchronization, dispatch) | **Done 2026-12-19.** A cross-compiled program (actors, task group, regex literal, `Synchronization`) runs on aarch64 AbyssBSD under QEMU |
| M2: Foundation (with FoundationEssentials, Internationalization, Networking, XML, ICU), Dispatch overlay, XCTest, swift-testing for aarch64 | **Done 2026-12-19.** On aarch64 AbyssBSD in QEMU an XCTest run (JSON with ISO dates, German date formatting through ICU, XML parsing, file I/O: 4 cases) and a swift-testing run (3 tests, one parameterised) pass |
| M3: the compiler itself for aarch64 (needs a `freebsd-aarch64` host patch in `build-script-impl`), run in the guest | Open |
| M4: Otorongo packages built and tested in an aarch64 guest | **Built: all 12 packages (2026-12-19). Tests: 8 pass completely; 4 have failures that look like emulation timing (below)** |
| M5: repeatable CI recipe and package | Open |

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
| shell | none | 295 of 296 pass; a helper thread must answer within 0.5 s |
| integration | none | 54 pass |
| devtools | none | 60 pass |
| windowserver | none | 20 to 37 of 271 fail, a different set each run (Wayland round trips and menu animation frames); once a failed animation test was followed by an index-out-of-range trap |

The failures that remain fail the same way in isolation (ipc, appkit, shell) or vary from run to run
(windowserver), and each one is a time budget or a frame-timing wait. That fits emulated CPUs, but it is **not
verified**: confirming needs an aarch64 guest with hardware acceleration (the Orange Pi 6 Plus, which is lent out:
ask first) or an aarch64 host. The test environment needed seven things the packages do not set up by themselves:
sources at their build-time path (tests find fixtures through `#filePath`), `.build/debug` links for the test
helper programs, fontconfig's configuration (`FONTCONFIG_FILE`), xkeyboard-config's data (`XKB_CONFIG_ROOT`),
an absolute path to the test binary (one test refuses a relative `argv[0]`), a `tmpfs` for the binaries (the board
image's root has 512 MiB spare), and `LD_LIBRARY_PATH`.
`stage-tests.sh` collects the binaries and libraries; `run-tests-guest.sh` runs them.

## Open points

- The sysroot's `base.txz` checksum was not compared to a published file; pin it when the CI recipe is written.
- The classic install tree holds only the first architecture's libraries in the unsuffixed directory; a packaging
  step must take the aarch64 ones from the build tree (see `assemble-sdk.sh`).
- `otorongo-samples` is not built yet (it depends on `samples/otorongo-actions`).
- The deprecated native build system is used because swift-build could not find swift-syntax's modules while building the
  host macros (`no such module SwiftCompilerPlugin`); that deserves a SwiftPM bug report.
- 6.4.4 has no official FreeBSD toolchain; the port is 6.4.3. We build 6.4.4 sources with a 6.4.0 host compiler.
