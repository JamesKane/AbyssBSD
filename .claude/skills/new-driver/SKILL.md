---
name: new-driver
description: Write or port a device driver for AbyssBSD, from finding allowed sources to a run on the hardware. Use it when adding a driver, porting one from FreeBSD, adding a device ID or chip revision to an existing driver, making a driver a loadable module, or bringing up a device that does not attach, and before opening any vendor, Linux, Mesa or other outside source about hardware.
---

# Write a driver

`docs/drivers/writing-drivers.md` is the guide: read it once in full, and `docs/drivers/model.md` where it points. This is
the order to work in, and what the guide does not say or what has gone wrong since.

## 1. Sources: settle this before opening anything

Take the first that answers, in this order:

1. `../freebsd-src`, at the target release's tag (skill `freebsd-parity`).
2. Other permissive code: OpenBSD, NetBSD, MIT vendor headers, MIT user space such as Mesa.
3. Public standards and vendor manuals; the machine's own tables in `tests/corpus/`.
4. The clean-room specifications in `~/Projects/OS/chinese-wall/specs/`. If they do not cover it, draft a question for
   that project's session; do not look yourself.

**Check the licence of each file before reading it.** FreeBSD's `contrib/`, `sys/contrib/` and `sys/gnu/` are mixed,
and so is `drm-kmod`. A file that is GPL only, or has no licence, is not read. If one was read by accident, stop and
report it before writing any more code. Material from MIT or ISC sources keeps its copyright notice and carries that
SPDX identifier.

Begin `src/lib.rs` with a `Behavior reference:` line that names what was used.

## 2. Know the device

- Is there a capture of the machine in `tests/corpus/`? If not, make one from stock FreeBSD with
  `tools/capture/freebsd-ground-truth.sh` (skill `hardware-run`: ask first). Remove serial numbers and licence keys.
- From FreeBSD's driver write down the contract: the name, IDs and their priority, `%desc`, children, `/dev` nodes,
  sysctls, boot lines, quirks. Userland must not be able to tell the difference.
- Which kernels get it? The architectures FreeBSD builds it for; a plug-in PCIe or USB device goes in every table.
- Built in or a module? `docs/drivers/modules.md` §5.1. Default: built in, unless it is large and not needed to mount root.

## 3. Logic first, on the host

Put registers, rings and parsers behind a small trait, or in a pure crate beside the driver, and test them against a
fake device. Use the captured values from the corpus as expected results. For most chips there is no emulator model, so
these tests are the only ones that run on every change.

Treat all that the device says as untrusted: bound each index and length, bound each poll loop in time, and expect
`0xffff_ffff` from a device that is gone. A driver crate has no `unsafe` (`#![forbid(unsafe_code)]`).

## 4. Attach and stop

- **Reset the chip before turning bus mastering on.** Firmware may have left it running with addresses of its own.
- **Order Arm's accesses.** After enabling memory decoding, or between accesses to different blocks, a read back is not
  a barrier. Use the framework's calls; x86 and QEMU hide the mistake.
- **`stop` must stop DMA and confirm it** (`docs/drivers/model.md` §8.4). Ask `StopCx::has_stopped`; if the device does
  not confirm, report `still_running`, so that its memory is held back and not reused.
- Install handlers and publish in `start`, not in `attach`.
- Log a failed attach with its reason. A device that waits for a supplier with no driver must say so.
- No knobs for one board. If a board needs a setting, the driver has a bug or lacks a quirk.

## 5. Everything a driver's commit touches

- [ ] The crate, and the root `Cargo.toml` (`members` **and** `default-members`)
- [ ] `kernel/table/Cargo.toml` and `kernel/table/src/lib.rs` (the table for its architectures)
- [ ] `kernel/table/src/tests.rs`: the captured machine's device gets this driver; the lists of drivers per architecture
- [ ] A module instead: `modules/<name>/`, and `MODULES` in `xtask/src/module.rs` with the module's own crates
- [ ] New ioctls or structures: `lib/base/abi` with layouts, `cargo xtask --remote abi-check`, a program in `tests/user`
- [ ] `docs/hardware/platforms.md`'s driver matrix, with its status words used exactly: a driver that has not run on its hardware
      is **Experimental**, and the row says so
- [ ] `docs/overview/deviations.md`, if anything differs or FreeBSD has no such driver
- [ ] The open item in `docs/overview/roadmap.md` §5, if it had one

## 6. Check

```sh
cargo test -p <crate> -p driver-table      # ties between drivers fail here
cargo xtask check
cargo xtask build --arch all --release     # a module's missing kernel export shows only here
```

Where QEMU has the device, boot it with `abyss.verifier=1`, and again with `abyss.verifier.faults=8`, which fails one
grant in eight to test the error paths. A missing export is named by the build: add it to the owning crate's `exports`
or to `kernel/src/exports.rs`. New `unsafe` in shared code needs the skill `unsafe-review`.

## 7. On the hardware

With the skill `hardware-run`, on a one-shot kernel:

1. Attach. Compare `dmesg`, `devinfo -v` and the sysctls with stock's from the same machine.
2. Work it: data both ways with checksums for a network or storage device. Do not write to a disk that is not ours.
3. Detach and attach three times (`devctl detach`, `devctl attach`), then work it again. A detached device has no name:
   attach an ACPI one by its path (`devctl attach '\_SB_.IC13'`; `devinfo -v` shows it). On a machine
   reached only over the network, detach once and compare `devinfo` before the other rounds, with a timer that restarts
   it (`daemon -f sh -c "sleep 900; shutdown -r now"`). For a network interface, also
   `down` and `up`.
4. Speed against stock, if it is on a data path (skill `perf-gap`).

Then set the matrix row to what was seen, with the machine and the date. Report what was not tried: other revisions,
suspend, cables pulled, the other architecture.
