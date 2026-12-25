# Architecture

Status: partly built

How the AbyssBSD kernel is structured. FreeBSD is the behavioral specification; the internal design
is shaped by Rust's ownership model. Items marked *not built* are design.

## 1. Overall shape

- **Monolithic kernel.** One ELF image. Drivers and file systems are compiled in, from one driver
  table per instruction set in `kernel/table`. Large or rarely present parts (GPU drivers,
  OpenZFS, `pf`) are Rust modules built by the same toolchain against the same kernel
  ([modules.md](../drivers/modules.md)). Isolation comes from crate boundaries, types and the
  `unsafe` policy, not from address spaces. Rust has no stable ABI, so modules are never shared
  between builds.
- **SMP and fully preemptible.** There is no giant lock.
- **Higher-half kernel with a physical direct map (DMAP)** on all architectures. User space is the
  lower half.
- **Many small crates.** The crate dependency graph enforces layering. Pure-logic crates build for
  the host, so they run under `cargo test` and Miri.

```
 user       FreeBSD userland (libc, rtld, libthr, base utilities)
 ------------------------------------------------------------------------------
 boundary   abi  ->  syscall dispatch (generated from syscalls.master)
            ->  copyin/copyout
 kernel     proc/thread  signals  exec  sysctl  kqueue  tty  umtx  jail
 services   vfs (namecache, vnode): ufs, msdosfs, tmpfs, devfs, zfs
            net (ifnet, ether, ip/ip6, tcp/udp, unix, route, netlink)
            storage (disk, gpt, bio)
 core       vm (map, object, page, fault, pager), heap
            sched, sync, time
 devices    bus model: acpi (tables, AML), pci (ECAM, MSI-X), iommu
            drivers: nvme, ahci, virtio, xhci, uart, nic, gpu, sound ...
 HAL        arch/x86_64 | arch/aarch64 | (arch/riscv64, not built)
            cpu, mmu, traps, interrupt controller, timers, smp, context switch
 firmware   UEFI (boot and runtime services), ACPI tables
```

## 2. Repository layout

| Path | Contents |
|---|---|
| `xtask/` | Host build orchestration (`std` allowed) |
| `boot/` | `bootproto` (versioned loader-to-kernel handoff), `loader-efi` (the UEFI application), `efi`, `loader-conf` |
| `kernel/` | The kernel binary: init order, glue, and the process core ([processes.md](../kernel/processes.md)) |
| `arch/` | `hal` (the architecture contracts), `x86_64`, `aarch64`, `setjmp` |
| `lib/` | Pure, host-testable `no_std` libraries: `base/` (abi, addr, regs, ...), `data/`, `fs/`, `firmware/`, `cpu/` (page tables, IOMMU formats, ID registers), `protocol/`, `pcm` |
| `sys/` | Kernel subsystems (`no_std`): sync, sched, vm, vfs, event, socket, inet, tcp, umtx, tty, security, bus, irq, acpi, pci, iommu, storage, net, drm, sound, module, and others |
| `drivers/` | Drivers by class of hardware. A driver's pure logic sits beside it |
| `platform/` | Vendors' SoC and board support; `*/description` crates are data only |
| `modules/` | Loadable modules (`zfs`, `pf`, GPU drivers, test modules) |
| `tools/` | `modelcheck`, `syscallgen`, capture and test tooling |
| `tests/` | QEMU-driven integration, compatibility and performance tests |
| `desktop/`, `installer/` | Userland, with their own rules ([engineering.md](../dev/engineering.md)) |

Details of the source layout are in [modules.md](../drivers/modules.md).

### 2.1 Layering rules

1. **Pure crates** depend on no `sys/*`, `arch/*` or driver crate: they run on the host. They are
   everything under `lib/`, the pure crates beside drivers, and the platform description crates.
2. **Driver crates** depend on `sys/bus`, `sys/sync`, `sys/vm` (DMA) and `arch/hal` traits, never on
   a concrete `arch/<isa>` crate.
3. Only `arch/<isa>` crates contain inline assembly. Raw MMIO pointer access is limited to `arch/*`,
   `lib/base/regs` and the DMA/MMIO parts of `sys/vm`.
4. `kernel/` is the only crate that names a concrete architecture; it wires the HAL into the rest.

## 3. The architecture seam

Each concern on which AMD64 and ARM64 differ has a contract: a small trait declared in `arch/hal`
(or, where the answer needs the kernel, in `kernel/`), implemented by both architecture crates on a
type without data. Calls are static and direct. What differs is a constant or method the new
architecture must give, so a third architecture does not compile until it has answered. The
contracts, and what an RV64 port would meet, are in [isa-seam.md](../kernel/isa-seam.md).

| Concern | AMD64 | ARM64 | RV64 (not built) |
|---|---|---|---|
| Firmware handoff | UEFI, our loader | UEFI, our loader. Entry may be at EL2: an EL2 stub stays, the kernel drops to EL1 | UEFI, our loader |
| Per-CPU pointer | `GS_BASE` / `swapgs` | `TPIDR_EL1` | `tp` + `sscratch` |
| Paging | 4-level, PCID | 4 KiB granule, 48-bit VA, TTBR0/TTBR1, ASID | Sv39, or Sv48 chosen at boot, ASID |
| System call | `syscall`/`sysret` | `svc #0` | `ecall` |
| Interrupt controller | x2APIC/xAPIC + IOAPIC (MADT) | GICv3 + ITS | AIA: IMSIC + APLIC |
| Timer | TSC-deadline or LAPIC; HPET to calibrate | Generic timer (GTDT) | SBI timer or Sstc |
| SMP start | INIT-SIPI-SIPI | PSCI `CPU_ON` | SBI HSM |
| Power off and reset | ACPI S5 via AML, FADT reset register | PSCI `SYSTEM_OFF`/`RESET` | SBI SRST |
| Early console | 16550 (SPCR) + GOP | PL011/SBSA UART (SPCR, else DBG2) + GOP | 16550 (SPCR) + GOP |
| FP/SIMD state | x87/SSE/AVX/AVX-512 by XSAVE | NEON + SVE, vector length restored after power-down | V extension |
| Errata | CPUID-keyed table | MIDR-keyed table | ID-register-keyed table |
| IOMMU | VT-d / AMD-Vi | SMMUv3 | RISC-V IOMMU |

What must not leak into shared code: port I/O, `cli`/`sti` semantics, a strongly ordered memory
model, and fixed 4 KiB pages.

## 4. Boot flow

The system is UEFI + ACPI only, with our own loader and our own ACPI/AML implementation. FreeBSD's
`loader.efi` protocol (`modinfo` metadata) is not supported; FreeBSD tools that read loader values
(`kern.bootfile`, `smbios.*`, `hint.*`) see equivalents. See [installer.md](../system/installer.md)
for the loader's menu and configuration.

1. **`loader-efi`** (a UEFI application):
   - reads the kernel ELF from `/boot/kernel/kernel` on the first UFS2 file system of its own disk
     that has one, or else from `\EFI\ABYSS\KERNEL` on the volume it was loaded from. The command
     line is that volume's `\EFI\ABYSS\CMDLINE`.
     A ZFS root works too: the loader reads the kernel and modules from a boot environment. On a disk
     with both, UFS2 wins unless the settings ask for a `zfs:` root ([zfs.md](../storage/zfs.md)).
   - for one boot, takes another kernel and settings from `/boot/nextboot.conf` (`nextboot(8)`),
     after overwriting the file's first line to switch it off. This is its only write to UFS2.
   - places the kernel (a static PIE linked at `0xffff_ffff_8000_0000`) at a random 2 MiB-aligned
     slide, seeded from `EFI_RNG_PROTOCOL`, else `RDRAND`, else timer jitter, and applies the
     RELATIVE relocations. On aarch64 it cleans the image to the point of coherency.
   - gathers the memory map, RSDP (ACPI 2.0+ only), GOP framebuffer, SMBIOS, UEFI runtime services
     table, command line, the kernel's symbol table (for backtraces) and entropy. From SMBIOS it
     sets `hint.smbios.0.mem` and `smbios.*` in the kernel environment as FreeBSD's loader does. It
     finds the serial console through SPCR, then DBG2 (COM1 on x86 when neither exists).
   - sets up the persistent log ring. Its address is kept in an NV variable; if the ring survived a
     reset, the previous boot's log is saved to `\EFI\ABYSS\PREVLOG.TXT`.
   - builds initial page tables (RAM identity-mapped and in the DMAP, kernel segments W^X at their
     slid addresses, console devices in the device window), calls `ExitBootServices`, and enters the
     kernel at its physical address with `(BootInfo, kernel_root, identity_root)`.
2. **Early init** (one CPU, no allocator): the entry stub enables NX and the PAT (x86), or leaves EL2
   through a resident stub and programs MAIR/TCR/TTBRn (arm64), then jumps to the linked address.
   Rust installs the GDT, TSS and IDT or EL1 vectors and the per-CPU pointer, validates the handoff,
   starts the consoles, ingests the memory map and switches to the kernel's own tables: DMAP, a W^X
   image in 2 MiB leaves (segments are 2 MiB-aligned for that) with an unmapped boot-stack guard
   page, and no identity map. UEFI runtime services are called in physical mode under a separate
   table that maps the runtime regions 1:1 and shares the kernel half.
3. **Core init:** heap, ACPI static tables (MADT, MCFG, SPCR, FADT, HPET/GTDT, SRAT/SLIT), interrupt
   controller, timers, SMP start, scheduler.
4. **Device init:** AML namespace (DSDT/SSDTs), `_OSC`, ACPI and PCIe enumeration, driver attach.
5. **Mount root** (UFS2 or ZFS, by GPT partition or memory disk), then execute `/sbin/init`.

Kernel virtual layout on both built architectures (`bootproto::layout`): DMAP at
`0xffff_8000_0000_0000` (64 TiB), kernel virtual memory from `0xffff_c000_0000_0000`, device window
at `0xffff_f000_0000_0000`, image at `0xffff_ffff_8000_0000` plus the slide. RV64 in Sv39 has
256 GiB of kernel space and needs its own layout.

`bootproto` is versioned, so the kernel rejects a handoff it does not understand.

## 5. Core subsystems

### 5.1 Synchronization

Modeled on FreeBSD's lock classes, with Rust guards. Lock order is checked at run time by a witness,
not encoded in types: tokens proving which levels are held would run through the signature of every
function that takes a lock, and could not cover locks chosen at run time.

| Primitive | FreeBSD analogue | Where | Notes |
|---|---|---|---|
| `SpinLock<T>`, `Once` | spin `mtx` | `sys/sync` | Interrupt-masking ticket lock |
| `Mutex<T>` | `mtx` | `sched::lock` | Spins while the owner runs, else sleeps; priority propagation |
| `RwLock<T>` | `rwlock` | `sched::lock` | Non-sleepable holders |
| `SxLock<T>` | `sx` | `sched::lock` | Sleepable shared/exclusive |
| `Epoch` | `epoch(9)` | `sched::lock` | Read-mostly structures |
| `WaitQueue`, condvar | `sleepqueue`, `cv` | `sched::lock` | Signal interruptibility is a typed result |
| atomics, seqlock | `atomic(9)`, `seqc` | | Timekeeping, statistics |

- Each lock has a `LockClass` with a level and sleep rule. The witness checks every acquisition and
  sleep in debug builds; release builds compile it out, as FreeBSD's `GENERIC` omits `WITNESS`.
- Uncontended `Mutex`, `RwLock` and `SxLock` operations are one compare-and-swap. A release wakes
  sleepers to compete, as FreeBSD does; it does not hand the lock to one of them.
- **Context tokens.** Anything that can block takes a `sched::Sleepable`, which each thread's entry
  function receives. Timer callbacks get a `sched::IrqCx`, which cannot produce one.

### 5.2 Memory

FreeBSD's Mach-derived design, adapted to Rust ownership. Details, including reclaim and swap, are in
[memory.md](../kernel/memory.md).

- **Physical:** buddy allocator over domains (`vm_phys`), page metadata in a `VmPage` array;
  `Pfn`, `PhysAddr` and `VirtAddr` are distinct newtypes.
- **Kernel allocation:** one heap (`alloc::GlobalAlloc`) of size classes with per-CPU caches, with
  zones for hot types, and large blocks mapped from single pages.
- **Address spaces:** `VmMap` (ordered map of entries), `VmObject` (anonymous, vnode, device,
  physical) with shadow chains for copy-on-write; the page-table backend is behind the HAL.
- **Faults** resolve through the map and object chain, with results that separate "retry",
  `SIGSEGV`/`SIGBUS` and kernel bug.
- **User memory** is reached only through `UserPtr<T>`/`UserSlice`, consumed by fallible copies with
  fault-recovery tables. Kernel code cannot dereference user pointers.
- **One page cache** for file data (FreeBSD's VMIO model), with a small buffer cache for metadata.
- **Instruction cache** (arm64): pages are synced before they are mapped executable, with a bit per
  vnode-object page to skip repeats ([memory.md §2](../kernel/memory.md#2-instruction-cache)).

### 5.3 Scheduling

- One run queue per CPU, 64 FIFO levels with a bitmap. Idle CPUs steal from the busiest. A woken
  thread goes to its last CPU or the least loaded, preferring higher capacity.
- Priorities below 120 are fixed (interrupt, real-time, kernel). Time-sharing threads, from 120 up,
  follow decayed CPU use plus a waiting bonus, so none starves. Idle is at the bottom.
- Time slices are 10 ms on the per-CPU one-shot timer. An idle CPU stops its timer. The timer is
  reprogrammed only to move a deadline earlier, so context switches touch no timer hardware.
- A CPU that switches often spins before halting, and wakers skip the IPI to a spinning idle CPU.
- **Critical sections** (`hal::critical`) hold off preemption with a per-CPU counter; a preempting
  interrupt leaves a flag for the outermost exit. The heap's and page allocator's per-CPU caches use
  it instead of masking interrupts, and interrupt-context code bypasses those caches.
- **Timers:** `time::Timer` is caller-owned and pinned (like `struct callout`); each CPU keeps armed
  timers in a binary heap, and arming or stopping allocates nothing.
- **Switching rule:** a thread is queued only once it has left its CPU, so a switching CPU never
  waits for another. Locks nest wait queue, thread, run queue.
- **Topology** comes from ACPI PPTT or CPUID; capacities are set by core type.
- Threads are kernel objects; processes are containers (address space, files, credential, signal
  state).

### 5.4 Time

- A timecounter (TSC, ARM generic counter, HPET fallback) drives NTP-disciplined timehands
  (FreeBSD's PLL/FLL; [processes.md §7.5](../kernel/processes.md#75-timers-and-clocks)).
- The shared page exports `vdso_timehands`, so libc's `clock_gettime` needs no system call.

## 6. Device model and ACPI

The driver model is in [model.md](../drivers/model.md). In summary:

- **FreeBSD's userland view, byte for byte:** device names and units, `hw.bus.*`, `dev.*`,
  `/dev/devctl`, `/dev/devctl2`, `/dev/pci`, and the pnpinfo and location strings devd matches on.
- **The framework owns the lifecycle.** Drivers implement attach, start and stop; detach is a fixed
  framework sequence ending in a resource ledger check.
- **Matching is `const` data** with FreeBSD's probe ranks. Two drivers tied on a device fail the
  build.
- **One dependency graph** from ACPI orders attach, shutdown, suspend and resume.
- **Drivers are serialized by default**; concurrency is opt-in, and context tokens separate filters
  from sleepable code.
- **Resources are typed grants** (MMIO blocks, interrupt lines and MSI-X vectors, DMA tags with
  direct, bounce and IOMMU backends). Driver crates are `#![forbid(unsafe_code)]`.

### 6.1 ACPI

Our own implementation; no ACPICA.

- `lib/firmware/acpi-tables`: validated, zero-copy parsing of the ACPI tables.
- `lib/firmware/aml`: the AML interpreter (parser, namespace, method execution, operation regions,
  `Notify`, mutexes, events), host-tested against real machines' DSDT/SSDT dumps. Operation regions
  are a trait the kernel implements: SystemMemory, SystemIO, PCI_Config, EmbeddedControl,
  GenericSerialBus and PCC. PCC matters on the Sky1, where clock methods talk to SCMI firmware
  through mailboxes. Firmware bugs give typed, logged errors, never panics.
- The interpreter recurses over nested terms with bounded, measured stack use, so `sys/acpi`
  evaluates AML on a dedicated thread with a larger stack.
- `sys/acpi` is the OS glue: `_OSC`, `_OSI`, power button, S5, power resources, EC, PCC.

## 7. Processes and system calls

Threads, umtx, events, sockets, terminals and the security model are in
[processes.md](../kernel/processes.md).

- `syscalls.master` is the source of truth: `tools/syscallgen` generates the number enum and
  dispatch table. Unimplemented calls return `ENOSYS` and are logged on first use.
- Handlers return `Result`; `Errno` has FreeBSD's values; the arch layer encodes the native
  convention.
- `exec` is an ELF64 image activator with FreeBSD branding checks, `PT_INTERP`, the auxiliary vector,
  `ps_strings`, the shared page and ASLR.
- Signals use FreeBSD's `sigframe`/`ucontext_t` layouts per architecture.
- Credentials, jails, Capsicum and resource limits are part of the core.

## 8. Storage and file systems

See [vfs.md](../storage/vfs.md) and [zfs.md](../storage/zfs.md).

- `sys/storage` is a small GEOM replacement: asynchronous `Bio` requests, GPT partition providers,
  and FreeBSD device names (`nda0p2`, `vtbd0p3`) so stock `fstab` and tools work.
- `sys/vfs` has vnodes, a name cache with negative entries, mounts, and FreeBSD's `stat`, `statfs`
  and `dirent`.
- File systems: devfs, tmpfs, msdosfs, UFS2 (soft updates and journal), OpenZFS. On-disk formats are
  host-testable `lib/` crates; UFS2 is checked against FreeBSD's `fsck_ffs`.

## 9. Networking

See [networking.md](../net/networking.md), [interfaces.md](../net/interfaces.md) and
[pf.md](../net/pf.md). Sockets are protocol-neutral; UNIX domain and the internet protocols use one
protocol interface ([processes.md §8](../kernel/processes.md#8-sockets)).

## 10. Debugging and observability

- Serial console from the first instruction after the loader; panic reports include a symbolized
  backtrace. Panics can be written as FreeBSD text dumps ([dumps.md](../kernel/dumps.md)).
- QEMU's gdb stub for bring-up ([build-and-test.md](../dev/build-and-test.md)).
- `ktrace` (FreeBSD's `kdump` reads it) and `ptrace`
  ([processes.md §12](../kernel/processes.md#12-observability)).
- Statistics through sysctl, so `top`, `vmstat`, `systat` and `netstat` work.
- Not built: an in-kernel debugger (DDB-like), an in-kernel serial GDB stub, a DTrace-like facility.
