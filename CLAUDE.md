# AbyssBSD: working notes for Claude

A from-scratch Rust reimplementation of modern 64-bit FreeBSD kernel subsystems (UEFI + ACPI only)
that runs unmodified FreeBSD userland. Read `docs/overview/roadmap.md` for the current phase, and
`docs/dev/engineering.md` before writing code. Development is **QEMU first** (`docs/dev/build-and-test.md` §3).

## Hard rules

- **No external crates.** Kernel/loader: `core` + `alloc` only. Host tools/tests: `std` allowed.
  Every Cargo dependency must be a `path =` inside the workspace (`docs/dev/engineering.md` §2).
- Pinned **stable** Rust, edition 2024, built-in targets only. No nightly, no `-Zbuild-std` (`docs/dev/engineering.md` §1).
- Every change must build for **both** `x86_64` and `aarch64`.
- Algebraic types: enums for states, newtypes for addresses/IDs/units, typestate for lifecycles,
  `Result<_, Errno>` on syscall paths, no panics on untrusted input.
- Every `unsafe` block has a `// SAFETY:` comment. Inline asm only in `arch/*`.
- **Physical machines** have been in use since P8. Follow the rules given for each one under
  Environment.
- **Performance parity**: from P2 on, each component a phase measures must be,
  overall (the geometric mean of its benchmarks), no more than 2% slower than stock FreeBSD 15.2 on
  the same machine, and ideally faster. Single microbenchmarks are diagnostics, not gates. See
  `docs/dev/performance.md` §1.
- FreeBSD source is a behavioral **reference**, not something to transliterate. Never consult GPL
  code. MIT- and ISC-licensed sources may be used as BSD-licensed ones are; files derived from them carry
  `SPDX-License-Identifier: MIT` or `ISC` instead of BSD-2-Clause, and keep the original copyright notice
  for attribution, with the AbyssBSD Project's listed after the originator's.
- **Skills** (`.claude/skills/`) hold the procedures. When one proves wrong or lacks something that cost you time, fix it
  in the same commit as the work that showed it. Keep it short: a fact that changes goes in a reference file or a document.
- Drivers with no FreeBSD counterpart are written from the clean-room specifications in
  `~/Projects/OS/chinese-wall/specs/` (`panthor`, `linlon-dpu`, `sky1-soc`, `sky1-dp-tx`, ...).

## Layout of this repository

- **Languages** (owner, 2026-12-20): the kernel, loader, modules and build tools are Rust, and the hard rules above
  apply to them. **Swift is approved for userland applications** anywhere in the tree (SwiftPM packages, Swift 6.4,
  Otorongo's rules, `desktop/otorongo/CLAUDE.md`: swift-testing, tests under a second, green on Linux and FreeBSD, formats
  parsed as bytes). "No external crates" is about Cargo; Swift dependencies are listed in
  `desktop/otorongo/LICENSES.md` before they are added.
- **`desktop/otorongo/`** is the desktop, **Otorongo: its own project and repository**, held here as a git
  submodule (its own licence, history and `CLAUDE.md`, which governs it). A change to it is a commit in that
  repository, then a commit here that moves the submodule; never edit it as part of an AbyssBSD commit. A fresh
  clone or worktree needs `git submodule update --init`. Nothing in Otorongo may depend on this tree.
- **`installer/`** is the Abyss Installer, ours, over Otorongo's packages (`docs/system/installer.md` §4).
  `tools/swift-cross/` is ours too: the Swift toolchain for the OS, and the OS's packaging of the desktop.
- **Never consult GPL code**, anywhere in the repository or in Otorongo.
- Documents in `docs/` describe what is built or designed, in the present tense, with no history or progress
  logs (`docs/README.md`).
- `docs/hardware/` holds the board ground truth (`orangepi-6-plus/`, `radxa-dragon-q8b/`), copied from the
  old AbyssBSD repository, which is archived. ADE (the old Swift desktop) and the FreeBSD forks are not in
  this repository; their references point at the archive.

## Environment

- FreeBSD reference source: `../freebsd-src` (16.0-CURRENT). The ABI target is FreeBSD 15.x
  userland (`docs/overview/compatibility.md` §1).
- **Physical machines:** current addresses, host keys, boot entries and who to ask are in
  `.claude/skills/hardware-run/references/machines.md`: they move (DHCP), so correct them there (and `deploy`'s defaults,
  `xtask/src/deploy.rs`), not here. Use the skill `hardware-run` before touching one.
- Build/test server: `ssh abyss-build` (alias in ~/.ssh/config; FreeBSD 15.2 amd64, 20 threads, 128 GiB, `doas`). Used
  for UFS2 images (`makefs`), `fsck_ffs`, `abi-check`, bhyve, kyua, and differential tests.
- Local: Rust 1.99, `qemu-system-{x86_64,aarch64}`, edk2 firmware under `/usr/share/edk2/`.
- ARM64 reference board: **Orange Pi 6 Plus** (CIX P1/Sky1), in Ubuntu or FreeBSD
  (key login as `jkane`; Ubuntu has passwordless `sudo`, FreeBSD `su`). FreeBSD 16-CURRENT is on the same NVMe. Board
  facts: `docs/hardware/platforms.md` §4. Prior bring-up notes are in
  `docs/hardware/orangepi-6-plus/`, plus `docs/hardware/radxa-dragon-q8b/lessons.md`.
  - **Read before experimenting on the board.** Hangs cost power cycles.
  - Don't write to its boot NVMe (Crucial P3: the ESP, Ubuntu, FreeBSD, which stays the default boot).
    AbyssBSD lives on the Samsung 990 PRO (`nda1`, serial S7LANU0Y715456L: ESP `abyssefi`, root
    `abyssroot`), booted by BootNext from FreeBSD as the EFI entry "AbyssBSD (Samsung)" (`Boot000C` on 2026-12-20; `Boot0007` is another project's); root `ssh` by key. Never read
    `/dev/mem` under FreeBSD (it panics).
    Its ground truth (FreeBSD and Linux, captured 2026-11-09) is in `tests/corpus/opi6p/`.
  - "Nothing special": no board-specific config knobs. A board setting means a driver bug.
- AMD64 reference machine: **Ryzen 9 7900X / Gigabyte X870E AORUS ELITE WIFI7**, Fedora 44
  (key login; `sudo` needs the user's password, so root steps go through a script
  the user runs). Board facts: `docs/hardware/platforms.md` §5.
  - AbyssBSD may write **only to the second NVMe** (the media disk), identified by serial number.
    The Samsung 980 PRO is Fedora's system disk. The WD 8 TB ×2 (`md0`) and HGST 6 TB (`md1`) hold
    user data. Never touch those disks, the Fedora ESP, or Fedora's boot entry.
  - There is no serial console. Use the framebuffer, the persistent log the loader saves to the
    ESP, and the watchdog.
- RV64 reference board: **Banana Pi BPI-SM10** (SpacemiT K3), arriving late 2026. Board facts:
  `docs/hardware/platforms.md` §8; SoC spec in `~/Projects/OS/chinese-wall/specs/spacemit-k3/`.
  - Untouched until FreeBSD riscv64 userland runs end to end in QEMU (P12).
  - Ships with U-Boot and a devicetree only; AbyssBSD needs SpacemiT's edk2 port (UEFI + ACPI).
    Dump the SPI NOR and save the U-Boot environment before changing anything.
- Entry point for everything: `cargo xtask …` (see `docs/dev/build-and-test.md`).

## Common commands

```sh
cargo xtask test --tier unit          # host unit tests (bare `cargo test` does the same)
cargo xtask test --tier boot          # test loader + kernel in QEMU, both arches (aarch64 needs QEMU 11+)
cargo xtask --remote test --tier boot --arch x86_64   # the same on the server, plus bhyve
cargo xtask test --tier stress --duration 600   # P2 stress test, 64 threads on -smp 8
cargo xtask --remote perf --suite p2  # benchmarks vs FreeBSD 15.2 in bhyve (`docs/dev/performance.md` §6)
cargo xtask run --arch aarch64        # interactive QEMU (Ctrl-A X quits); --cmdline abyss.halt=1 keeps it up
cargo xtask check                     # fmt, clippy for host and UEFI targets, policy
cargo xtask syscallgen --check        # generated syscall table matches FreeBSD 15.2's list (in the tree)
cargo xtask abi-check                 # lib/base/abi layouts vs FreeBSD headers (on the build server)
cargo xtask --remote test --tier unit # anything, on the build server
```

`lib/base/abi/src/syscall/generated.rs` is generated; edit `tools/syscallgen` instead.
