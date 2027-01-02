# AbyssBSD

**AbyssBSD** is a FreeBSD-compatible operating system kernel written from scratch in Rust for
modern 64-bit UEFI/ACPI hardware. It keeps FreeBSD's proven architecture and stable userland ABI,
drops thirty years of legacy hardware and compatibility baggage, and uses Rust's ownership and
type system to rule out whole classes of kernel bugs.

Unmodified FreeBSD 15.x binaries run directly on AbyssBSD—giving it a complete base system, package
ecosystem, and differential test oracle from day one—while every kernel subsystem (virtual memory,
ULE-style SMP scheduling, ACPI and AML interpreter, device framework, PCIe/MSI-X, NVMe/AHCI/xHCI,
VFS, UFS2 with soft updates, networking, and `pf`) is built in-house on stable Rust with **zero external
crate dependencies** (`core` and `alloc` only). The one exception is ZFS, which is upstream OpenZFS in a
loadable module ([zfs.md §2](docs/storage/zfs.md)). AMD64 (`x86_64`) and ARM64 (`aarch64`) are developed side
by side as first-class targets, and every phase is gated on coming within 2% of stock FreeBSD's
performance on the same hardware, or beating it. On top of it runs Otorongo, a Mac OS X 10.2 work-alike
desktop in Swift on Wayland, as FreeBSD userland. RV64 runs in QEMU, and a Rust userland comes later ([roadmap](docs/overview/roadmap.md)).

## Layout

| Path | What |
|---|---|
| `kernel/`, `sys/`, `drivers/`, `arch/`, `boot/`, `lib/`, `modules/`, `platform/`, `tests/` | The kernel, loader, drivers and modules (Rust, one Cargo workspace) |
| `xtask/`, `tools/` | `cargo xtask ...`: build, test, perf, images, deploy |
| `docs/` | What is built and what is designed; `docs/hardware/` holds the machine and board facts |
| `desktop/otorongo/` | [Otorongo](https://github.com/JamesKane/Otorongo), the Mac OS X 10.2 work-alike desktop: a separate project (Swift, its own licence and rules), here as a git submodule |
| `installer/` | The Abyss Installer (Swift, over Otorongo's packages) |
| `ports/` | The poudriere overlay Release 2 needs (`graphics/libdrm`); see [ports/README.md](ports/README.md) |
| `contrib/` | Imported third-party sources, each with its licence |

The kernel and Otorongo build separately: there is no shared build file. The kernel builds without the
submodule; the installer and the desktop's packages need it (`git submodule update --init`).

## Documents

[docs/README.md](docs/README.md) indexes them all.

| Document | Purpose |
|---|---|
| [docs/overview/vision.md](docs/overview/vision.md) | Goals, non-goals, scope |
| [docs/overview/architecture.md](docs/overview/architecture.md) | Kernel structure, crate layout, boot, subsystem map |
| [docs/overview/roadmap.md](docs/overview/roadmap.md) | Releases, phases, what is built, what is open |
| [docs/overview/compatibility.md](docs/overview/compatibility.md), [deviations](docs/overview/deviations.md) | The FreeBSD userland contract and where we differ |
| [docs/dev/](docs/dev/) | [Engineering rules](docs/dev/engineering.md), [build and test](docs/dev/build-and-test.md), [performance](docs/dev/performance.md), the [`unsafe` review](docs/dev/unsafe-review.md) |
| [docs/kernel/](docs/kernel/), [docs/drivers/](docs/drivers/) | Processes, memory, hardening, dumps, architecture contracts; the driver model, writing drivers, modules, IOMMU |
| [docs/storage/](docs/storage/), [docs/net/](docs/net/) | VFS, ZFS, FUSE and the ZFS-Lite design; the network stack, interfaces and `pf` |
| [docs/devices/](docs/devices/), [docs/graphics/](docs/graphics/) | USB, input, terminals, audio and video codecs; the graphics stack and its drivers |
| [docs/system/](docs/system/) | Installing, the loader and installer, boot splash, Swift |
| [docs/hardware/](docs/hardware/) | [Requirements and driver matrix](docs/hardware/platforms.md), [supported hardware](docs/hardware/supported.md), the machines and boards |
| [docs/designs/](docs/designs/) | Designed, not built: the hypervisor, the Linux, Windows and macOS personalities, manuals, Scoria |
| [MANIFESTO.md](MANIFESTO.md) | What AbyssBSD is for and what it will not trade away |

## Status

**Release 1 (v1.0) is live** (closed 2026-12-08). Unmodified
FreeBSD 15.1 userland runs multi-user and networked on both architectures in QEMU and bhyve, on the
Orange Pi 6 Plus (CIX Sky1, ARM64) and on the Ryzen 9 7900X / X870E (AMD64), and AbyssBSD builds
itself on amd64 and boots what it built. Every phase was gated on matching or beating stock FreeBSD
15.1's performance. The phases are in [the roadmap](docs/overview/roadmap.md);
to install it, see [docs/system/installing.md](docs/system/installing.md).

**[Release 2](docs/overview/roadmap.md#2-releases) is under way.** As of 2027-01-02:

| Area | Works | Left |
|---|---|---|
| Userland | FreeBSD 15.2 is the baseline ([performance.md §2](docs/dev/performance.md)). Every component passes on the Orange Pi (2026-12-31) | A complete series against 15.2 on every machine |
| Kernel | Since v1.0: page table isolation, `SIGIO`, interrupt affinity, `devctl` suspend, resume, reset and rescan, file handles, a periodic load balancer, sorted disk queues, IPv4 options, swap reserved as FreeBSD reserves it | [Open items](docs/overview/roadmap.md#5-open-items) and [deviations](docs/overview/deviations.md) |
| Graphics | Stock Sway on the Sky1's display, the Radeon 610M and RX 6750 XT, the FirePro D700, the Intel UHD 630, the Dragon Q8B's Adreno 690 on the display its firmware set up, and `virtio-gpu` in QEMU. The Intel driver has OpenGL, Vulkan and video decoding, as fast as FreeBSD's ([docs/graphics/intel-uhd630.md](docs/graphics/intel-uhd630.md)) | The Sky1's Mali GPU draws only with a patched `libdrm`, and the Adreno with a patched Mesa; Vulkan on the Radeons; DisplayPort on the Intel has not run on hardware |
| Desktop | Otorongo runs on both architectures, with its login window, settings and applications. The Sway desktop, from FreeBSD's packages with our configuration, installs and runs in QEMU ([docs/designs/sway.md](docs/designs/sway.md)) | [Desktop open items](docs/overview/desktop-open-items.md); the Sway desktop on a machine with a graphics card |
| Installer | A live medium installs offline with UFS, ZFS, or encrypted ZFS, and with Otorongo, Sway or no desktop. All three layouts were installed and booted on the X870E | The rest waits for the release candidate |
| ZFS | Pools, volumes, encryption, file handles, and ZFS as root; the ZFS benchmarks average within 2% of FreeBSD's | Single operations that are still slower ([docs/storage/zfs.md](docs/storage/zfs.md)). ZFS-Lite, a ZFS in Rust for desktop pools, is designed ([docs/storage/zfs-lite.md](docs/storage/zfs-lite.md)) |
| Networking | `pf`, driven by stock `pfctl`, passes its speed gate; `vlan`, `lagg`, `gif` and `wg` interfaces; the bridge's spanning tree | `lagg`, `gif`, `wg` and the spanning tree on hardware |
| Packaged base | FreeBSD's base system comes from its packages, and our kernel and loader are packages beside it. `pkg` upgrades a running 15.1 system to 15.2, and `freebsd-update` leaves our kernel alone, in QEMU ([docs/designs/pkgbase.md](docs/designs/pkgbase.md)) | Signing and publishing our repository (deferred); an install from packages on hardware |
| Sound | HD Audio and USB audio, played and recorded on the X870E; HDMI on the OptiPlex, DisplayPort on the D700 and the RX 6750 XT; the headphone jacks of the Orange Pi and the Dragon Q8B | DisplayPort sound on the Orange Pi and the OptiPlex, recording on the Dragon Q8B, raw MIDI |
| Modules | GPU drivers, ZFS, `pf` and FUSE load as modules | FUSE with real servers from packages |
| Video codecs | `/dev/videoN` as programs use it, with the Dragon Q8B's codec: stock FFmpeg decodes H.264, HEVC and VP9 and encodes H.264 and HEVC ([docs/devices/video-codecs.md](docs/devices/video-codecs.md)) | Cameras; other machines' codecs |
| RV64 | FreeBSD's riscv64 base system runs multi-user in QEMU, in Sv39 and Sv48 | The board (Banana Pi BPI-SM10); no packages, installer or desktop |

**Machines beyond the two of Release 1:** the Dell OptiPlex 3060 is installed on its SATA SSD, with its own drivers.
The Mac Pro (Late 2013) boots to multi-user from a USB disk with its network and fan control, and holds a
30-minute full load; Sway runs on the FirePro D700 that has the monitor
([docs/hardware/macpro.md](docs/hardware/macpro.md)). The Radxa Dragon Q8B boots to multi-user from a USB stick with
Ethernet, NVMe (read only), its SD card slot, CPU frequency control, headphone sound, Sway drawn by its Adreno 690, and
its video codec ([docs/hardware/radxa-dragon-q8b/](docs/hardware/radxa-dragon-q8b/README.md)). The Core i7-12700KF
build server runs AbyssBSD from a SATA disk, with Sway on its Radeon RX 6750 XT. Drivers and board details are in
[docs/hardware/platforms.md](docs/hardware/platforms.md).

## License

BSD-2-Clause (see [engineering.md §7](docs/dev/engineering.md)). Otorongo, in `desktop/otorongo/`, is a
separately licensed project: BSD-2-Clause too, copyright the Otorongo authors, under its own `LICENSE`, with
what it depends on in its `LICENSES.md`. The rule against consulting GPL code applies to both.
