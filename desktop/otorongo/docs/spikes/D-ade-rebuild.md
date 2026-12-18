# Spike (d): rebuild ADE's Swift tree on FreeBSD

- Date: 2026-11-27
- Question: does ADE's Swift desktop (`https://github.com/JamesKane/AbyssBSD`, commit
  `e329b0c2^`, 86 k lines, 119 targets) still build and pass its tests on
  FreeBSD with today's toolchain, on amd64 and aarch64? This is what
  [SALVAGE.md](../SALVAGE.md) rests on.
- Input: `git archive 'e329b0c2^' desktop`, unmodified.

## amd64: FreeBSD 15.1-RELEASE, Swift 6.4.0 (jail on `abyss-build`)

Packages: `swift6-6.4.0 wlroots020-0.20.2_1 cairo harfbuzz fontconfig
freetype2 libxkbcommon wayland wayland-protocols libepoll-shim pixman pkgconf`.

**Build.** `swift build` (default build system, which is now Swift Build)
completed all 1,279 steps in **19.9 s wall** (20 threads), with **no source
changes and no errors**. The only warnings are new 6.4 diagnostics, such as
a redundant `Sendable` conformance in `SystemPreferences.swift:199`.

**Tests.** `swift test` ran **957** tests in 48.8 s: **937 passed, 16 skipped,
4 failed**.

| Failure | Cause | Verdict |
|---|---|---|
| `DrawParityTests.testTextField` (×2 sizes) | No fonts installed in the jail, so text rendered differently from the draw-list path | Environment. With `dejavu` + `noto-basic` installed, **all 13 DrawParity tests pass** and the previously skipped `testBoldStyleShapesAndIsWider` runs and passes. |
| `DrawParityTests.testTabsAndGroupBox` (×2) | Same: the group box title is text | Environment, fixed by fonts. |
| `InstallRunTests.testTheProbeRefusesLoudlyWhereItCannotWork` | Inside a jail, nothing "holds the running root" (no geom view of the boot disk) | Jail artefact. The installer is out of Otorongo's scope anyway. |
| `ProcessesTests.testTheSampleContainsThisProcess` | The jail's process table view is smaller than the test expects | Jail artefact, in `vents`. Recheck outside a jail when `vents` is imported. |

The skips are ADE's own conditional skips (no OSS device, not root, and so on).

**Conclusion (amd64):** the tree is healthy on FreeBSD with Swift 6.4. No
toolchain regressions, and nothing needs fixing before import.

## aarch64: deferred

**Deferred by the owner (2026-11-27).** Nothing in Otorongo should be
ISA-specific apart from later NEON work. Facts recorded while getting there:

- **No `swift6` package exists for FreeBSD aarch64**, in quarterly or
  latest (checked 2026-11-27; `wlroots020` is packaged). The ports tree
  builds swift6 for amd64 only. aarch64 needs a source build (ADE reported
  about 5.5 h on hardware), or someone's community build.
- A ready FreeBSD 15.1 aarch64 QEMU VM (TCG, 10 vCPUs, 16 GiB, 60 GiB disk,
  cloud-init user with an ssh key) exists at `~/Projects/desktop/otorongo-vm/`
  (`run-aarch64.sh`, `ssh-aarch64.sh`), and is shut down. Under TCG, boot to
  ssh takes about 2.5 min.
- To pick this up later: build swift6 from ports on real aarch64 hardware
  (or in the VM overnight), then rerun this spike and spike (a)'s Mutex
  probe there.

## Notes for the import

- Swift Build's product layout (`.build/out/Products/Debug-freebsd-x86_64/`)
  differs from `.build/debug`. ADE's font and theme lookup relative to the
  build directory was flagged as fragile under Swift Build on Linux. It did
  not break these tests, but Otorongo locates resources through `Bundle`.
- Test runs need fonts installed. The Otorongo CI image installs `dejavu`
  and the chosen system font.
