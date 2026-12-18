# Spike G: static or shared Swift runtime for the packages (Phase 7 S1)

- Date: 2026-12-17; host: the CI jail (FreeBSD 15.1 amd64, `swift6` 6.4, release builds of the Dock from `otorongo-shell`)
- Question: can `pkg install otorongo` avoid the ~1.4 GB `swift6` toolchain (`/usr/local/swift6` is 1.4 GB on disk)?

## Result

**Static linking works, but is too big.** `swift build -c release --static-swift-stdlib` alone fails to link
(`swift_ucal_open`, then `_FoundationCollections`, `kCFBooleanFalse`, `backtrace`): the toolchain's
`static-stdlib-args.lnk` does not name Foundation's static libraries. It links with

```
-Xlinker -L/usr/local/swift6/usr/local/lib/swift_static/freebsd
-Xlinker --start-group -lFoundation -lCoreFoundation -lFoundationEssentials -lFoundationInternationalization
  -l_FoundationICU -l_FoundationCollections -l_FoundationCShims -lBlocksRuntime -Xlinker --end-group
-Xlinker -lexecinfo
```

and `ldd` then lists only system and ports libraries (xkbcommon, wayland-client, cairo, jpeg, freetype, harfbuzz,
fontconfig, epoll-shim, ffi, libc++...). **The Dock is 93 MB**, so about 25 programs would be over 2 GB.

**A shared runtime is much smaller.** The same Dock, dynamic, is **21 MB** (the kits are linked into each program as
objects). It needs these Swift runtime libraries, in total about 85 MB, once: `libswiftCore` (10 MB),
`libswift_Concurrency`, `libswift_StringProcessing`, `libswift_RegexParser`, `libswiftSynchronization`,
`libswiftObservation`, `libswiftGlibc`, `libBlocksRuntime`, `libdispatch`, `libFoundation` (10 MB),
`libFoundationEssentials` (11 MB), `libFoundationInternationalization` (4 MB) and `lib_FoundationICU` (40 MB).

## Decision (recommended; Phase 7 S1)

1. **Ship a small `otorongo-swift-runtime` port** that installs exactly that set of shared libraries from the toolchain
   build into `PREFIX/lib/otorongo/` (Apache-2.0 with the runtime-library exception; the licence goes in the plist).
   Every Otorongo executable gets `-rpath` to it (`$ORIGIN/../lib/otorongo`), so nothing depends on `swift6`.
2. **Build the kits as shared libraries** (`type: .dynamic` products for CoreGraphics, text, Appearance, AppKit,
   WaylandClient...) so the ~25 programs share them instead of each carrying a 15 MB copy (about 0.5 GB unpacked
   otherwise). This is also what [ADR-0007](../adr/0007-multiple-packages.md) and library evolution are for. A first cut
   may keep static kits and accept the size.
3. If the runtime port is not ready, the first packages declare a run dependency on `swift6`: larger, but it works.

## Not done

Whether SwiftPM's dynamic kit products work across the packages on FreeBSD (module maps, `.swiftinterface`
consumption by other packages is already proven by `tools/check-library-evolution.sh`); the size of the dynamic kits;
the same measurements on aarch64 (no toolchain package exists). Linux was not measured (not the target).
