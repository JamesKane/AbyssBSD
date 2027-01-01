# Build, run and test

Status: partly built

How AbyssBSD is built, run, tested, deployed and debugged: the machines, `cargo xtask`, the test
tiers, continuous integration and the known hazards. Performance measurement is in
[performance.md](performance.md).

## 1. Environments

Machines take their addresses by DHCP and move. Current addresses, host keys and boot entries are
in `.claude/skills/hardware-run/references/machines.md`.

| Role | Machine | Notes |
|---|---|---|
| Primary development | Linux workstation (Fedora) | Rust 1.99 via rustup, `qemu-system-{x86_64,aarch64}`, edk2 firmware in `/usr/share/edk2/` |
| Build and test server | FreeBSD 15.2 amd64, ssh alias `abyss-build` (i7-12700KF, 20 threads, 128 GiB) | Key auth, `doas`. Has `makefs`, `mkimg`, `newfs`, `fsck_ffs`, `kyua`, `bhyve`, FreeBSD headers, and is the differential reference |
| ARM64 reference board | Orange Pi 6 Plus (CIX P1), Ubuntu and FreeBSD 16-CURRENT | AbyssBSD lives only on the second NVMe, booted once by BootNext. Shared: ask before use. Serial console on the 3.3 V debug header (UART2) |
| AMD64 reference machine | Ryzen 9 7900X / X870E AORUS ELITE WIFI7, Fedora 44 | AbyssBSD lives only on the second NVMe (own ESP and boot entry). No serial port: use the framebuffer and the log the loader saves to the ESP |

Disk safety rules and board facts are in `CLAUDE.md` and
[platforms](../hardware/platforms.md).

### 1.1 Build server setup (once)

On each workstation, add an alias so tooling never hard-codes the address:

```
# ~/.ssh/config
Host abyss-build
    HostName <the server's address, from machines.md>
    User jkane
    ServerAliveInterval 30
```

On the server:

```sh
doas pkg install rustup-init qemu edk2-qemu-x64 edk2-bhyve git gmake rsync
rustup-init -y --default-toolchain none     # toolchain comes from rust-toolchain.toml
```

Both hosts use rustup so they run the identical pinned toolchain. The aarch64 edk2 firmware ships in
the `qemu` package (`/usr/local/share/qemu/edk2-aarch64-code.fd`).

For the networked bhyve cases, once, from a workstation:

```sh
ssh abyss-build 'doas sh -s' < tools/netlab/setup-server.sh
```

It creates `abyssnet0`, a bridge of the server's own (not `bridge0`, which joins the LAN), with
10.77.0.1/24 and fd77:77:77::1/64; IPv4 forwarding with `pf` NAT through `igc0` (guests reach the
internet, not the LAN); dnsmasq on the bridge only; and `rtadvd` advertising fd77:77:77::/64, with
`pf` keeping IPv6 on the test link. Everything is in `rc.conf`; `tools/netlab/teardown-server.sh`
undoes it. Each networked guest gets a tap on the bridge for its run
([networking](../net/networking.md)).

## 2. `cargo xtask`

`xtask` is a workspace crate (host `std`, no external crates) and the single entry point.
`cargo xtask --help` prints the full usage.

### 2.1 Commands

| Command | Purpose |
|---|---|
| `build --arch <a\|all> [--release] [--ktest]` | Loader and kernel |
| `image --arch <a> [--release] [--ktest] [--cmdline S] [--root R]` | GPT disk with a FAT32 ESP in `build/<arch>/` (§2.3) |
| `run --arch <a> ...` | Boot interactively (§3) |
| `qmp --sock S [--type T] [--key K] [--move DX,DY] [--screendump F] [--unplug ID]` | Drive a running QEMU |
| `test [--tier unit\|boot\|stress\|all] [--arch <a\|all>]` | Tests (§4). Default `all` = unit and boot |
| `check` | rustfmt, clippy (host crates; loader and kernel for every arch, with and without `ktest`), the driver-table tie check, policy |
| `policy` | Path-only dependencies, SPDX headers |
| `loc [--rev R] [--files\|--json\|--html]` | Lines of code by component and origin |
| `syscallgen [--check] [--src DIR]` | Regenerate `lib/base/abi` syscall tables for the baseline release |
| `rgegen [--src DIR] [--check]` | Regenerate `drivers/net/rge` register programs |
| `abi-check [--arch <a\|all>]` | ABI layouts against FreeBSD headers (on the server) |
| `unsafe-report`, `unsafe-review` | Unsafe inventory and review record ([unsafe review](unsafe-review.md)) |
| `fetch-base [--arch <a\|all>]` | FreeBSD `base.txz`, SHA-256 pinned (§4.7) |
| `fetch-base --packages [--arch <a\|all>] [--set NAME,..] [--upgrade]` | FreeBSD's base packages, checked by signature and digest, and their files, in `packages/` beside `base.txz` (`docs/designs/pkgbase.md` §4); `--upgrade`: those of 15.1 and 15.2 that the upgrade cases use. Needs `zstd` and `openssl` |
| `fs-image`, `fs-check`, `ufs-verify`, `crash-test`, `pjdfstest` | File-system tests (§4.8) |
| `net-soak`, `netdiff` | Network tests (§4.9) |
| `freebsd-shell`, `freebsd-multiuser`, `freebsd-net`, `freebsd-usertests`, `freebsd-diff`, `freebsd-record` | Run the scripts on stock FreeBSD, or record it (server) |
| `kyua`, `kyua-baseline`, `kyua-board`, `kyua-compare` | FreeBSD's test suite (§4.11) |
| `perf`, `ubench` | [performance.md](performance.md) |
| `acpidump --arch <a> [--vmm V] [--machine M] [--iommu] --out DIR` | Capture a VM's ACPI tables |
| `graphics --arch <a> --disk IMAGE --key KEY [--install] [--out DIR] [--igt] [--iommu] [--virtio-gpu]` | Sway acceptance run ([graphics](../graphics/overview.md), `tests/graphics`) |
| `deploy`, `install`, `install-test` | Physical machines and installation (§5) |

`cargo xtask --remote <command>` mirrors the working tree to the server with rsync (`~/abyss/src`,
without `target/`, `build/`, `.git/`, `.claude/` or `desktop/`; also the needed parts of
`../freebsd-src`) and runs it there. `ABYSS_BUILD_HOST` overrides the alias. `ABYSS_REMOTE_DIR`
names another mirror, for a second worktree whose runs would otherwise overwrite the first's.
Commands that need `makefs`, `fsck_ffs` or bhyve run only there. UFS2 roots are made there; FAT32
ESPs are made locally by `lib/fs/fat`.

A new git worktree needs `build/dist` copied from the main checkout, and a `freebsd-src` link, or
boot cases fail strangely (see the `worktree` skill).

The desktop, `desktop/otorongo`, is a git submodule (Otorongo's repository). The kernel, its tests and
`--remote` runs do not need it. The installer (`installer/`) and the desktop's packages
(`tools/swift-cross`) build from it: `git submodule update --init` in a new clone or worktree.

### 2.2 Kernel and module linking

The kernel that boots is `target/<target>/<profile>/out/kernel`, not the file Cargo links beside it.
`xtask` links the modules of the build ([modules](../drivers/modules.md)), writes what they import
into the kernel's export table, and removes the relocations it linked with. A module
(`out/<name>.ko`) that imports something the kernel does not export fails the build: the kernel
crate that owns the function names it in its `exports`, or `kernel/src/exports.rs` does.

### 2.3 Images

`--root` selects the root:

| Root | Contents |
|---|---|
| `md` (default) | Memory disk with `/rescue` and the test programs |
| `installed` | The multi-user boot's UFS2 root (`disk-installed.img`; FreeBSD host) |
| `board` | `installed` plus DHCP and `sshd`, with `--authorized-key` |
| `stick` | `board` for a USB stick, without the test programs, under its own partition labels |
| `release` | What the install guide puts on a disk ([installing](../system/installing.md)) |
| `medium` | `stick` carrying the installer; needs `installer/tools/medium-inputs` run first |

The ESP holds the loader at the removable-media path (`EFI/BOOT/BOOTX64.EFI`,
`EFI/BOOT/BOOTAA64.EFI`, `EFI/BOOT/BOOTRISCV64.EFI`), the kernel at `EFI/ABYSS/KERNEL` and the command line at
`EFI/ABYSS/CMDLINE`.

### 2.4 Kernel command-line words

| Word | Effect |
|---|---|
| `kaslr=0` | Loader uses slide 0 (default with `run --gdb`) |
| `abyss.halt=1` | Halt at the end instead of powering off, so the screen stays |
| `abyss.qemu_exit=1` | Test kernels report their verdict as QEMU's exit status |
| `abyss.verifier` | Driver framework verifier on |
| `abyss.test.warm_reset=1` | Warm-reset once to test the persistent log ring |
| `abyss.test.orderly_reset=1` | With `warm_reset`, shut devices down before the reset |
| `abyss.test.skip=P[,P]` / `abyss.test.only=P[,P]` | Skip, or run only, tests whose names start with `P` |
| `abyss.test.reboot` | A passing test kernel restarts after `kern.panic_reboot_wait_time` instead of powering off (for boards) |
| `abyss.stress=S` | Run the stress test for S seconds |
| `abyss.test.gpart.dump=1` | The `gpart` test prints its vnode disk's nonzero sectors, for FreeBSD's tools to read |
| `abyss.prof`, `abyss.prof.cpu=N`, `abyss.prof.thread=NAME` | Sampling profiler |

## 3. Virtual platforms

| Platform | Command shape | Purpose |
|---|---|---|
| QEMU q35 + OVMF | `-machine q35 -cpu max -smp 4 -m 4G` | Primary amd64 loop |
| QEMU virt + edk2 | `-machine virt,gic-version=3,acpi=on -cpu max -smp 4 -m 4G` | Primary arm64 loop (ACPI, not devicetree) |
| QEMU virt (RV64) | `-machine virt,acpi=on,aia=aplic-imsic -cpu rv64 -smp 4 -m 4G` | RV64 loop. Sv48; `-cpu rv64,sv57=off,sv48=off` gives Sv39 (`run --cpu`) |
| bhyve (UEFI) | `bhyve -c 4 -m 4G -l bootrom,.../BHYVE_UEFI.fd` on the server | Second amd64 hypervisor, with other virtio and ACPI quirks |

Development is QEMU first: it offers fast iteration, a gdb stub and deterministic runs. Physical
machines gate from P8 ([performance.md](performance.md) §4).

`run` options: `--smp N` (default 4), `--mem SIZE` (default 2G), `--gdb`, `--display`, `--usb`,
`--el2` (aarch64 firmware at EL2, TCG only, so the kernel takes its EL2 exit path), `--iommu`
(an SMMUv3 in front of aarch64's PCIe root complex and every virtio device behind it;
[IOMMU](../drivers/iommu.md)), `--vmm qemu|bhyve` (bhyve needs a FreeBSD host), `--net` (QEMU's
user network, or bhyve's test bridge), `--forward HOST:GUEST` (QEMU only), `--disk IMAGE`,
`--extra-disk IMAGE`, `--cpu MODEL` (QEMU's), `--virtio-gpu`, `--no-vga`, `--venus`, `--audio FILE|none`, `--qmp SOCK`,
`--cmdline S`.

The serial console is wired to stdio or a socket for expect-style drivers. Test pass and fail come
from the VMM's exit status (`isa-debug-exit` on amd64, PSCI `SYSTEM_OFF` on arm64, semihosting on riscv64). On arm64,
`-device ramfb` gives edk2 a linear framebuffer (virtio-gpu's is blit-only).

Test VM variables: `ABYSS_QEMU_GDB=1` (gdb stub on `localhost:1234`, no wait; test images use
KASLR, so subtract the slide the loader prints), `ABYSS_QEMU_EXTRA` (more QEMU arguments),
`ABYSS_QEMU_DISPLAY`, `ABYSS_QEMU_VNC`.

aarch64 tests need **QEMU 11.0 or later** (§7.1). `tests_off` in `xtask/src/qemu.rs` is where a
guest's tests can be turned off. riscv64 needs QEMU with AIA (`aplic-imsic`) and `edk2-riscv-code.fd`.
Its machine has no power button, and no clock that ACPI describes: its firmware starts from the date it
was built, so the multi-user and network scripts set the date first.

## 4. Tests

### 4.1 Tiers

| Tier | What | Where |
|---|---|---|
| Unit | Pure crates (`lib/`, and those beside drivers): parsers, AML, collections, on-disk formats, the TCP state machine, allocators. Also `syscallgen --check` | Host `cargo test` (`--tier unit`) |
| Model | The kernel's own lock-free code over modelled atomics, every interleaving of a few threads under C++20's memory model (load buffering excepted). Each model must also find a planted bug (`tools/modelcheck/build.rs`) | Host, with unit tests |
| Fuzz | Seeded mutation inside unit tests (AML: `AML_FUZZ_ITERS`, `AML_FUZZ_SEED`) | Host |
| Kernel unit | `#[ktest]` functions in a test kernel, results over serial | QEMU |
| Boot | Loader, kernel, user programs, multi-user, network, installation | QEMU, every arch; bhyve |
| Stress | §4.5 | QEMU |
| Compat | FreeBSD's `kyua` suite inside AbyssBSD against a baseline | bhyve; arm64 on the Orange Pi |
| Differential | Same program on AbyssBSD and FreeBSD, output compared | Server |
| Performance | [performance.md](performance.md) | bhyve and physical machines |

Miri runs on the host from a nightly toolchain (nothing it checks is built with it), on the crates
with lock-free or pointer-linked code: `cargo +nightly miri test -p mbuf -p epoch` (about a minute).

### 4.2 Boot tier

```
cargo xtask test --tier boot [--arch A] [--case NAME] [--jobs N] [--no-usb] [--quick] [--iommu] [--release] [--verbose]
```

Cases run four at a time (`--jobs`; 1 runs them in one process), longest first, each with its own
image copy and its output in `build/boot-tier/NAME.out`. Images are made one at a time under
`build/.image-lock`. Failures leave logs in `build/<arch>/`. `--case` runs one. Each machine has the
USB and input set unless `--no-usb`. Boot tests use 4 CPUs. `--quick` leaves the shell cases' test
programs out. A case is skipped where the host lacks what it needs (FreeBSD, swtpm, Vulkan).

The kernel-test cases boot the test loader and kernel, run both sets of in-image tests, and end with
a deliberate fatal page fault on the boot stack's guard page; `xtask` checks the decoded fault,
register dump, symbolized backtrace and exit status.

| Cases (`<a>` = `x86_64` or `aarch64`) | What they check |
|---|---|
| `x86_64`, `aarch64`, `riscv64` | The base run (riscv64 in Sv48) |
| `riscv64-sv39` | The base run on a processor without Sv48 |
| `riscv64-kld` | As `<a>-kld` |
| `aarch64-el2` | Firmware at EL2; INTx in place of MSI-X; serial attach; a real power-off |
| `aarch64-smmu` | SMMUv3 translating all DMA and MSI-X; an `edu` stream aborting, then translated |
| `<a>-warm-reset`, `aarch64-smmu-warm-reset` | The loader saved the first boot's log to `EFI/ABYSS/PREVLOG.TXT`; SMMU quiesced before reset |
| `<a>-panic-reset` | Panic with other CPUs running; they stop, and the machine reboots by itself |
| `<a>-dump-{lock,panic,timeout,failed,alloc}`, `x86_64-dump-savecore`, `aarch64-smmu-panic-dump` | Kernel dumps and their failure paths; FreeBSD's `savecore` reads one ([dumps](../kernel/dumps.md)) |
| `x86_64-watchdog` | `watchdogd` holds off `ichwd`; killed, the watchdog resets the machine |
| `<a>-kaslr` | Three boots; slides not all equal ([hardening](../kernel/hardening.md)) |
| `<a>-kld`, `<a>-kld-lowmem`, `<a>-kld-reboot` | Module loading and ZFS as a module ([ZFS](../storage/zfs.md), [modules](../drivers/modules.md)) |
| `<a>-lowmem` | 512 MiB and a 1.5 GiB disk: files of twice RAM written to UFS2 and read back ([memory](../kernel/memory.md)) |
| `x86_64-bhyve` | bhyve; power-off through UEFI runtime services |
| `x86_64-ivybridge` | Mac Pro stand-in: Ivy Bridge CPU, Apple SMBIOS strings, `asmc` ([Mac Pro](../hardware/macpro.md)) |
| `<a>-tpm`, `x86_64-crb-tpm` | TPM 2.0 behind `swtpm`, with the FIFO and the command-buffer interface |
| `<a>-virtio-gpu`, `x86_64-virtio-gpu-venus`, `aarch64-iommu-virtio-gpu` | `vtgpu`, with Venus or behind the SMMU |
| `<a>-sdcard` | SD cards on two PCI controllers, one with descriptor DMA and one without: file systems, detach and attach, a card pulled out in use and put back |
| `<a>-audio`, `<a>-audio-file`, `<a>-native`, `x86_64-uaudio`, `x86_64-uaudio-unplug`, `<a>-uaudio-aggregate` | HD Audio and USB audio; the `-file` and `-native` cases check the written WAV ([audio](../devices/audio.md)) |

The reset and watchdog cases skip the user-memory tests (the file-system, USB-disk and user-program
tests, most of a run), which the plain cases run.

### 4.3 Shell, console, multi-user and network cases

**Shell** (`<a>-shell`, `x86_64-bhyve-shell`; kernel with `abyss.verifier=1`). Boot to the boot
shell on serial, run `xtask/src/expect.rs`'s `SHELL` script, and check `exit` powers off.
`cargo xtask --remote freebsd-shell` runs the same script on FreeBSD. On a FreeBSD host the root is
an NVMe disk: a loader-only ESP and a `freebsd-ufs` partition (soft updates) holding all of
`base.txz` with its owners and flags, `/boot/kernel.ABYSSBSD/kernel`, an `fstab` by GPT label,
`/usr/tests`, and static `find` and `mtree` in `/usr/tests/static`. There the case also:

1. Remounts the root read-write and checks every base entry with `mtree` (owners, modes, flags,
   links, sizes, SHA-256), then copies a tree with `tar` and `cp -R` (`UFS_ROOT`).
2. Uses base's dynamic `/bin/sh`, and runs dynamic programs, `ldd`, rtld and `LD_*` (`DYNAMIC`).
3. On QEMU, runs FreeBSD's `pciconf` through `/dev/pci`, then `usbconfig` through `/dev/usbctl` and
   `ugen`, against output recorded on FreeBSD (`tests/corpus/freebsd/usb/qemu/`).
4. Runs every `tests/user` program again built dynamic (PIE, `/usr/tests/abyss-dynamic`, under
   `daemon -f`), except those marked "Built static only".
5. Runs the differential scenarios (§4.10).
6. Requires a clean root after power-off (`dumpfs`, `fsck_ffs -f -n`).

**Console** (`<a>-console`). A normal kernel with `boot_multicons=YES`: `/rescue/sh` on `ttyv0`,
typed by the USB keyboard over QMP and read from screenshots matched cell by cell against the font.
It also types on the virtio keyboard, reads a USB mouse's evdev node, and types `exit`.

**Multi-user** (`<a>-multiuser`, `x86_64-bhyve-multiuser`; FreeBSD hosts). A UFS2 root of all of
`base.txz` as the installer leaves it, with `xtask/src/multiuser.rs`'s script: root logs in on
`ttyv0` and serial, checks `syslogd`, `cron`, `devd`, uses a pty, `logger` and a cron job, and runs
`shutdown -p now`; the root must be clean. `first use:` lines not listed in
`tests/multiuser/absent.txt` fail the case and are written to
`build/<arch>/multiuser*-first-use.txt`. `--iommu --case aarch64-multiuser` runs it behind an
SMMUv3 (files `multiuser-smmu*`); it is not part of the tier.

riscv64 has this case in both paging modes (`riscv64-multiuser`, `riscv64-multiuser-sv39`), and of the
others of §4.3 and §4.4 `riscv64-shell`, `-console`, `-net` (without `pkg`: FreeBSD has no riscv64
packages), `-nextboot` and `-zfsroot`.

No FreeBSD output is recorded for riscv64: `riscv64-shell` runs the differential scenarios and `devinfo`, says that
it skips their comparison, and checks FreeBSD's test cases against amd64's results. The whole case takes well over an
hour under emulation; `--quick`, `ABYSS_DIFF` and `ABYSS_ATF` narrow it.

**Network** (`<a>-net` on QEMU's user network, `x86_64-bhyve-net` on the test bridge; FreeBSD
hosts). The installed root with `bsdinstall`'s DHCP and SLAAC lines for `vtnet0` and `sshd`:
addresses and routes, `ping` and `ping -6`, DNS, `fetch` over HTTPS, `pkg install`, then `ssh` and
`scp` from the host (`xtask/src/net.rs`). `freebsd-net` runs the same script on FreeBSD.

### 4.4 Stick, installer, ZFS root, deploy and nextboot cases

These run in QEMU on FreeBSD hosts.

| Cases | What they check |
|---|---|
| `<a>-stick` | Boot the stick image from USB beside a blank NVMe; over `ssh`, root is the stick's and the disk untouched; then install onto the disk and boot it (`xtask/src/stick.rs`) |
| `<a>-installer`, `-installer-zfs`, `-installer-encrypted`, `-installer-replace` | Boot `medium` beside a blank NVMe. `abyss-install` refuses the medium and a wrong serial number, a dry run writes nothing, then it installs the desktop with no network; the disk boots alone to the login screen; account and `doas` work; file systems are clean ([installer](../system/installer.md)) |
| `<a>-installer-sway` | The same with the Sway desktop: log in on the first console by its keyboard; terminal, screenshot, lock and the session's end ([Sway](../designs/sway.md) §8) |
| `<a>-zfsroot` | A ZFS root ([ZFS](../storage/zfs.md)) |
| `<a>-nextboot` | Boot another kernel once and panic in it: the reset brings the normal one back. A non-kernel file is tried too, and `fsck_ffs` finds the loader's writes clean |
| `<a>-deploy` | `cargo xtask deploy` against a QEMU machine |
| `<a>-package` | Install our packages with `pkg` over a kernel no package owns; boot from what an upgrade cut short leaves; finish it ([pkgbase](../designs/pkgbase.md) §3.3) |
| `<a>-pkgbase` | A system installed by `pkg` alone, FreeBSD's base and our kernel and loader: multi-user, and `pkg check` finds it whole ([pkgbase](../designs/pkgbase.md) §4) |
| `<a>-upgrade` | Such a system of FreeBSD 15.1: `pkg upgrade` takes the whole base to 15.2 while it runs, and it starts again with our kernel ([pkgbase](../designs/pkgbase.md) §5) |
| `<a>-upgrade-zfs` | The same on a ZFS root, with FreeBSD's kernel package installed beside ours |
| `<a>-update` | `freebsd-update` patches a 15.1 system from `base.txz`, a kernel among the patches, and ours still starts. The guest fetches from FreeBSD's servers |
| `<a>-repository` | A system uses our signed repository from a web server that redirects as GitHub does: ours before the medium's and FreeBSD's, another key's catalogue refused ([pkgbase](../designs/pkgbase.md) §3.4) |

The installer cases need `installer/tools/medium-inputs <amd64|aarch64>` run once on the server, and
again after `installer/` changes or a new `otorongo` package: on amd64 Otorongo's
`tools/ci/build-ports.sh -p x11/otorongo` in the CI jail; on aarch64
`tools/swift-cross/make-otorongo-stage-aarch64.sh`, then `make-otorongo-pkg-aarch64.sh` over the
stage tar, with the amd64 package's manifest.

### 4.5 Stress

`--tier stress [--duration S]` (default 600) runs on both arches with 8 CPUs and 2 GiB: 64 kernel
threads doing lock ping-pong, ordered and sx locking, allocator churn and timed sleeps. It passes
when every thread made progress, the witness saw no violations, and heap, page and kernel-stack
accounting balance. It is not part of `all`.

### 4.6 Shortening the loop

These pass through `--remote`. Apart from `ABYSS_SWTPM`, none is for a milestone run.

| Variable | Effect |
|---|---|
| `ABYSS_ATF="usr/tests/sys/kern/ptrace_test ..."` | The shell case runs only those FreeBSD test directories or programs, after remounting read-write, and skips the other UFS2 steps. Its verdict covers only what ran |
| `ABYSS_ATF_TIMEOUT=30` | Per-case limit in place of kyua's 300 s |
| `ABYSS_DIFF="name ..."` | Only those differential scenarios |
| `ABYSS_TEST_ONLY=a::b,c::d` | Only those kernel tests (path prefixes) |
| `ABYSS_BOOT_EXTRA` | More kernel command line (`snd_dummy_load=yes`) |
| `ABYSS_BOOT_SECS` | The kernel-test cases' time limit |
| `ABYSS_NTP=MINUTES` | Network cases and `freebsd-net` then run `ntpd` that long and require it locked (`TIME_OK`, `STA_PLL`) |
| `ABYSS_ROOT_FREE=6g` | Extra free space in a development root image (FreeBSD host) |
| `ABYSS_ROOT_TREE=DIR` | A tree laid over the root of a development image, owned by root: unpacked packages under `usr/local`, a board's firmware. With `--remote`, a directory on the server |
| `ABYSS_ZFS_CORPUS` | Another directory of ZFS pool images |
| `ABYSS_SWTPM=PATH` | Software TPM for the `-tpm` cases |

### 4.7 FreeBSD files: `fetch-base`

`fetch-base` keeps each arch's `base.txz` under `~/abyss/dist/<release>/<arch>/` on the server: the
archive, `root/` (`/rescue`, `/lib`, `/usr/include`, `/usr/lib`: a sysroot for static test
binaries) and `rescue.tar`. Run without `--remote` on a workstation it copies `rescue.tar` and a
trimmed sysroot into `build/dist/`, so clang and lld build the same programs locally.

The memory disk is `rescue.tar`, an empty `/dev`, and every `tests/user/*.c` built static as
`/usr/tests/abyss/<name>` (rebuilt when its source or `xtask` changes). The programs check FreeBSD's
behavior, so each must also pass on FreeBSD: a check that fails there is wrong. A source needing a
library says `Links with: -lthr` in its header comment; a test whose library the sysroot lacks is
left out with a message.

`cargo xtask --remote freebsd-usertests [--arch A] [--test N,...] [--repeat N] [--usb]` runs the
programs, static and dynamic, on FreeBSD's release image (arm64 in QEMU with the `max` CPU, so with
SVE). `--usb` adds the boot tier's USB set, for `usbtest`.

### 4.8 File-system tests (server)

```
cargo xtask --remote fs-image --fs ufs2|msdos --out IMG [--from DIR] [--size S] [--softdep]
cargo xtask --remote fs-check --fs ufs2|msdos IMG   # fsck read-only; fails unless clean
cargo xtask --remote ufs-verify [--keep]            # lib/fs/ufs against FreeBSD's images of base.txz
cargo xtask crash-test [--rounds N] [--arch A] [--seed S] [--journal] [--debug]
cargo xtask --remote pjdfstest [--groups chmod,open] [--debug group/NN.t|command] [--arch A] [--vmm V] [--release]
cargo xtask --remote pjdfstest --baseline [--fs tmpfs,ufs,ufs-nfs4,zfs]   # FreeBSD's results
```

**`ufs-verify`** unpacks `base.txz`, images it with `makefs` and with `newfs -U` (plus a sparse
file), walks both with `lib/fs/ufs`, and compares each entry's mode, owner, size, mtime, contents
and link target with the tree. `fetch-base` also makes `ufs-test.img` and FreeBSD's listings and
`md5` of it; boot tests attach it read-only as `vtbd2`, `nda1` and `ada1` and must print the same.
The ISO 9660 volume (`xtask/src/isotest.rs`: `bsdtar` with Rock Ridge and Joliet, FreeBSD's
listings mounted five ways) is checked the same way, and by `lib/fs/cd9660`'s host test.

**`lib/fs/ufs` soft-updates tests** replay random workloads through a cache that writes back in
random order and crash at random points. On FreeBSD, `fsck_ffs -p` preens every crash image
(`UFS_SOFT_SEEDS`, `UFS_SOFT_CRASHES` run more); elsewhere the tests check the images themselves
(`soft-test.img` from `fetch-base`, or `UFS_SOFT_IMG`).

**`pjdfstest`** boots the UFS2 root and runs FreeBSD's pjdfstest (built static from the FreeBSD
tree) through `tests/pjdfstest/run.sh`. Each script's result must match FreeBSD's recorded
`tests/pjdfstest/freebsd-<fs>.txt`, or be listed with a reason in `known-differences.txt`; the root
must be left clean.

**`crash-test`** boots the shell image in QEMU with a `newfs -U` disk, runs creates, writes, links,
renames, `fsync`s and removals, and kills QEMU at random. `fsck_ffs -p` (on the server) must repair
it, then `fsck_ffs -f -n` finds nothing. Every other round boots on the unrepaired image. With
`--journal` the disk is `newfs -j`, the first boot uses one stock FreeBSD crashed on, `fsck_ffs -p`
must replay the journal ("SU+J Recovering"), `fsync`ed files must be whole, and `-f -n` may find
only what stock's own replays leave.

### 4.9 Network tests (server)

**Packet captures.** `cargo xtask --remote netdiff [--freebsd] [--scenario N,...]` boots the
installed root on bhyve with a tap on the bridge, and runs each `tests/net/scenarios/NAME.scn`
under `tcpdump`. A scenario is a `#` description and `key: value` lines:

| Key | Meaning |
|---|---|
| `filter:` | Capture filter |
| `guest:` | Command on the guest's console |
| `peer:` | Optional listener started on the host first |
| `raw:` | A `tests/net/peers/` script the scripted peer runs first |
| `ports:` | Fixed ports to keep (others are ephemeral) |
| `vary:` | What differs between FreeBSD's own runs (`peer-window` blanks the peer's advertised window) |

The trace is normalized (roles such as `GUEST`, `PEER`; ephemeral ports, IP ids, checksums, flow
labels, echo ids, TCP timestamps and SYN/reset sequence numbers masked) and compared line by line
with `tests/net/freebsd/`; the first differing line is reported. Record a baseline with `--freebsd`,
twice, compare, and copy the traces. Guest commands share one boot, so a scenario restores any
sysctl or host-cache change. For behavior the host's TCP will not produce (loss, a smaller path MTU,
simultaneous close), a second bhyve machine at 10.77.0.2 (FreeBSD's networked image with Python and
scapy, `~/abyss/net/peer.img`, `net.inet.tcp.blackhole=2`) answers segment by segment, waiting for
the guest to go quiet. A failing script logs to `peer-console.log`.

**Soak.** `cargo xtask --remote net-soak [--duration S] [--freebsd]` (default one hour) runs
`iperf3`, four streams, in one-minute legs out, in, both (under `--bidir` alone one direction
starves, on stock too). It then compares idle state after memory pressure and five quiet minutes
with the start, and fails if mbufs or clusters stay in use, a request was denied, wired memory grew
by more than 4 MiB, free memory fell by more than 32 MiB, or counts did not move under load. It is a
milestone check. `--probe FILE` runs a short script from `tests/net/probes/` instead (minutes),
printing its `probe` lines; with `--prof [--prof-cpu N] [--prof-thread NAME]` under the profiler.

### 4.10 Differential tests of command output

The same programs must print the same on AbyssBSD and FreeBSD once legitimate differences are
masked (`xtask/src/diff.rs`, `tests/diff/`).

- **Scenarios** (`tests/diff/scenarios/NAME.sh`) source `tests/diff/lib.sh`:
  `spawn NAME CMD...` (background process shown as `<NAME>`), `helper NAME MODE` (`diffproc`, built
  static, in a known state), `waitfor PID WCHAN`, `show CMD...` (command, output, exit status), and
  `sorted FIELD HEADER_RE CMD...` for output the program leaves tied (FreeBSD's tie order changes
  between runs).
- **Runner** (`run.sh`): each scenario in an empty `/var/tmp` directory under `script(1)`, with
  fixed environment, host name, umask and limits; prints normalized output (`diff: | `) and raw
  (`diff-raw: | `).
- **Normalizer** (`normalize.awk`, run by FreeBSD's `awk`): masks pids, thread ids, addresses,
  times, load, CPU and memory figures, inodes, CPU numbers, priorities, stacks, reference counts and
  pty numbers; keeps structure, columns, flags, names, states and wait channels. Columns are masked
  by header name.
- **Recording**: `cargo xtask --remote freebsd-diff [--arch A] [--scenario N,...]` writes FreeBSD's
  output to `tests/corpus/freebsd/diff/ARCH/NAME.txt` in the server mirror; copy it back and commit.
- **Checking**: the shell cases on the server run every scenario and compare line for line. A
  difference fails unless `tests/diff/known-differences.txt` lists it (`NAME` or `ARCH:NAME`, `#`
  reason). A scenario with no recording is reported and skipped.

A normalizer change needs FreeBSD's outputs recorded again. For a quick look:
`--case x86_64-bhyve-shell --quick`.

### 4.11 kyua

`cargo xtask --remote kyua-baseline [--resume] [--only DIR,...]` records FreeBSD's results in bhyve
(8 CPUs, `parallelism=8`); `kyua` runs AbyssBSD with all of `tests.txz` in the same VM and compares.
Results per case (`<program>:<case>`, result, reason) go to `~/abyss/kyua/` on the server; baselines
are in `tests/kyua/freebsd/`. It takes perf's lock. It does not run under QEMU: the suite takes days
and timing tests measure the emulator.

Both systems use FreeBSD CI's environment: `net.fibs=3`, kyua's `ci`, `fibs = '1 2'`,
`allow_sysctl_side_effects`, `if_epair` loaded, and Python 3.12 with `pytest`, `scapy`, `dpkt`,
`jq` and `ndisc6` (fetched once into `~/abyss/kyua/packages/`). The guest runs one directory at a
time from `rc.local` and keeps reports on disk.

- A panic makes the harness stop bhyve, boot again, and record unfinished cases of that directory as
  `crashed`. The guest prints free pages and running tests every 30 s.
- For a hung amd64 guest: `doas bhyvectl --vm=abyss-<pid> --inject-nmi --cpu=N` (the kernel prints
  that CPU's backtrace and continues; `ls /dev/vmm` names the VM).
- `--only bin,sys/kern` runs those prefixes; `--resume` continues; a file `~/abyss/kyua/stop` stops
  a run within half a minute.
- Output: `abyss-x86_64-bhyve.txt`, `abyss-x86_64-bhyve/failed/`, and `-compare.txt`.

**Gate.** For each of `sys/kern`, `lib/libc`, `bin` and `usr.bin`, AbyssBSD must pass at least 95%
of the cases FreeBSD passes, and any such failure needs a line in `tests/kyua/known-failures.txt`
(`<program>:<case>`, tab, reason). A reason starting `timing:` leaves the case out entirely. A case
with no result counts as failed (`absent`). Failures outside the four areas are reported, and stale
lines are reported. Subsystems AbyssBSD lacks (`tests/kyua/unsupported.txt`, see
[compatibility](../overview/compatibility.md)) are counted separately, and the rest
("supported") must pass at 90%. `cargo xtask kyua-compare --results FILE [--board]` re-judges a
results file after the lists change.

### 4.12 kyua on the Orange Pi 6 Plus

The baseline is the board's FreeBSD 16-CURRENT (`GENERIC-HMP-IOMMU`) running FreeBSD 15.1's arm64
`tests.txz`, the same programs AbyssBSD runs. All run state is on the Samsung disk's `kyuawork`
partition (`nda1p3`, UFS2): `usr/tests` (null-mounted over `/usr/tests`), `kyua-run.sh` and
`kyua.conf` from `tests/kyua/board/`, `run-<system>/` and `tmp-<system>/`. The Crucial disk is
written only by the tests. Parallelism is 12; `debug.debugger_on_panic` is off, so a panic reboots
in 15 s. Neither system gets packages, so Python, scapy and `jq` tests skip on both and `net.fibs`
stays 1.

`tests/kyua/board/kyua-board.sh fbsd16|abyss WORKDIR`, on the workstation with the serial adapter,
logs serial, starts the run, restarts it after each reboot (AbyssBSD by BootNext from FreeBSD, the
default), and copies `run-<system>/` back. `cargo xtask kyua-board --freebsd --dir
WORKDIR/run-fbsd16 --name ...` writes the baseline
(`tests/kyua/freebsd/freebsd-16.0-CURRENT-aarch64-opi6p.txt`); without `--freebsd`, with `--out`,
it compares AbyssBSD's results with it.

### 4.13 Rules

- Tests are deterministic. Time, randomness and SMP interleavings are seeded and logged.
- Each bug fix gets a regression test at the lowest tier that catches it.
- The kyua pass rate and performance are ratchets: a regression fails.

## 5. Kernels on physical machines

### 5.1 Trying a kernel for one boot

FreeBSD's `nextboot(8)` works on a UFS root. Kernel and modules go in their own directory, since
modules load only into the kernel of their own build:

```sh
mkdir /boot/kernel.test                        # then copy the kernel, *.ko and linker.hints there
nextboot -k kernel.test                        # or: reboot -k kernel.test
shutdown -r now
sysctl kern.bootfile                           # /boot/kernel.test/kernel
```

The loader switches `/boot/nextboot.conf` off before starting that kernel, so the next reset boots
`/boot/kernel.ABYSSBSD`. `-e name=value` and `-o "-s -v"` last one boot too. If the firmware's default is
another system, set BootNext as well. A hung kernel needs a watchdog or a person.

### 5.2 `cargo xtask deploy`

```sh
cargo xtask deploy --machine x870e --reboot     # copy, boot once, check it came up
cargo xtask deploy --machine x870e --keep       # make it /boot/kernel.ABYSSBSD
```

`deploy --machine x870e|opi6p [--kernel FILE] [--host H] [--reboot] [--keep] [--loader]
[--dry-run]` tries a kernel on a reference machine that is running AbyssBSD from its designated
disk. It writes nothing unless `/` is `gpt/abyssroot`, `abyssroot` and `abyssefi` are on one disk,
that disk's serial number (`camcontrol identify`) is the designated one, and the AbyssBSD boot
entry names that `abyssefi`. The release kernel (or `--kernel`) and the modules beside it go to
`/boot/kernel.test`, SHA-256 checked; `nextboot` arms it with a panic resetting after 15 s, and
BootNext is set. `--reboot` waits for the machine to return on that kernel and errors if it comes
back on the old one.

`--keep` needs the machine running the trial kernel with unchanged files; it moves them into
`/boot/kernel.ABYSSBSD` (or `/boot/kernel`, on a system that has only that; kernel last) and keeps the old directory as `/boot/kernel.old`. `--reboot --keep`
does both. `--dry-run` only checks. A loader that does not read `nextboot.conf` makes `deploy`
refuse; `--loader` replaces it, keeping the old one as `.prev`. `--host`, `ABYSS_X870E_HOST` or
`ABYSS_OPI6P_HOST` override the last known address; host keys go in `~/.ssh/known_hosts.abyss`
(`--known-hosts`). `deploy` does not install the root file system.

### 5.3 A USB stick

A stick starts a machine with no usable system on disk. It has the base system, kernel and modules,
DHCP on every interface, and `sshd` allowing root by key only. Root has no console password. Host
name `abyss-stick`; partition labels `stickefi`, `stickroot`.

```sh
cargo xtask --remote image --arch x86_64 --release --root stick \
    --authorized-key "$(cat ~/.ssh/id_ed25519.pub)"
scp abyss-build:abyss/src/build/x86_64/disk-stick.img ~/.cache/stick/
tools/stick/write.sh --list                                # the stick and its serial number
sudo tools/stick/write.sh ~/.cache/stick/disk-stick.img /dev/sdX --serial S    # erases it
```

`tools/stick/write-macos.sh` is the macOS equivalent.

### 5.4 Installing from a stick

With the machine started from the stick, this runs the install guide's steps over `ssh`, streaming
the release image:

```sh
cargo xtask --remote image --arch x86_64 --release --root release
scp abyss-build:abyss/src/build/x86_64/disk-release.img ~/.cache/stick/
ssh root@H geom disk list                                  # the disk and its serial number
cargo xtask install --arch x86_64 --image ~/.cache/stick/disk-release.img \
    --host H --disk nda0 --serial S [--erase] [--swap 8g]
```

It first checks that the machine runs from a stick, the disk has that serial number, and nothing on
it is in use. It refuses a disk with a partition table unless `--erase` is given. **`--erase`
destroys every partition**, so never use it on a shared disk. Root's key is
`~/.ssh/id_ed25519.pub` or `--authorized-key`; the console password stays empty unless
`--password-file`. No firmware boot entry is made: the disk boots by the removable-media path.

A blank disk can also be installed by hand with [installing.md](../system/installing.md);
`cargo xtask --remote install-test --arch <a>` runs that guide's `sh install` blocks onto an empty
disk and boots it.

## 6. Continuous integration

CI is a self-hosted hook on the build server. A full run takes about half an hour, so it runs at
milestone exits, not on each push.

- Pushing tag `exit/<milestone>` to `~/abyss/repo.git` runs `cargo xtask test --tier all` on that
  commit in `~/abyss/ci-work` (hook `tools/ci/post-receive`). Runs are serialized by
  `~/abyss/ci/.lock` and log to `~/abyss/ci/<time>-<milestone>-<rev>.log`, ending `PASS` or `FAIL`.
  A push to `main` only updates the repository. An exit tag whose changes since the previous
  `exit/*` tag are all under `desktop/` is skipped.
- Pushing tag `swift/<name>` builds and tests the aarch64 Swift toolchain
  (`tools/swift-cross/ci.sh`), under the same lock, keeping the last three artifacts in
  `~/abyss/ci/swift/artifacts`. The first run takes hours; later ones resume. See
  [Swift](../system/swift.md).
- Only CI, `perf`, `net-soak` and `kyua` take the lock; `freebsd-record` runs beside them.

```sh
git remote add build abyss-build:abyss/repo.git
git tag -a exit/u6 -m "U.6 exit" && git push build exit/u6
```

Reinstall the hook by copying `tools/ci/post-receive` to `~/abyss/repo.git/hooks/post-receive`.

Between exits, a change runs the tests that cover it: `cargo xtask check`, the unit tests of the
crates it touches, and the affected boot cases.

Not built: a nightly job (full tests, fuzzing, performance suites) with an HTML summary.

## 7. Debugging

- `cargo xtask run --gdb` starts QEMU with `-s -S`, boots with `kaslr=0` and prints a `gdb` command
  line with the symbol file.
- The console is mirrored into a persistent RAM ring; after a reset the loader saves the previous
  log to `EFI/ABYSS/PREVLOG.TXT`. Each boot the loader also writes `EFI/ABYSS/LOGRING.TXT` (why there
  was no log, the first bytes of memory holding no ring), then `starting the kernel`; a report
  without that line is of a boot that ended in the loader. QEMU keeps RAM across a reset; real
  machines need not.
- Panics print a symbolized backtrace; all builds keep frame pointers.
- A boot case that times out is paused and its log ends with every CPU's registers and frame chain
  (`xtask: CPU#n at PC, returns to ...`). Subtract the loader's `slide` and symbolize with
  `llvm-addr2line -f -i -e target/ktest/<target>/debug/out/kernel`.

### 7.1 QEMU 10.1 and 10.2: device access race (use QEMU 11 for aarch64)

In QEMU 10.1 and 10.2, TCG can send a guest's device access to the wrong device. A CPU's
translation cache holds a device page as an index into the memory map; a map change (a PCI
function's decoding turned on or off) only queues each other CPU's cache flush, so until it runs the
old index names another entry or none. It shows early in boot, while drivers attach, as one of:

- a synchronous external abort on an MMIO or ECAM read (`esr 0x96000010`);
- `iotlb_to_section: Assertion 'section_index < d->map.sections_nb' failed`;
- an assertion in another device, such as `msix_table_mmio_write`.

It is not a kernel defect: FreeBSD attaches one device at a time, while this kernel attaches in
parallel. QEMU 11.0 and later keep a pointer to the entry, which removes the race. Only TCG is
affected (x86_64 under KVM is not). Turning a function's decoding on before first reset keeps the map
changing less.

### 7.2 Open

- `rw_waiting_writer_goes_before_late_readers` failed once ("a late reader came before the writer")
  under `-accel tcg,thread=single`. Not explained; the test gives its writer 400 ms to sleep.
- `nvme0: attach failed: Device("controller fatal status")` seen in the aarch64 case under QEMU 10.2
  only. The race in §7.1 could explain it; a defect in `nvme` is not ruled out. QEMU's
  `pci_nvme_err_*` trace events would say why.
