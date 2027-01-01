# Roadmap

Status: partly built

This says what AbyssBSD has, what is designed and not yet built, and what is open. The design of each
subsystem is in its own document. Goals and the v1.0 success criteria are in [vision](vision.md).

## 1. How work is gated

- Work is grouped in phases and milestones (§9) with exit criteria. An item is done when its exit passes
  on **both AMD64 and ARM64**, not when the code is written.
- **Performance:** every component a suite measures is, overall, no more than 2% slower than stock
  FreeBSD 15.2 on the same machine and configuration. See [performance](../dev/performance.md). Results
  measured against 15.1 are not comparable with results against 15.2.
- **QEMU first:** a change runs under QEMU (and bhyve on amd64) before it touches a physical machine.
- Full CI, kyua and the performance gates run at milestone exits. Between them, targeted tests run.
- Inside a milestone, the largest gap comes first.

## 2. Releases

### 2.1 v1.0: complete

FreeBSD's `base.txz` runs multi-user from UFS2 on NVMe, in QEMU, bhyve and on a physical AMD64 machine,
with `sshd` and `pkg`. AbyssBSD builds itself on amd64. kyua passes at 98.6% (amd64) and 99.1% (arm64)
of FreeBSD's passes in supported subsystems, with every failure listed. Every `unsafe` block is
documented and reviewed. Every performance component passes in bhyve and on the X870E.

v1.0's scope was: self-hosting; swap, page queues and the out-of-memory kill; UFS2 SU+J and the unclean-boot
path; speculation mitigations to FreeBSD's defaults; the `unsafe` review and known-defect list; triage of
every kyua failure; the performance gates, with every component within 1.02 and no exceptions; and an
installation guide, a supported-hardware list and the deviations list.

v1.0 did not include physical ARM64 exit runs or arm64 self-hosting on the board. These are left to
Release 2 or later: x86 IOMMUs, the SC8280XP's SMMUv2 beyond its audio DSP, CPU idle states, Intel HWP, SCMI over PCC,
suspend, runtime power management, installed manuals, and M-U.

### 2.2 Release 2: scope

Release 2 makes AbyssBSD a system a person can install and use at a desktop.

| Item | State | Design |
|---|---|---|
| Graphics (M-G) | partly built (§3, §4) | [graphics](../graphics/overview.md) |
| OpenZFS (M-Z), including a ZFS root | built; speed and small items open | [ZFS](../storage/zfs.md) |
| Sound, stages A0 to A6 | built except a few outputs | [audio](../devices/audio.md) |
| A choice of desktops: **Otorongo**, **Sway**, or **none** | Otorongo runs; Sway installs and runs in QEMU, no run on a graphics card yet | §2.3 |
| An installer on a live medium, both architectures | built; release-candidate work left | [installer](../system/installer.md) |
| Eight behaviors matching FreeBSD's: jail addresses, `nice`, four resource limits, swapping of shared memory, swap reservation and `vm.overcommit`, swap in the out-of-memory kill, kernel text dumps, hardware breakpoints | built | [processes](../kernel/processes.md), [memory](../kernel/memory.md), [dumps](../kernel/dumps.md) |
| `pf` with NAT, `vlan`, `lagg`, `gif`, `wg`, bridge spanning tree, GELI | built | [pf](../net/pf.md), [interfaces](../net/interfaces.md), [networking](../net/networking.md) |
| FUSE (`fusefs`) | built | [fusefs](../storage/fusefs.md) |
| Loadable modules: the GPU drivers, ZFS and `pf` are not in the kernel | built | [modules](../drivers/modules.md) |
| Readiness for FreeBSD's packaged base system (`pkgbase`) | built; publishing our repository is deferred (§4.2) | [pkgbase](../designs/pkgbase.md) |
| Three more machines (§6), best effort | partly built | [platforms](../hardware/platforms.md) |
| RV64 (Phase 12) | runs in QEMU; the board is not started | §4.3 |

Rules for the release:

- FreeBSD 15.x and 16.0 are both installed and upgraded. The ABI is 15.x until 16.0-RELEASE
  ([compatibility](compatibility.md)).
- CPU idle states, a battery driver, Wi-Fi, Bluetooth, printing, camera, suspend and media engines
  (display-block video codecs, the CIX VPU, FastRPC) are not in it. Windows games are Release 3 or later.
- Scoria ([desktop design](../designs/desktop-scoria.md)) is deferred indefinitely.
- M-U is not in it.

### 2.3 The desktops

**Otorongo** is a Mac OS X 10.2 work-alike in Swift: AppKit and CoreGraphics, a Wayland window server on
wlroots, a shell (menu bar, Dock, file manager), settings, its own login window and greeter, and a bridge
for GTK, Qt and Firefox. It lives in `desktop/otorongo/`, with its own documents and `CLAUDE.md`.

- It uses its own Swift runtime package on both architectures, not `lang/swift6`
  ([Swift](../system/swift.md)).
- Foreign applications run in jails, with per-application grants (designed, not built).
- It ships Disk Utility, System Profiler (partly built), Console, Network Utility, Key Caps, Stickies,
  Grab and a Universal Access pane. It has no Energy Saver pane and no Wi-Fi join.
- Qt applications have no menu bar in Release 2.

**Sway** is a profile: stock FreeBSD packages (`sway`, `waybar`, `fuzzel`, `mako` or `swaync`, `swaylock`,
`swayidle`, `foot`, `grim`, `seatd` and so on) with configuration files kept in this repository. It does
not use `ly`; the session starts from a login on the console. The design is in [sway](../designs/sway.md).

### 2.4 Release 2 exit criteria

| Item | Exit |
|---|---|
| Graphics | Each step's exit in [graphics](../graphics/overview.md): a capture of Sway from stock packages. M-G.5 may use patched `libdrm` and Mesa packages |
| ZFS | The ZFS tests of FreeBSD's kyua suite are triaged; pools move both ways with FreeBSD; a ZFS root boots; the ZFS component passes the gate (it is at 1.017 against 1.02) |
| Desktop | Installed with the Otorongo choice, on both architectures in QEMU and on metal (X870E and Orange Pi 6 Plus): login window, login, file manager, text editor, terminal, Firefox, and the acceptance checklist in `desktop/otorongo/docs/overview/roadmap.md` §1.1 |
| Sway | A new user logs in and has terminal, browser, bar, launcher, notifications, screen lock, screenshot and recording with sound, accelerated on the X870E. The same profile runs on FreeBSD with `drm-kmod`; differences are listed |
| Installer | Each layout installs in QEMU on both architectures and on the X870E's second NVMe, and boots to the chosen desktop's login |
| Matching behaviors, networking | Their kyua cases pass or are listed; the components they touch still pass, the network one with `pf` loaded and not |
| `pkgbase` | Install from packages, upgrade the base with `pkg`, reboot into AbyssBSD's kernel, in QEMU on both architectures |
| Modules | No kernel carries the GPU drivers, ZFS or `pf`; each loads as on FreeBSD |

## 3. What is built

| Area | What exists |
|---|---|
| Boot | Own UEFI loader and kernel on x86_64 and aarch64, and on riscv64 in QEMU; KASLR, ACPI only, UFS2 and ZFS roots, GELI, `nextboot`, persistent log on the ESP |
| Core | SMP, preemptive scheduler, buddy and slab allocators, witness, epochs, FP/SIMD with SVE, IPIs and TLB shootdown |
| ISA seam | `hal` contracts for page tables, trap frame, user traps, user memory and floating point, clocks and interrupt controllers ([ISA seam](../kernel/isa-seam.md)) |
| Memory | VM objects, copy-on-write, mmap, page daemon, laundry, swap, out-of-memory kill, kernel zone, `kmem` arena |
| Processes | FreeBSD multi-user: `rtld`, `libthr` and umtx, kqueue, ptys, jails, Capsicum, process descriptors, ptrace with hardware breakpoints, POSIX and System V IPC, AIO |
| Storage | NVMe, AHCI, virtio-blk, USB mass storage, SD cards; CAM, GEOM classes for disks, partitions, labels, `md` and GELI; UFS2 with SU+J, tmpfs, devfs, msdosfs, nullfs, fdescfs, cd9660, `fusefs`; OpenZFS 2.4.4 as `zfs.ko` |
| Networking | TCP, UDP, IPv4 and IPv6, kernel TLS, netlink, VNET jails, `pf`, `vlan`, `lagg`, `gif`, `wg`, bridge with spanning tree; virtio-net, `igc`, `re`, `rge`, `bge`, `tcx` |
| Devices | PCIe, AML interpreter, Arm SMMUv3, xHCI, hubs, HID, mass storage, virtio-input, virtual terminals, evdev |
| Sound | The engine, `/dev/dsp` and mixers, a native stream interface, HD Audio (PCI and the Sky1's), USB audio, aggregate devices, `snd_dummy` |
| Graphics | DRM core, synchronization objects, dma-buf, `gop-kms`, virtio-gpu (2D and Venus), Sky1 display and `panthor`, AMD RDNA2 (Radeon 610M and RX 6750 XT: display, OpenGL, video modes, reset), Southern Islands (engines, render node, display, modes, power), Intel UHD 630 |
| Robustness | Kernel text dumps, hardening with page table isolation on Intel processors open to Meltdown, `unsafe` review with a digest check, a model checker for lock-free code (`tools/modelcheck`) |
| Self-hosting | amd64 builds itself with the pinned toolchain from `rustup-init` |
| Userland | Installer and live medium, the base system and our kernel as packages, Otorongo and the Sway desktop on both architectures, Swift 6 toolchain and runtime for aarch64 |

Physical machines that run it: X870E, Orange Pi 6 Plus, Dell OptiPlex 3060 Micro, Mac Pro (Late 2013),
Radxa Dragon Q8B, and the Z690-A build server.

## 4. Designed, not built

### 4.1 Release 2 work left

- **Graphics:** M-G.1's exit on both reference machines; M-G.3 on KVM hardware; M-G.5 with shipped
  packages (patched `libdrm` in `ports/graphics/libdrm`; Mesa with `panvk`); M-G.6's Vulkan capture; the
  Mac Pro's comparison with stock.
- **Desktop:** Sway's runs on graphics cards ([sway](../designs/sway.md)); jail confinement; the remaining applications of §2.3; accessibility;
  `mac_priority` (unprivileged real-time threads, which needs a real-time CPU budget and so a decision on
  `RLIMIT_RTTIME`).
- **Installer:** the release-candidate work in [installer](../system/installer.md).
- **Installer, later:** a hardware probe report on the live medium that gates the install; software groups
  as data (under 1.5 GB, at most 3 GB); updates through a boot environment that reverts unless confirmed at
  login; rescue on disk.
- **Otorongo, system integration:** a login that switches accounts on an installed multi-user system;
  Setup Assistant at an account's first login; settings that are saved but not applied; per-application
  volume; display topology, sleep and variable refresh; the Wayland protocols it lacks (tearing control,
  shortcuts inhibit, toplevel icon, security context, pointer gestures); update and software panes; a
  `.desktop` to `.app` hook; a clean-jail `pkg install` of the desktop.
- **Sound:** `hw.snd.follow_default`, and a `SNDCTL_DSP_GETODELAY` that includes the whole path's delay
  ([audio](../devices/audio.md)).
- **FUSE:** a run with real servers from packages (`fusefs-ext2`, `fusefs-sshfs`), and its speed against FreeBSD
  ([fusefs](../storage/fusefs.md)).
- **Package signing and hosting, deferred:** the tools are built and tested; the owner's offline RSA key and the first
  publication on GitHub Releases are left ([pkgbase](../designs/pkgbase.md) §7 has the steps).
- **Firmware:** shipped as plain-file packages with their licence files. The Radxa Iris firmware is left out.
- **Phase-end gates:** network (jail addresses, `pf`), scheduler (`nice`), VM (overcommit), ZFS, sound
  and modules, plus a complete performance series against 15.2 on every machine.

### 4.2 The packaged base system

From FreeBSD 16.0 the base system is installed as packages, and FreeBSD's kernel package owns `/boot/kernel`. The design,
and what of it is built, is in [pkgbase](../designs/pkgbase.md). Our kernel has its own directory,
`/boot/kernel.ABYSSBSD`; our kernel and loader are packages; the test root and the installer are made from packages, and
every layout installs in QEMU on both architectures. `pkg` upgrades the whole base from 15.1 to 15.2 on a running system, with
UFS and ZFS roots on both architectures, the ZFS ones with FreeBSD's kernel package installed, and our kernel starts again. `freebsd-update`
puts FreeBSD's patched kernel in `/boot/kernel` and leaves ours alone.

Left: the key and the first publication of our repository (deferred; [pkgbase](../designs/pkgbase.md) §7), an install from packages on
real hardware, and a trial of 16.0's packages. An install made before the kernel had its own directory still needs the care that
[the installer's document](../system/installer.md) describes.

### 4.3 Phase 12: RV64

Built, in QEMU's `virt` machine with ACPI:

- `arch/riscv64` and its half of the loader: S-mode entry from UEFI; Sv39, with Sv48 chosen at boot where
  the machine allows it (the reference board's firmware needs Sv39); traps; SBI (timer, IPI, HSM, SRST);
  the AIA interrupt controllers, all found through ACPI (RHCT, MADT). One kernel virtual layout serves
  both paging modes ([architecture](architecture.md) §4).
- Every architecture contract ([architecture contracts](../kernel/isa-seam.md)), and `lib/base/abi` for
  FreeBSD riscv64 (layouts, signal frames, `ecall` with `t0` and `a0..a7`).
- FreeBSD riscv64 `base.txz` multi-user, in both paging modes (`riscv64-multiuser` and
  `riscv64-multiuser-sv39`).

Not built: the V extension, address space identifiers, the PLIC and other controllers older than AIA,
packages and the installer for RV64 (FreeBSD publishes no riscv64 packages).

Left:

- The Banana Pi BPI-SM10 (SpacemiT K3): save the SPI NOR and U-Boot environment first; port
  SpacemiT's edk2 for UEFI and ACPI; NVMe boot; RPMI provider; platform description entries. If the
  firmware does not work, the board is Tier 2 and the exit is QEMU's alone.
- A performance rule for a board FreeBSD does not run on.
- No graphics or desktop is proposed for RV64.

See [platforms](../hardware/platforms.md).

### 4.4 Later designs

| Design | Document |
|---|---|
| bhyve-compatible hypervisor | [bhyve](../designs/bhyve.md) |
| Linux binary compatibility | [Linuxulator](../designs/linuxulator.md) |
| macOS personality | [darwin](../designs/darwin.md) |
| Windows games | [Windows games](../designs/windows-games.md) |
| Installed manuals | [manuals](../designs/manuals.md) |
| The Scoria desktop | [desktop-scoria](../designs/desktop-scoria.md) |

**M-U, userland:** decide which base components to reimplement in Rust (init and rc, a FreeBSD-ABI libc,
core utilities, the package tools), keeping binary compatibility so stock and new parts mix.

## 5. Open items

Behavior differences are in [deviations](deviations.md). This table is work and defects.

| Area | Open |
|---|---|
| Block I/O | Disk requests are not sorted by block (FreeBSD's `bioq_disksort`); a read behind a full queue on a slow USB stick waits seconds |
| Memory | Partial unmaps and shared memory are not charged as FreeBSD does; files and tmpfs have no reservations; no wired file mappings or `md` swap backing. A small request that finds no memory for half a minute panics where `M_WAITOK` waits. A heap panic under extreme swap pressure is possible; the aarch64 shared-memory swap test has not run. |
| Missing interfaces | File handles (`getfh`, `fhopen`) of files on UFS, ZFS, msdosfs and cd9660; inotify through nullfs; `EVFILT_JAILDESC`; IP options set by a program or met by a router are not honored; `netstat` does not show a driver's `oerrors`; see [deviations](deviations.md) |
| Networking on hardware | `vlan`, `lagg`, `gif`, `wg` and bridge spanning tree have run in virtual machines only; `wg` under overload; spanning tree against another maker's switch ([interfaces](../net/interfaces.md)) |
| Modules | Detecting a module's symbol needs for the witness; a module allocation ledger; other drivers as modules; kernel address placement; firmware packaging; revoking GPU files at unload; ACPI device matching has not run on the board ([modules](../drivers/modules.md)) |
| Scheduler | There is no periodic load balancing (ULE's `sched_balance`), only stealing when idle |
| Performance leads | X870E: `syscall.getpid` runs at one of two levels per boot; tmpfs create, rename and unlink slow down while UFS writes back. bhyve: `wakeup` follows which of two levels FreeBSD takes, so its pass is weak evidence. Older board diagnostics inside passing components: loopback `tcp.rr` and `tcp.lo.s4`, `pty.raw`, `thr.rwlock.t2`, contended `mtx` and write locks, `kevent.pipe1000` after `p5`. bhyve: `thr.sem.pingpong` and `thr.cond.pingpong` take about 3.2 µs instead of 2.0 and 2.6 in some boots |
| Performance | `fs.suj.par_create` (about 3 times FreeBSD) and `swap.in` (1.3 to 1.8 times); neither gates. Orange Pi: `tlb` 1.04, contended locks on the little cores (`mtx` 1.25), `proc.exec` 1.16 to 1.22 and page faults, which 64 KiB runs and reservations slow by a sixth to a half, loopback TCP, and little-core code layout, where time swings 15 to 60% with link order (compare instruction counts). TCP over `epair` in 1500-byte packets takes 2.5 times FreeBSD's time |
| ZFS | Speed: `fsync` 1.27, create 1.24, warm sequential read 1.20, extract 1.11, readdir and random read 1.13, unlink 1.10. One unexplained X870E reset on unmount or export after a large copy. Stale snapshot name after rename; cipher and HMAC state not wiped; no `zfs.mount_snapshot` jail parameter; `ETXTBSY` on setting an attribute through `..`; over-quota writes leave pages dirty; a read-only export can answer `EBUSY`; mount-point rename `EBUSY` against `EXDEV`; ACL `who=0`; a 16 MiB extended-attribute cap; the last reference may drop on the sync thread. No pjdfstest or full CI on aarch64 since the speed work. See [ZFS](../storage/zfs.md) |
| Sound | On hardware: DisplayPort sound on the Dell, across chip resets on both AMD cards, and across plugging on the D700; the Mac Pro's jacks; the Z690-A's rear jacks and inputs, and whether its front headphone jack reports a plug; DisplayPort sound and its jack sensing on the Sky1; an internal speaker on the Orange Pi's connector, which must go quiet for headphones; raw MIDI (test with a USB MIDI keyboard); idle power; HD Audio polls instead of using interrupts, plays 48 kHz 16-bit stereo and has no `polling` or `pindump`; `uaudio` lacks capture latency compensation, `bDelay`, the feature-unit mixer, 24-bit, rate changes and UAC2; mix, record and CPU benchmarks need a paced device, and `snd.ctl` at 1.18 is unexplained; the Mac Pro's CS4208 needs GPIO0 driven high for its speaker amplifier; no real-time priority for unprivileged threads |
| Graphics, general | Asynchronous flips, variable refresh. A late-flip benchmark under load as a gate. Venus: no `CLOCK_MONOTONIC_RAW`, which two Vulkan conformance cases want; explicit sync needs a patch to the wlroots port |
| Radeon | Why a clock change under the first load hangs a shader core (the clock is held at its maximum); half speed after a reset of the whole chip; SCDC; modes beyond the 1080p60 watermark model, interlaced and above 148.5 MHz; hotplug on other connectors; scan-out of buffers other than the firmware's; compute preemption and wave-kill recovery; the first output enable after a disable fails (AMD and Sky1) |
| Orange Pi graphics | a possible reboot under Sway; witness violations and grant leaks at reboot; the display link relight path has never run; unloading `linlondp` leaks the 7 MiB console framebuffer and answers no unplug |
| Machines | Orange Pi: `nvme0` fatal status at boot seen once; xHCI first-transfer timeouts; the board sometimes does not return from a reboot (deviations). X870E: USB port 11 fails enumeration at boot (not compared with stock); other RTL8125 revisions untested on hardware |
| Desktop | See [desktop open items](desktop-open-items.md) and `desktop/otorongo/docs/` |
| Tools | `cargo xtask deploy` knows only a UFS `abyssroot`, so a ZFS-root install takes a copied kernel. Exports used only by modules break only in release builds, and no check covers it. Image builds need FreeBSD's source tree for its test programs, so they do not run on AbyssBSD; the loader's PE time stamp differs between builds |
| Tests | QEMU 11.1.3 or later is needed (10.1 and 10.2 race); the `aarch64-el2` boot case times out now and then |
| Hardware | SMMUv2 for the Radxa; x86 VT-d and AMD-Vi with interrupt remapping, ATS and PASIDs come after Release 2 ([IOMMU](../drivers/iommu.md)) |

## 6. The three Release 2 machines

Best effort: none holds back the release. The aim for each is multi-user from its console, `fsx` and
`fsck_ffs`, and its device tree compared with FreeBSD's `devinfo`. Correctness only, no performance gate.

| Machine | State | Needed |
|---|---|---|
| Radxa Dragon Q8B (arm64, SC8280XP) | Multi-user from a USB stick: serial, display, USB-A, NVMe (read, never written), Ethernet (`tcx`, run at 1 Gb/s), SD cards, pins, temperatures, CPU frequency, the clock, the audio DSP and its fan control, the headphone jack ([firmware and booting](../hardware/radxa-dragon-q8b/firmware-acpi-boot.md)). Read the board's `lessons.md` first | Recording, power and clock votes, SMMUv2 for other devices than the audio DSP. Display and GPU (`msm`) are not in Release 2's list |
| Mac Pro, Late 2013 (amd64) | Multi-user from a USB disk, `bge`, fan policy, both FirePro D700s, one with the monitor and Sway, recovery from a hung GPU, the speaker and DisplayPort sound ([Mac Pro](../hardware/macpro.md)) | The comparison with stock, the rest of the MP exit |
| Dell OptiPlex 3060 Micro (amd64) | Installed on its SSD: `re`, SATA in RAID mode, sensors, TPM, WMI, sound, and the UHD 630 | By hand: DisplayPort, a second monitor, an adaptor. |

Real installs are approved only for the X870E's second NVMe, chosen by serial number.

## 7. After Release 2, or not planned

UFS1, `ipf`. Wi-Fi, NFS, DTrace, security auditing, a kernel debugger, UFS snapshots and background
`fsck`, `gmirror` and `gstripe` and other GEOM classes, writing BSD disklabels, IPsec, SCTP, netgraph and
`ipfw` come after Release 2 if at all. Drivers are not ported from Linux or through LinuxKPI
([vision](vision.md)).

## 8. Risks

| Risk | Mitigation |
|---|---|
| AML correctness on real firmware | A corpus of ACPI dumps, fuzzing, ACPICA-compatible `_OSI` answers |
| Breadth of the FreeBSD ABI | kyua, differential tests, logging the first use of anything unimplemented |
| VM, buffer cache and UFS2 corrupting data | Host-tested on-disk crates, `fsck_ffs` on images, crash tests |
| Weak memory ordering on ARM64 | Both architectures gate every merge; the model checker |
| Physical machines holding user data, and no serial console on the X870E | Disks chosen by serial number; persistent log, framebuffer, watchdog |

## 9. Phases and milestones

Code and commit messages cite these names. A dotted number (`P11.3`) is a step of that phase.

| Name | Scope | State |
|---|---|---|
| P0 | Workspace, `xtask`, test harness | done |
| P1 | Loader and boot to Rust on both architectures | done |
| P2 | SMP, scheduler, allocators, interrupts, time | done |
| P3 | Driver model, PCIe, AML, storage drivers | done |
| P4 | First userspace: `/rescue/sh` | done |
| P5 | VFS, tmpfs, msdosfs, UFS2 | done |
| P6 | FreeBSD multi-user | done |
| P7 | Networking | done |
| P8 | Orange Pi 6 Plus bring-up | done |
| P9 | Sky1 hardening, SMMUv3 | done |
| P10 | X870E bring-up | done |
| P11 | Self-hosting and hardening, v1.0. P11.3 swap, P11.4 SU+J, P11.5 hardening, P11.6 kyua, P11.7 performance, P11.8 arm64 self-hosting (not done), P11.9 documents | done |
| P12 | RV64 | QEMU done; the board not started |
| USB track, U.0 to U.6 | xHCI, hubs, HID, mass storage, virtual terminals | done |
| Mac Pro track, MP0 to MP6 | Multi-user on the Mac Pro | partly done |
| M-U | Userland | not started |
| M-G.1 | Graphics core and `gop-kms` | built |
| M-G.2 | Fences, buffer sharing, virtio-gpu 2D | built |
| M-G.3 | virtio-gpu 3D (Venus) | built in QEMU |
| M-G.4 | Orange Pi display | built |
| M-G.5 | Orange Pi GPU (`panthor`) | partly |
| M-G.6 | AMD RDNA2 | partly |
| M-Z, Z0 to Z5 | OpenZFS: core, file system layer, root and speed | built |
| M-ZL, L0 to L6 | [ZFS-Lite](../storage/zfs-lite.md): a ZFS in Rust for desktop pools with the Apple File System's feature set, chosen instead of OpenZFS by a loader setting | designed |
| M-D | Scoria desktop | deferred |
| A0 to A6 | Sound stages | built; a few outputs left |
| F0 to F6 | `pf` stages | done |
| I.1 to I.4 | Installer stages | built |
| N1 to N5 | `pf`; `vlan`, `lagg`, `gif`, `wg`; bridge spanning tree; GELI; FUSE | done |
| X17, X18 | DMA memory is freed only with proof the device stopped; cache type per page frame | done |
| X19, X20, X21 | Model checker; one fence completer; register access depends on power | done |
| X22 | ISA seam and `kernel` crate as real boundaries | done |
| X23, X24, X25 | Pipe end-of-file data loss; writer killed on a slow disk; slabs from single pages | done |
| B1 to B7 | Move of the baseline to FreeBSD 15.2 | done except B7, the performance series |
