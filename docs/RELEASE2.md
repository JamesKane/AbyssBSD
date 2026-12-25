# Release 2

- Status: **Scope ruled** ([ADR-0033](adr/0033-release-2-scope.md), 2026-12-08), and §13's decisions.
  Order and exits are proposals
- Date: 2026-12-08; states brought up to date 2026-12-24
- **Amended 2026-12-18** by [ADR-0041](adr/0041-otorongo-is-the-desktop.md): the desktop is Otorongo
  (ADE is deprecated, Scoria deferred), the installer is built in this repository, and the owner ruled
  Q1 to Q30 of [RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md), which lists the pending work. Where this
  document and the backlog's §1 differ, §1 wins
- Follows: v1.0 ([PHASE11.md](PHASE11.md))

Release 2 makes AbyssBSD a system a person can install and use at a desktop, and adds the third
architecture:

1. **Graphics** (ROADMAP M-G).
2. **OpenZFS** (ROADMAP M-Z).
3. **A choice of desktops**: **Otorongo** (a Mac OS X 10.2 work-alike in Swift, `desktop/otorongo/`),
   a tiling one from FreeBSD's packages (**Sway**), or **none**. The Sway profile is set up with
   configuration files and no longer approximates Scoria's design.
4. **Sound** ([AUDIO.md](AUDIO.md), all its stages).
5. **An installer**, built in this repository, with Otorongo's AppKit as its interface.
6. **RV64** (ROADMAP Phase 12). *The owner ruled on 2026-12-18 that it may move to Release 2.x.*
7. **Eight behaviors that differ from FreeBSD's** today (§7).
8. **Readiness for FreeBSD's packaged base system** (§8).
9. **Three more machines**: the Radxa Dragon Q8B, the Mac Pro (Late 2013), and a Dell OptiPlex 3060
   (§9).
10. **Firewall, networking, disk encryption and FUSE** features missing today (§10).
11. **Loadable modules** (§14, [ADR-0036](adr/0036-release-2-loadable-modules.md)).

Scoria (M-D, [ADR-0026](adr/0026-desktop-scoria.md)) is deferred indefinitely
([ADR-0041](adr/0041-otorongo-is-the-desktop.md)); its design in [DESKTOP.md](DESKTOP.md) stands as history.
Windows games (Wine and the NT personality) are Release 3 or later.

## 1. Graphics (M-G)

[GRAPHICS.md](GRAPHICS.md) §14 has the steps and their exits. Each display step exits with a capture
of Sway from stock packages. Much was built alongside v1.0; no step is recorded here as closed that
has not been checked against its exit.

| Step | State (2026-12-08, or as dated) | Left |
|---|---|---|
| M-G.1: the core, `gop-kms` | Built. Captures on `gop-kms` for both architectures (`tests/graphics/`) | Check the exit's list: both reference machines |
| M-G.2: fences, buffer sharing, `virtio-gpu` 2D | Synchronization objects, sync files and dma-buf are in `sys/drm`. The `virtio-gpu` driver shows Sway in QEMU on x86_64 and arm64 (captures in `tests/graphics/`), with the console, resizes, the hardware cursor, and buffers behind an IOMMU. igt's driver-independent tests pass on it, including the fence cases on `/dev/sw_sync`, apart from seven Linux-only or FreeBSD-refused cases | Nothing that QEMU can show |
| M-G.3: `virtio-gpu` 3D | Under way 2026-12-09, x86_64. The driver serves Venus: a render node, fenced submissions, host-visible blobs, `EXECBUFFER` with sync files and timeline syncobjs, PRIME of blobs, and the classic 3D resources of `virgl`. In QEMU 11.1.3 (`cargo xtask run --venus`) `vulkaninfo` lists the host's devices, a compute shader runs on RADV and llvmpipe through it, **Sway runs on wlroots' Vulkan renderer over Venus** (GBM on Zink; classic resources cannot cross to the Venus context because QEMU gives virglrenderer an external EGL display and so no GBM device), and `vkcube --wsi wayland` and glmark2's jellyfish on Zink over Venus draw under it (`tests/graphics/accept-x86_64-venus-sway.png`). Stock 15.1 has no Venus: tests use Mesa 26.2.2's driver built in the guest (`tests/graphics/venus/guest-mesa.sh`, one FreeBSD thread-identifier fix). The Vulkan CTS 1.4.7.1 (built from source on the build server) runs on Venus over RADV with no failures in about 55,000 passed cases across 15 groups (`tests/graphics/README.md`); it found and fixed one driver bug (fence-only `EXECBUFFER`). The same holds on aarch64 (emulated `virt`; driver and CTS built on the Orange Pi): `vulkaninfo`, Sway on the Vulkan renderer, `vkcube` and Zink draw, and 4,000 CTS cases pass (`accept-aarch64-venus-sway.png`). The CTS also ran `synchronization.*` and `synchronization2.*` in full, `memory.mapping`, `object_management` and `pipeline.monolithic` (242,507 passed; 2 calibrated-timestamp cases fail on FreeBSD's missing `CLOCK_MONOTONIC_RAW`, a Mesa portability matter) and found four more driver bugs (fence-only submissions, a full host-visible region, the control queue's size, dropped fences), all fixed. Explicit sync works in Sway once wlroots' Linux-only check is patched for FreeBSD (`tests/graphics/venus/guest-wlroots.sh`; the port needs the patch, the kernel needed none). The boot tier has `x86_64-virtio-gpu-venus` (the Venus capability set, the 512 MiB shared region and the console; skipped on a host without a Vulkan driver file or QEMU's GL device). Left: a run on KVM hardware | Hardware (Orange Pi) |
| M-G.4: the Orange Pi's display | Mode setting runs; Sway at 4K60. **Hotplug works** (2026-12-09, Acer 1680x1050): unplugging and replugging the cable sends the `DRM` `CONNECTOR` `HOTPLUG` notification, the transmitter gets its link and stream back (the console shows again), and Sway re-enables the output on the event | Backlight: skipped on this board, which has no panel (the firmware lists an eDP panel, `CIXH5040`, and a backlight, `CIXH5041`, but nothing is attached; decided 2026-12-09). A link the sink lost without the plug line moving is relit from the sink's lane status and attention pulse (as VectraOS does), but a cable pulled by hand always showed the line low, so that path has not been seen to run. After a Sway restart the display read an unmapped address twice (IOMMU translation faults) and recovered. Needs the board |
| M-G.5: the Orange Pi's GPU (`panthor`) | Sway draws with OpenGL ES on it, using a test build of `libdrm` | **Not met with stock packages**: FreeBSD's `libdrm` does not find a GPU that is not on PCI. No Vulkan driver for it in 15.1's Mesa package, but Mesa 26.2.2's `panvk` builds on the board (one include fixed for FreeBSD) and runs on `panthor`: `vkmark` headless scores about 8,400 ([MICROKERNEL-REASSESSMENT.md](MICROKERNEL-REASSESSMENT.md) 7.3). **Sharing the GPU** (2026-12-09): with more clients than the 8 command-stream group slots or 7 address spaces, a group with nothing in flight is suspended and the next client's takes its place (resumed later from its suspend buffer), and when all are busy the submission waits; ten concurrent clients all finish (five failed to start before), and 60 pixel-checked probes pass beside Sway. Priorities: high and realtime for the display master or the driver privilege, each resident group with its own CSG priority; under eight flooding clients a high client takes 0.93 s for 1,000 frames and a medium one 1.5 to 4.3 s. Not built: rotating a busy group on the 10 ms tick (07 §7.6's mid-slice rotation), so a long job holds its slot, and a low-priority client is starved by a busy medium flood (strict priority). Still open: a possible AbyssBSD reboot under Sway. Needs the board |
| M-G.6: AMD RDNA2 | On the X870E's Radeon 610M: display, video modes, and Sway with OpenGL ES; glmark2 1.08 times as fast as `drm-kmod`'s (GRAPHICS.md §16.15) | The Vulkan capture; the Z690-A's card |
| Intel UHD 630 (the OptiPlex 3060, §9; not one of M-G's steps) | Done 2026-12-24: display, OpenGL, Vulkan, video decoding ([INTEL-GPU.md](INTEL-GPU.md)) | Checks by hand, DisplayPort among them |

The desktop (§3) depends on M-G.1 for software rendering, and on M-G.6 or M-G.5 for acceleration on
a machine.

## 2. OpenZFS (M-Z)

As ROADMAP M-Z has it: the upstream portable OpenZFS code, with its operating-system layer written
in Rust, and stock `zpool` and `zfs`.

- **First, an ADR** ([ADR-0038](adr/0038-openzfs.md), accepted). It brings C into the kernel build (against ADR-0002 and ADR-0003) and
  CDDL-licensed code into the tree, under `contrib/`, built as `zfs.ko` (§14).
- **The loader must read ZFS too**, for a ZFS root: the kernel and its environments are read from
  the pool ([INSTALLER.md](INSTALLER.md) §9 decision 1, step I.2).
- **State (2026-12-21):** `zfs.ko` is upstream OpenZFS 2.4.4. Pools, volumes, encryption and a ZFS root work; the component's geometric
  mean against FreeBSD is 1.017 (gate 1.02), which the phase-end run is to confirm. Open items: [RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md) §4.
- **Exit (proposed):** the ZFS tests in FreeBSD's kyua suite are triaged as v1.0's were; a pool
  written by FreeBSD 15.1 imports and the reverse; a ZFS root boots; and a ZFS component joins the
  performance suite under [ADR-0014](adr/0014-performance-parity-per-component.md).

## 3. The desktops

The installer offers three ([ADR-0041](adr/0041-otorongo-is-the-desktop.md), the owner's ruling Q5):
**Otorongo**, **Sway**, and **none**. ADE is deprecated and Scoria deferred.

### Otorongo

A Mac OS X 10.2 (Jaguar) work-alike: AppKit and CoreGraphics in Swift, a Wayland window server on
wlroots, a shell (menu bar, Dock, file manager), settings panes, and a foreign-application bridge for
GTK, Qt and Firefox. It lives in `desktop/otorongo/` with its own build (SwiftPM) and `CLAUDE.md`.
Its state and the work it needs are in [RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md) §6.

**State (2026-12-22):** runs on this kernel on both architectures: in QEMU, on the Orange Pi 6 Plus, and installed on the
X870E, with its login window, settings and applications. The Swift runtime is a package of our own on both.

**Needs for Release 2 (rulings, 2026-12-18):** Swift 6 and a runtime package that does not depend on
`lang/swift6`, on amd64 **and** aarch64; its own login window and greeter (not `ly`); the WindowServer
on this kernel's DRM, libinput and seatd; foreign apps run in jails; Disk Utility, System Profiler, the
small utilities and accessibility with 1.0.

**Exit (proposed):** on a machine installed by §5's installer with the Otorongo choice, on both
architectures in QEMU and on metal (the X870E and the Orange Pi 6 Plus), the system boots to Otorongo's
login window, a user logs in, and runs the file manager, text editor, terminal and Firefox, with the
Jaguar checklist of `desktop/otorongo/docs/PHASE7.md` passing on that machine.

### The Sway profile

Off-the-shelf FreeBSD packages, unmodified, with a set of configuration files ("dot files") kept in
this repository and installed for a new user. It is a profile, not new programs.

| DESKTOP.md's piece | Package | Version in 15.1's amd64 repository, 2026-12-08 |
|---|---|---|
| Compositor, `scoriad` | `sway` | 1.12 |
| Bar | `waybar` | 0.15.0 |
| Launcher | `fuzzel` | 1.15.0 |
| Notifications | `mako` or `swaync` | 1.11.0, 0.12.6 |
| Lock and idle | `swaylock`, `swayidle` | 1.8.6, 1.9.1 |
| Terminal | `foot` | 1.28.0 |
| Wallpaper, outputs, night light | `swaybg`, `kanshi`, `wlsunset` | 1.2.2, 1.9.0, 0.4.0 |
| Screenshots and recording | `grim`, `slurp`, `wf-recorder`, `obs-studio` with `xdg-desktop-portal-wlr` | present |
| Clipboard history | `wl-clipboard`, `cliphist` | present |
| Games | `gamescope` | 3.13.8 |
| Seat access | `seatd` | 0.9.3 |
| Login | `ly`, **not used** (ruling Q1); the Sway session is started from Otorongo's greeter or a console, to be designed (backlog G12) | 1.4.1 |

The arm64 and riscv64 repositories have not been checked.

**What the profile does not give** (it no longer approximates Scoria, which is deferred): One configuration that reloads atomically with a timed
revert; contrast floors; windows redacted from or private to a capture; the lock and privacy
guarantees as tested requirements; a command palette of every binding; and DESKTOP.md's interaction
rules as tests. Those were Scoria's, which is deferred.

**Exit (proposed):** on a machine installed by §5's installer with the tiling choice, a new user
logs in to the profile and has a terminal, a browser, the bar, the launcher, notifications, screen lock, a screenshot and
a recording with its sound, accelerated on the X870E; the same profile runs on FreeBSD 15.1 with `drm-kmod`, and
differences are listed.

## 4. Sound

[AUDIO.md](AUDIO.md) designs one sound engine in the kernel with two faces, FreeBSD's `sound(4)` and
a native stream interface. All of its stages are in Release 2. §11 there has each stage's exit.

**State (2026-12-20):** the engine, `/dev/dsp`, mixers and the native interface are built (A0 to A3). HD Audio plays and
records on the X870E (A4, but for the Z690-A and the digital outputs), USB audio is done (A5), and the Orange Pi's
analog codec plays (A6; left: DisplayPort sound, jack sensing, raw MIDI).

| Stage | Work | Needs besides the stage before |
|---|---|---|
| **A0** | FreeBSD 15.1's behavior recorded, and the audio ADR | |
| **A1** | `lib/pcm`, the engine, the `sound(4)` face, `snd-dummy` | |
| **A2** | The HD Audio driver on the engine, in QEMU and bhyve, with the performance gate | |
| **A3** | The native face: streams, control, rerouting, taps | For the desktop's unprivileged real-time threads, `mac_priority`, which is not written |
| **A4** | Real machines: Realtek codecs and jacks on the X870E and the Z690-A, then sound over DisplayPort and HDMI | M-G.6 for the digital outputs. Idle power needs runtime power management, which v1.0 deferred |
| **A5** | USB audio (`uaudio`), aggregate devices | **Isochronous transfers in the USB 3 driver**, which no milestone has: Release 2 takes it on |
| **A6** | The Orange Pi's audio, and raw MIDI | The board |

The desktop profile needs A1 and A2 in a virtual machine and A4 on a real one. AUDIO.md's open
questions (its §12) are settled in A0's ADR.

## 5. The installer

v1.0 ships a guide of commands ([INSTALL.md](INSTALL.md)). Release 2 replaces the typing with an
installer on a medium that boots the machine to be installed.

The installer is **built in this repository** ([ADR-0041](adr/0041-otorongo-is-the-desktop.md)),
not taken from ADE (deprecated; [ADR-0039](adr/0039-installer-from-the-monorepo.md) is withdrawn on
this point). Its interface is **Otorongo's AppKit** (ruling Q2): a graphical interface, a root service
that checks the plan and carries it out, and a live medium. It installs any of §3's three choices.
The design restarts from [INSTALLER.md](INSTALLER.md), keeping the lessons of ADE's installer listed in
[RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md) §7 (the plan as a value, the safety predicate, a test that
installs and boots what it installed).

**State (2026-12-21):** built ([INSTALLER.md](INSTALLER.md) §5). The medium boots to a live session with the installer's window and installs
offline. All three layouts pass in QEMU on both architectures and were installed and booted on the X870E. The medium carries
Otorongo's packages and none for Sway. The rest waits for the release candidate (owner).

- **A live medium** built from this kernel and loader, on **both architectures** (ruling Q3). Read-only
  root over a memory file system; a development-only `sshd` that is absent by default.
- **Layouts:** UFS first, then ZFS once M-Z allows, then encrypted (`geom_eli`).
- **The same result as the guide:** FreeBSD's own layout and configuration, so FreeBSD's tools
  manage what it made.
- **Tested like the guide:** a scripted install onto an empty disk that then boots, as the
  monorepo's harness does on FreeBSD's kernel today.

The move to this repository is done (the owner's `MIGRATION-V2.md`; [ADR-0040](adr/0040-one-repository.md) is superseded). A test medium that
needs no FreeBSD partition is scoped in [ONE-REPOSITORY.md](ONE-REPOSITORY.md) §5.

**Exit (proposed):** each layout installs in QEMU on both architectures and on the X870E's second
NVMe (the owner approved no other disk), and the installed system boots to the chosen desktop's login.

## 6. RV64

ROADMAP Phase 12, unchanged: `arch/riscv64`, FreeBSD's riscv64 userland multi-user in QEMU, then
the Banana Pi BPI-SM10 ([ADR-0017](adr/0017-rv64-reference-board-bpi-sm10.md)) if its UEFI and ACPI
firmware works, and a performance rule for a board FreeBSD does not run on. It depends on none of
§1 to §5. Release 2 proposes no graphics or desktop for RV64.

## 7. Behaviors that differ today

Each was checked against the code on 2026-12-08. Their rows are in
[compat-deviations.md](compat-deviations.md), and each row goes when its item is done.

| Behavior today | Release 2 | Notes |
|---|---|---|
| ~~A jail cannot have its own `ip4.addr` or `ip6.addr`~~ (`jail_set` said unknown parameter; it needed VNET, or shared the host's addresses) | Jail addresses, with FreeBSD's rules for what a jail may bind, connect from and see | Done 2026-12-10 for TCP, UDP, bind, connect, source selection, listener lookup and `SIOCGIFCONF` (`tests/user/jailnet.c`, passes on stock FreeBSD 15.1 too), raw sockets and routing-socket interface lists too, IPv4 and IPv6. The network gate is rerun at the phase end |
| ~~`nice` values are stored but do not affect scheduling~~ **Done 2026-12-10**: `setpriority` sets each thread's nice weight in the time-sharing scheduler (nice 0 in the middle of the range, so -20 to 20 both move it), a new thread and a child take their process's value, and `tests/user/nice.c` passes on FreeBSD 15.1 and on ours | `setpriority` weighs in the time-sharing scheduler | The scheduler benchmarks are rerun with the phase-end gates (the default priority of every time-sharing thread moved by the same 20 levels) |
| ~~The socket buffer, shared mutex, pipe and swap limits are kept but not enforced~~ **Done 2026-12-10**: `RLIMIT_SBSIZE` (inet and unix sockets, at creation and `SO_SNDBUF`/`SO_RCVBUF`), `RLIMIT_PIPEBUF` (both buffers at `pipe`, falling back to a page), `RLIMIT_UMTXP` (`UMTX_SHM_CREAT`) and `RLIMIT_SWAP`, each counted per real user and read by `getrlimitusage` (`tests/user/ulimits.c`, `overcommit.c`, both passing on stock FreeBSD 15.1) | `RLIMIT_SBSIZE`, `RLIMIT_UMTXP`, `RLIMIT_PIPEBUF` and `RLIMIT_SWAP` | Needs per-user accounting |
| ~~POSIX and System V shared memory is never swapped out~~ **Done 2026-12-10**: both are swappable; `read`, `write`, `ftruncate`, `fspacectl` and the mappings read swapped pages back, and a `pwrite` that finds no memory waits for the daemon with the object let go (`tests/user/swaptest.c` kinds `shm`, `shmio`, `sysv`: 1200 MiB and 450 MiB in a 629 MiB guest, no page wrong) | Both can be paged to swap | The kernel reached those pages directly; every such access was checked |
| ~~There is no `vm.overcommit` and no swap reservation~~ **Done 2026-12-10**: `vm.overcommit` (bits 1, 2, 4), `vm.swap_reserved`, per-user `RLIMIT_SWAP` and `getrlimitusage`, charged at `mmap`, stack growth, `fork` (which can fail with `ENOMEM`) and `exec`, returned at unmap and exit (`tests/user/overcommit.c`, which passes on stock FreeBSD 15.1 too) | `swap_reserve` and `vm.overcommit` as FreeBSD's, which the swap limit above rests on | Every anonymous mapping is accounted now, so the `vm` benchmarks are rerun at the phase end |
| ~~The out-of-memory kill ranks processes by resident pages only~~ **Done 2026-12-10**: a process's size is its resident pages plus the pages of its mappings (and their shadows) that are out on swap (`AddressSpace::swapped`, `Object::swapped_pages`), counted at kill time with the map's `try_lock` | It counts what a process has on swap too | Needs swap use counted per process |
| ~~A panic prints its report and reboots; no dump is saved~~ **Done 2026-12-10**: a panic writes a text dump to a `dumpon` device (NVMe), and stock `savecore` reads it, on QEMU and on the Orange Pi ([DUMP.md](DUMP.md), `d640f834`) | Kernel text dumps, as designed and accepted: [DUMP.md](DUMP.md), [ADR-0030](adr/0030-kernel-text-dumps.md) | Left: a boot case for a panic in the middle of device shutdown; `dumpon` is not set by the rc files |
| ~~No hardware breakpoints or watchpoints for debuggers~~ **Done 2026-12-10 for amd64 and arm64**: `PT_GETDBREGS` and `PT_SETDBREGS` set a thread's debug registers, which the scheduler loads as the thread is switched in; a hit stops the debugger with `SIGTRAP`; `exec` clears them; `tests/user/ptrace.c` passes on FreeBSD 15.1 and on ours | `PT_GETDBREGS` and `PT_SETDBREGS`, with the debug registers switched between threads | RV64 comes with Phase 12 |

**Exit (proposed):** each behaves as FreeBSD 15.1 does, shown by its kyua cases, and the
performance components it touches still pass.

## 8. The packaged base system (`pkgbase`)

From FreeBSD 16.0 the base system comes as packages, and its installer installs it no other way.
15.x is the last release series with the old distribution sets, supported until December 2029
([FreeBSD Foundation](https://freebsdfoundation.org/blog/pkgbase-a-new-way-to-install-update-and-manage-freebsd/),
read 2026-12-08). The post expects `freebsd-update` to remain, driving `pkg`, and lists custom
kernels with a prebuilt userland among the work not finished.

15.1 already has the packages: its `FreeBSD-base` repository is defined and disabled, and holds
`FreeBSD-kernel-generic` and `FreeBSD-bootloader` among some 500 packages (seen 2026-12-08).

**The hazard.** AbyssBSD is FreeBSD's base with our kernel in place of FreeBSD's. On a packaged
install the kernel is a package's file, so an ordinary `pkg upgrade` would put FreeBSD's kernel at
`/boot/kernel/kernel`, where our loader reads it. The v1.0 install is not packaged, so `pkg` leaves
it alone.

Release 2 needs:

- **Our kernel and loader as packages**, from a repository of our own, standing where FreeBSD's
  two stand, so that upgrading the base never replaces them.
- **The installer (§5) installs the base from packages.** FreeBSD's `bsdinstall` has a `pkgbase`
  step already.
- **Images and tests built from packages.** `cargo xtask` makes every root from `base.txz` today
  (`fetch-base`).
- **Upgrading the base on a running AbyssBSD** works and is tested: `pkg` replacing the C library,
  the runtime and files with system flags.
- **`freebsd-update` checked.** What it does to an AbyssBSD install, packaged or not, has not been
  tried. This one concerns v1.0 installs too.

**Exit (proposed):** an install from packages, a base upgrade by `pkg`, and a reboot into
AbyssBSD's kernel, in QEMU on both architectures.

## 9. Three more machines

State on 2026-12-24: the Mac Pro and the OptiPlex run AbyssBSD from USB media, and the Radxa has not booted it.

| Machine | Where it stands | What it needs |
|---|---|---|
| **Radxa Dragon Q8B** (arm64, Qualcomm SC8280XP) | FreeBSD runs on it under ACPI in the sibling project, whose board notes are the ground truth (read `lessons.md` first). The SoC's specifications are written ([HARDWARE.md](HARDWARE.md) §2, §3) | Its serial port, pins, firmware calls, power and clock votes, CPU frequency and sensors, in place of Windows' power driver; the SMMUv2 that Qualcomm's hypervisor polices, which v1.0 deferred; its 2.5 GbE (`tc956x`). Display and GPU are further drivers (`msm`), not yet in §1 |
| **Mac Pro (Late 2013)** (amd64) | Runs multi-user from a USB disk since 2026-12-23, with its network (`bge`) and the fan policy (`asmc`). A 30-minute full processor load passes with the machine in the open; in a shelf the platform limit ended it. Power management of one of its two FirePro D700 cards works ([MACPRO.md](MACPRO.md), [GRAPHICS.md](GRAPHICS.md) §18) | Display and drawing on the D700s; until then it draws in software. The second card. The rest of the track's exit |
| **Dell OptiPlex 3060 Micro** (amd64, Intel) | Runs multi-user from the USB stick since 2026-12-16; ground truth in [`tests/corpus/opt3060/`](../tests/corpus/opt3060/README.md). Drivers for its Ethernet (`re`), SSD (SATA in RAID mode; read, never written), processor clock, temperature sensor, SMBus, TPM and WMI. Its UHD 630 has a native driver since 2026-12-24, as fast as `drm-kmod` ([INTEL-GPU.md](INTEL-GPU.md)) | By hand at the machine: a DisplayPort monitor, a second monitor, an adaptor, a cable pulled and put back. An install, which the owner has not approved (ruling Q20), and with it writing to the SSD; `fsx`, `fsck_ffs` and the `devinfo` comparison |

**Best effort on all three** (owner, 2026-12-08): none of them holds back the release. The aim for
each is the Mac Pro track's: multi-user from its console, `fsx` and `fsck_ffs`, and the device tree
against FreeBSD's `devinfo`. Correctness only, no performance gate (Tier 2,
[HARDWARE.md](HARDWARE.md) §2). The release records how far each got.

## 10. Missing features

None of these existed on 2026-12-08; what has been done since is marked. The split between releases is the owner's
(2026-12-08).

### In Release 2

| Feature | Why now | Notes |
|---|---|---|
| ~~**`pf`, with NAT**~~ **Done 2026-12-23** ([PF.md](PF.md)) | An installed machine on a real network wants a firewall; jails and virtual machines want NAT | FreeBSD's `pfctl` unmodified. The largest item here |
| ~~**`vlan`, `lagg`, `gif`, `wg`**~~ **Done 2026-12-24** | Ordinary network setups; `wg` is the VPN people use | Each a cloned interface that `ifconfig` already knows. Their design, and what is open: [NET-INTERFACES.md](NET-INTERFACES.md) |
| ~~**Bridge spanning tree**~~ **Done 2026-12-25** | Small, and `bridge` is there | [NETWORKING.md](NETWORKING.md) §5.5 |
| ~~**GELI**~~ **Done 2026-12-20** for the installer (left: INSTALLER.md §3.4) | The installer's encrypted layout (§5) needs it | Before that layout; the loader must unlock it too |
| **FUSE** (`fusefs`) | Some desktop software and removable-media file systems use it | |
| Sound (§4) and kernel dumps (§7) | In their own sections | |

### After Release 2

| Feature | Why later |
|---|---|
| Wi-Fi | A wireless stack and each chip's driver: a project the size of one of the sections above. FreeBSD's current Intel driver goes through LinuxKPI, which this project does not take |
| Suspend and resume | Every driver has to take part. No Release 2 machine is a laptop |
| NFS, client and server | A large stack of its own (RPC and NFSv4) |
| DTrace | CDDL code, like OpenZFS: worth doing once M-Z has settled how that is hosted |
| Security auditing, a kernel debugger | Useful, and nothing in Release 2 depends on them. Dumps come first |
| UFS snapshots and background `fsck` | ZFS gives snapshots in Release 2 |
| `gmirror`, `gstripe` and the other GEOM classes; writing BSD disklabels | ZFS mirrors and stripes |
| IPsec, SCTP, netgraph, `ipfw` | Each on its own merits ([VISION.md](VISION.md)); `pf` is the one firewall for now |

### Not planned

UFS1 (FreeBSD has made UFS2 for twenty years) and `ipf`.

**Exit (proposed) for §10's Release 2 items:** FreeBSD's kyua cases for each pass or are listed, and
the network component still passes with `pf` loaded and without.

## 11. Order

```
v1.0 ─┬─► M-G (rest) ──────────┬─► desktop profile ─► installer: UFS ──► ZFS ──► encrypted ─┐
      ├─► sound: A0 ─► A1 ─► A2┘                                        ▲                   ├─► Release 2
      │                        └─► A3 ─► A4 ─► A5, A6                   │                   │
      ├─► M-Z: ADR, kernel ──► loader ZFS ──────────────────────────────┘                   │
      └─► RV64 (P12) ───────────────────────────────────────────────────────────────────────┘
```

§7's and §10's items stand alone and can go in any order, except that GELI comes before the
installer's encrypted layout.

The installer's UFS layout needs only the desktop profile, so it need not wait for M-Z. Sound does
not wait for graphics until A4's digital outputs.

## 12. Hardware it depends on

- **Orange Pi 6 Plus:** M-G.4's and M-G.5's exits, and the rest of sound's A6. The owner is asked before each use.
- **Z690-A:** M-G.6's second card, and sound's A4. It is also the build server, so running AbyssBSD on it stops CI.
- **Banana Pi BPI-SM10:** RV64's board, not yet arrived.
- **Radxa Dragon Q8B, Mac Pro, OptiPlex 3060:** §9. The Mac Pro is shared with the sibling
  project's work.

## 13. Decisions

The owner, 2026-12-08.

1. **Compositor:** Sway for the tiling desktop; Otorongo brings its own (amended 2026-12-18, ADR-0041;
   2026-12-14, ADR-0039, is withdrawn on ADE).
2. **Installer:** built in this repository, graphical, with Otorongo's AppKit (§5; amended 2026-12-18,
   ADR-0041, ruling Q2). It was "our own, in text", then "the monorepo's".
3. **Login:** Otorongo's login window and greeter (ruling Q1, 2026-12-18). `ly` is not used.
4. **CPU idle states and a battery driver:** neither is in Release 2.
5. **Scoria:** deferred indefinitely (ADR-0041). The Sway profile serves that user class.
6. **FreeBSD:** be able to install and upgrade 15.x and 16.0, and gate on whichever is released when
   §5 starts. ([ADR-0004](adr/0004-abi-target.md) holds the ABI at 15.x until 16.0-RELEASE.)
   The baseline is 15.2 since 2026-12-17 ([BASELINE-15.2.md](BASELINE-15.2.md)); its performance runs are left.
7. **The three machines (§9):** best effort on all.
8. **Missing features:** §10's split.

## 14. Loadable modules

Ruled 2026-12-12 ([ADR-0036](adr/0036-release-2-loadable-modules.md)). The GPU drivers, OpenZFS and
`pf` are in memory only where they are used ([MODULES.md](MODULES.md) §10). All three are modules since 2026-12-23:

- §2: OpenZFS is `zfs.ko`, and the loader preloads it for a ZFS root.
- §10: `pf` is written as a module.
- §11: the boundary spike comes before the OpenZFS ADR.

**Exit (proposed):** neither kernel carries the GPU drivers, ZFS or `pf`; each loads as on FreeBSD;
and the performance components they touch still pass.

Added 2026-12-18 (the owner; details in [RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md) §1):

9. **Desktop choices:** Otorongo, Sway, or none. Otorongo ships on amd64 and aarch64, with a Swift
   runtime that does not depend on `lang/swift6`.
10. **Exit evidence for the desktop:** metal on both the X870E and the Orange Pi 6 Plus.
11. **RV64:** may move to Release 2.x. **Windows games:** Release 3 or later.
12. **M-G.5:** ship patched Mesa and libdrm packages.
13. **Out of Release 2:** Wi-Fi, Bluetooth, printing, camera and suspend; media engines; the Energy Saver
    pane. **In:** jails for foreign applications; Disk Utility, System Profiler, small utilities and
    accessibility in Otorongo.
