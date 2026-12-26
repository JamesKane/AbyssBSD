# Vision and Scope

Status: reference

What AbyssBSD is, what it must do, and what it leaves out. The design is in
[architecture.md](architecture.md); the state of each part is in [roadmap.md](roadmap.md).

## 1. Vision

AbyssBSD is a FreeBSD-compatible kernel written from scratch in Rust for today's 64-bit UEFI/ACPI
machines. It keeps FreeBSD's proven designs, drops thirty years of legacy, and uses Rust's type
system to rule out whole classes of kernel bugs.

## 2. Why

- **Memory safety where it counts.** Most serious kernel vulnerabilities are memory-safety or
  lifetime bugs. A kernel whose `unsafe` code is confined, audited and small changes the odds.
- **A clean slate for modern hardware.** UEFI, ACPI, PCIe, MSI-X, NVMe, xHCI, GICv3 and x2APIC are
  the baseline. No BIOS, ISA, PIC, 32-bit or device-tree board zoo.
- **FreeBSD as the specification.** FreeBSD has a coherent, stable userland ABI and a cohesive base
  system. Running its binaries unmodified gives a full OS and a permanent test oracle.
- **Architecture-neutral by construction.** AMD64 and ARM64 are built together, so every
  abstraction is tested against two very different instruction sets before it hardens.

## 3. Goals

1. **Binary compatibility** with unmodified FreeBSD 64-bit native userland on AMD64 and ARM64
   ([compatibility.md](compatibility.md)).
2. **Boot on UEFI + ACPI only**, with our own Rust UEFI loader.
3. **A modern hardware baseline and support horizon.** PCIe (ECAM), MSI/MSI-X, NVMe, AHCI, virtio
   (modern), xHCI, x2APIC/IOAPIC, GICv3/ITS, generic timers and the UEFI GOP framebuffer. The
   target is UEFI + ACPI hardware sold new within the last 10 years (for example the Mac Pro 2013,
   sold until 2019). Hardware listed as supported is kept maintained for 10 to 15 years, or longer
   while its components stay on the market, as long as maintainers have access to it
   ([supported.md](../hardware/supported.md)).
4. **File systems:** UFS2 (with soft updates and journaling), FAT32 (ESP and removable media),
   tmpfs, devfs, and OpenZFS ([zfs.md](../storage/zfs.md)).
5. **Networking** able to run `sshd`, `dhclient` and `pkg` over IPv4 and IPv6.
6. **SMP and preemptive**, with a scheduler designed for heterogeneous cores.
7. **Zero third-party crates.** Everything except the Rust toolchain's `core` and `alloc` is in this
   repository.
8. **Idiomatic modern Rust:** algebraic data types, typestate, newtypes, `Result`-based errors, and
   `unsafe` confined to a small number of audited modules.
9. **RV64 as the Day-2 port**, proving that the architecture seams are drawn correctly.
10. **At least as fast as FreeBSD:** no component more than 2% slower than the FreeBSD component it
    replaces, measured like for like, and faster where possible.
11. **Avoid Linuxisms.** Where FreeBSD and Linux differ, follow FreeBSD: kqueue rather than epoll,
    GEOM rather than device-mapper, devfs/devd rather than udev, sysctl rather than procfs/sysfs,
    jails and Capsicum rather than namespaces and seccomp. A Linux interface, idiom or driver model
    is not adopted because it is familiar. The exception is an interface FreeBSD itself has adopted
    (netlink, inotify, evdev), which is then part of the ABI. A Linuxulator stays a separate ABI
    personality. The rule governs the kernel's interfaces. The desktop is FreeBSD userland: kqueue,
    devd, Capsicum, `pdfork` and `pam_xdg`, with no D-Bus, udev daemon or logind in its core.

## 4. Non-goals

| Left out | Why |
|---|---|
| i386, armv6/v7, powerpc, `COMPAT_FREEBSD32` | 64-bit only |
| Legacy BIOS/CSM boot, MBR-only disks | UEFI + GPT only |
| Flattened Device Tree platforms | ACPI only. FDT may come later for RV64 boards without ACPI |
| ISA, PC-card, legacy PIC, PIT as primary timer, i8042 | Not on modern machines |
| `COMPAT_FREEBSD4..14` system calls | Only what current libc uses |
| Linuxulator | A possible separate ABI personality ([design](../designs/linuxulator.md)) |
| LinuxKPI | Drivers are written in Rust for this kernel, from published specifications and clean-room work, with vendor firmware treated as part of the hardware |
| Loadable C kernel modules (KLD binary compatibility) | The kernel-internal ABI is Rust and not stable ([modules.md](../drivers/modules.md)) |
| Xen, Hyper-V enlightenments, bhyve as a host | Later ([bhyve](../designs/bhyve.md)) |
| Netgraph, IPsec, SCTP, InfiniBand/OFED, NFS | Each may come later on its own merits |

## 5. What the kernel implements

The parts of FreeBSD's `sys/` that a 64-bit UEFI/ACPI system needs, behind FreeBSD-compatible
userland interfaces:

| FreeBSD area | Scope |
|---|---|
| `kern/` | Processes, threads, signals, scheduling, sysctl, kqueue, pipes, sockets, ttys, credentials, jails, Capsicum, time, umtx, exec |
| `vm/` | Physical memory, address spaces, objects, paging and swap, a UMA-equivalent allocator |
| `amd64/`, `arm64/`, `x86/`, later `riscv/` | Only the 64-bit UEFI/ACPI paths |
| `dev/` | Our own ACPI tables and AML interpreter, PCI, NVMe, AHCI, virtio, USB (xHCI), UART, vt on the framebuffer, selected NICs, sound, GPUs |
| `fs/`, `ufs/` | devfs, tmpfs, msdosfs, UFS2 only |
| `geom/` | A much smaller storage stack: disks, GPT partitions and the classes needed |
| `net*/` | Core TCP/IP, routing, interfaces, netlink, packet filter |

## 6. Beyond the first release

| Item | State |
|---|---|
| RV64 port | Runs in QEMU; no board yet |
| Replacing base userland with Rust or Swift components, keeping FreeBSD binary compatibility | Designed, not built |
| Graphics: a KMS (kernel mode setting) and DRM (direct rendering manager) interface and native GPU drivers | Built ([overview](../graphics/overview.md)) |
| Desktop | Otorongo, a separate project, held as a submodule in `desktop/otorongo/` |
| Scoria, a tiling Wayland desktop in Rust | [Deferred design](../designs/desktop-scoria.md) |

## 7. Release criteria (v1.0)

- Boots on QEMU (q35 + OVMF, virt + AAVMF), bhyve (UEFI), and at least one physical AMD64 and one
  physical ARM64 SystemReady machine.
- Stock FreeBSD 15.x `base.txz` boots multi-user from a UFS2 root on NVMe, with the ESP mounted as
  msdosfs.
- `sshd` is reachable over the network and `pkg install` works.
- AbyssBSD builds itself, with the pinned Rust toolchain from FreeBSD's `rustup-init` package.
- At least 90% of FreeBSD's kyua suite passes for supported subsystems, and every failure is
  triaged ([compatibility.md §5](compatibility.md#5-supported-subsystems)).
- No known memory-safety bugs; all `unsafe` blocks documented and reviewed.
- Every component the cumulative performance suite measures is no more than 2% slower than stock
  FreeBSD on the same machine, in bhyve and on both physical reference machines
  ([performance.md](../dev/performance.md)). The aim is to be faster.
