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
desktop in Swift on Wayland, as FreeBSD userland; RV64 (`riscv64gc`) and a Rust userland come later ([roadmap](docs/overview/roadmap.md)).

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
| [docs/storage/](docs/storage/), [docs/net/](docs/net/) | VFS and ZFS; the network stack, interfaces and `pf` |
| [docs/devices/](docs/devices/), [docs/graphics/](docs/graphics/) | USB, input, terminals and audio; the graphics stack and its drivers |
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

**[Release 2](docs/overview/roadmap.md#2-releases) is under way.** As of 2026-12-24:

| Area | Works | Left |
|---|---|---|
| Userland | FreeBSD 15.2 is the baseline ([performance.md §2](docs/dev/performance.md)) | Measuring every machine again, against 15.2 |
| Graphics | Stock Sway on the Sky1's display, the Radeon 610M, the Intel UHD 630, and `virtio-gpu` in QEMU. The Intel driver has OpenGL, Vulkan and video decoding, as fast as FreeBSD's ([docs/graphics/intel-uhd630.md](docs/graphics/intel-uhd630.md)) | The Sky1's Mali GPU draws only with a patched `libdrm`; Vulkan on the Radeon; DisplayPort on the Intel has not run on hardware |
| Desktop | Otorongo runs on both architectures, with its login window, settings and applications | [Desktop open items](docs/overview/desktop-open-items.md) |
| Installer | A live medium installs offline with UFS, ZFS, or encrypted ZFS. All three layouts were installed and booted on the X870E | The rest waits for the release candidate |
| ZFS | Pools, volumes, encryption, and ZFS as root; the ZFS benchmarks average within 2% of FreeBSD's | Single operations that are still slower ([docs/storage/zfs.md](docs/storage/zfs.md)) |
| Networking | `pf`, driven by stock `pfctl`, passes its speed gate; `vlan`, `lagg`, `gif` and `wg` interfaces; the bridge's spanning tree | `lagg`, `gif`, `wg` and the spanning tree on hardware |
| Sound | HD Audio and USB audio, played and recorded on the X870E; the Orange Pi's analog output plays | HDMI and DisplayPort sound, raw MIDI |
| Modules | GPU drivers, ZFS, `pf` and FUSE load as modules | FUSE with real servers from packages |
| Not started | | The packaged base system (`pkgbase`), RV64 |

**Machines beyond the two of Release 1:** the Dell OptiPlex 3060 runs from a USB stick with its own drivers, and nothing
is installed on it. The Mac Pro (Late 2013) boots to multi-user with its network and fan control, and holds a 30-minute full
load; one FirePro D700 draws and displays
([docs/hardware/macpro.md](docs/hardware/macpro.md)). Drivers and board details are in [docs/hardware/platforms.md](docs/hardware/platforms.md).

## License

BSD-2-Clause (see [engineering.md §7](docs/dev/engineering.md)). Otorongo, in `desktop/otorongo/`, is a
separately licensed project: BSD-2-Clause too, copyright the Otorongo authors, under its own `LICENSE`, with
what it depends on in its `LICENSES.md`. The rule against consulting GPL code applies to both.
