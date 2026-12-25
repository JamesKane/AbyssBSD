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
loadable module ([ADR-0038](docs/adr/0038-openzfs.md)). AMD64 (`x86_64`) and ARM64 (`aarch64`) are developed side
by side as first-class targets, and every phase is gated on coming within 2% of stock FreeBSD's
performance on the same hardware, or beating it. On top of it runs Otorongo, a Mac OS X 10.2 work-alike
desktop in Swift on Wayland, as FreeBSD userland; RV64 (`riscv64gc`) and a Rust userland come later ([ADR-0041](docs/adr/0041-otorongo-is-the-desktop.md)).

## Layout

| Path | What |
|---|---|
| `kernel/`, `sys/`, `drivers/`, `arch/`, `boot/`, `lib/`, `modules/`, `platform/`, `tests/` | The kernel, loader, drivers and modules (Rust, one Cargo workspace) |
| `xtask/`, `tools/` | `cargo xtask ...`: build, test, perf, images, deploy |
| `docs/` | Design, decisions and records; `docs/boards/` holds the board notes for the Orange Pi 6 Plus and the Radxa Dragon Q8B |
| `desktop/otorongo/` | Otorongo, the Mac OS X 10.2 work-alike desktop (Swift, its own SwiftPM packages and its own [CLAUDE.md](desktop/otorongo/CLAUDE.md)) |
| `installer/` | The installer (Swift, over Otorongo's packages) |
| `ports/` | The poudriere overlay Release 2 needs (`graphics/libdrm`); see [ports/README.md](ports/README.md) |
| `contrib/` | Imported third-party sources, each with its licence |

The kernel and Otorongo build separately: there is no shared build file.

## Documents

| Document | Purpose |
|---|---|
| [docs/VISION.md](docs/VISION.md) | Goals, non-goals, scope, and what "modern 64-bit subsystems" means |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Kernel structure, crate layout, architecture seams, subsystem map |
| [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) | The FreeBSD userland ABI contract and how we verify it |
| [docs/compat-deviations.md](docs/compat-deviations.md) | Documented deviations from FreeBSD behavior and why they exist |
| [docs/DRIVER-MODEL.md](docs/DRIVER-MODEL.md) | Device framework, buses, bindings, grants, DMA, and interrupts |
| [docs/DRIVER-ONBOARDING.md](docs/DRIVER-ONBOARDING.md) | Onboarding guide for writing and porting drivers, plus clean-room reverse engineering |
| [docs/VFS.md](docs/VFS.md) | VFS, vnodes, name cache, page and buffer caches, write-back, and file systems |
| [docs/DUMP.md](docs/DUMP.md) | Kernel text dumps: keeping a panic's log on disk |
| [docs/USB.md](docs/USB.md) | xHCI, USB bus and hubs, HID and input (`kbd`, `evdev`), `vt` terminals, and `umass` |
| [docs/MULTIUSER.md](docs/MULTIUSER.md) | Phase 6 design: dynamic linking, threads, umtx, kqueue, sockets, ptys, security, and `init` |
| [docs/NETWORKING.md](docs/NETWORKING.md) | Phase 7 design: mbufs, interfaces, IPv4/IPv6, TCP, UDP, netlink, kernel TLS, and virtio-net |
| [docs/ISA-SEAM.md](docs/ISA-SEAM.md) | What the kernel crate uses of the architecture crates, by concern |
| [docs/ZFS.md](docs/ZFS.md) | OpenZFS as a loadable module; its stages are in `docs/ZFS-Z2.md` to `ZFS-Z5.md` |
| [docs/PF.md](docs/PF.md) | The `pf` firewall |
| [docs/IOMMU.md](docs/IOMMU.md) | The IOMMU framework and the SMMUv3 driver |
| [docs/GRAPHICS.md](docs/GRAPHICS.md) | Graphics design (DRM interface, `gop-kms`, Sky1 display stack) and board findings |
| [docs/INTEL-GPU.md](docs/INTEL-GPU.md) | The Intel UHD 630 driver for the OptiPlex 3060 |
| [docs/MACPRO.md](docs/MACPRO.md) | Bringing up the Mac Pro (Late 2013) |
| [docs/MODULES.md](docs/MODULES.md) | Driver selection and modules |
| [docs/DRIVER-MODEL-SURVEY.md](docs/DRIVER-MODEL-SURVEY.md) | How current operating systems structure drivers: the evidence behind the driver model |
| [docs/INSTALLER.md](docs/INSTALLER.md) | The installer, the live medium, and booting what it installs |
| [docs/DESKTOP.md](docs/DESKTOP.md) | Scoria, an earlier desktop design, deferred in favour of Otorongo |
| [docs/AUDIO.md](docs/AUDIO.md) | Sound: the engine, HD Audio, and USB audio |
| [docs/BOOTSPLASH.md](docs/BOOTSPLASH.md), [docs/MANUALS.md](docs/MANUALS.md) | Draft designs: the boot splash and boot time, and the system's own manuals |
| [docs/BHYVE.md](docs/BHYVE.md), [docs/LINUXULATOR.md](docs/LINUXULATOR.md), [docs/WINDOWS-GAMES.md](docs/WINDOWS-GAMES.md), [docs/macos-personality-design.md](docs/macos-personality-design.md) | Forward designs: the `vmm` hypervisor, and the Linux, Windows, and (exploratory) macOS personalities |
| [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | The 2% performance parity gate, methodology, fairness rules, and benchmark suites |
| [docs/ENGINEERING.md](docs/ENGINEERING.md) | Rust conventions: algebraic types, `unsafe` policy, errors, style |
| [docs/BUILD-AND-TEST.md](docs/BUILD-AND-TEST.md) | Toolchain, `xtask`, QEMU/bhyve, the build server, the test pyramid |
| [docs/RELEASE2.md](docs/RELEASE2.md), [docs/RELEASE2-BACKLOG.md](docs/RELEASE2-BACKLOG.md) | Release 2: its scope, and the open items |
| [docs/HARDWARE.md](docs/HARDWARE.md) | Platform requirements, supported hardware, and the driver matrix |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Phased roadmap with deliverables and exit criteria |
| [docs/adr/](docs/adr/) | Architecture Decision Records |
| [MANIFESTO.md](MANIFESTO.md) | What AbyssBSD is for and what it will not trade away |

## Status

**Release 1 (v1.0) is live** (closed 2026-12-08, [ADR-0034](docs/adr/0034-v1-closed.md)). Unmodified
FreeBSD 15.1 userland runs multi-user and networked on both architectures in QEMU and bhyve, on the
Orange Pi 6 Plus (CIX Sky1, ARM64) and on the Ryzen 9 7900X / X870E (AMD64), and AbyssBSD builds
itself on amd64 and boots what it built. Every phase was gated on matching or beating stock FreeBSD
15.1's performance. The phase-by-phase record, with evidence, is in [docs/ROADMAP.md](docs/ROADMAP.md);
to install it, see [docs/INSTALL.md](docs/INSTALL.md).

**[Release 2](docs/RELEASE2.md) is under way.** As of 2026-12-24:

| Area | Works | Left |
|---|---|---|
| Userland | FreeBSD 15.2 is the baseline ([BASELINE-15.2.md](docs/BASELINE-15.2.md)) | Measuring every machine again, against 15.2 |
| Graphics | Stock Sway on the Sky1's display, the Radeon 610M, the Intel UHD 630, and `virtio-gpu` in QEMU. The Intel driver has OpenGL, Vulkan and video decoding, as fast as FreeBSD's ([INTEL-GPU.md](docs/INTEL-GPU.md)) | The Sky1's Mali GPU draws only with a patched `libdrm`; Vulkan on the Radeon; DisplayPort on the Intel has not run on hardware |
| Desktop | Otorongo runs on both architectures, with its login window, settings and applications | [Backlog §6](docs/RELEASE2-BACKLOG.md#6-desktop-otorongo) |
| Installer | A live medium installs offline with UFS, ZFS, or encrypted ZFS. All three layouts were installed and booted on the X870E | The rest waits for the release candidate |
| ZFS | Pools, volumes, encryption, and ZFS as root; the ZFS benchmarks average within 2% of FreeBSD's | Single operations that are still slower ([ZFS-Z5.md](docs/ZFS-Z5.md)) |
| Networking | `pf`, driven by stock `pfctl`, passes its speed gate; `vlan`, `lagg`, `gif` and `wg` interfaces; the bridge's spanning tree | `lagg`, `gif`, `wg` and the spanning tree on hardware |
| Sound | HD Audio and USB audio, played and recorded on the X870E; the Orange Pi's analog output plays | HDMI and DisplayPort sound, raw MIDI |
| Modules | GPU drivers, ZFS and `pf` load as modules | |
| Not started | | The packaged base system (`pkgbase`), FUSE, RV64 |

**Machines beyond the two of Release 1:** the Dell OptiPlex 3060 runs from a USB stick with its own drivers, and nothing
is installed on it. The Mac Pro (Late 2013) boots to multi-user with its network and fan control, and holds a 30-minute full
load; its GPUs cannot be drawn on yet
([MACPRO.md](docs/MACPRO.md)). Drivers and board details are in [HARDWARE.md](docs/HARDWARE.md).

## License

BSD-2-Clause (see [ADR-0007](docs/adr/0007-license-and-clean-implementation.md)). The same licence and
copyright holder (James R Kane) cover `desktop/otorongo/`, whose [LICENSE](desktop/otorongo/LICENSE) is a
copy of the root's; [LICENSES.md](desktop/otorongo/LICENSES.md) lists what it depends on. The rule against
consulting GPL code applies to the whole repository.
