# Driver Selection and Loadable Modules

Status: **accepted high-level design** (2026-11-10). Part 1 is built; Part 2 loads and unloads
modules (§10, S4), with no hardware driver a module yet. A revision of
2026-12-12 is accepted ([ADR-0036](adr/0036-release-2-loadable-modules.md)): modules in Release 2,
for OpenZFS and `pf` as well as drivers (§1.3, §2.1, §5.1, §5.4, §10, §11).
The module boundary was changed the same day ([ADR-0037](adr/0037-symbol-linked-modules.md): modules
link against the kernel's symbols, §4 to §7). Decision record:
[ADR-0021](adr/0021-driver-selection-and-modules.md) (Accepted). It amends
[ADR-0005](adr/0005-monolithic-static-kernel.md) and refines
[ADR-0020](adr/0020-platform-crates.md) decision 6 and [DRIVER-MODEL.md](DRIVER-MODEL.md) §7.1 and §14.

This document covers two related problems:

1. **Build-time selection.** A kernel should contain only the drivers that can run on its
   architecture. Today every `DriverDecl` and every platform is in both kernels: the aarch64
   kernel carries `isa`, `atrtc`, `ichwd`, `amdsbwd`, and the i8254/HPET timers, and the x86_64
   kernel carries the Sky1 clock, reset, pinctrl, syscon, mailbox, GPIO, and I²C drivers and the
   `cix-sky1` platform.
2. **Loadable modules.** Large drivers that most machines never use (the native GPU drivers of
   [GRAPHICS.md](GRAPHICS.md) §9: `panthor`, `amdgpu`, later `msm` and NVIDIA) should not be in
   every kernel. They are loaded at run time with `kldload`, as FreeBSD's `drm-kmod` is, and can be
   unloaded.

Part 1 is small and landed in P9. Part 2 is a new kernel subsystem. It was scheduled before the
first native GPU driver, which did not happen: the GPU drivers are built in (§2.1). §10 has the
revised order.

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal |
|---|---|
| G1 | **One kernel per architecture boots every supported machine of that architecture** with no board option ("nothing special", ADR-0020 decision 6). Selection is by ISA, never by board |
| G2 | **The driver set stays reviewable code**: a table, not linker sections (DRIVER-MODEL.md §7.1) |
| G3 | **Host checks see every driver**: the match-tie check and the corpus graph checks cover the union of every architecture's table and every module, on any host |
| G4 | **FreeBSD's userland view of modules**: `kldload`, `kldunload`, `kldstat`, `kldfind`, `modfind`, `kern.module_path`, `kld_list` in `rc.conf`, `loader.conf` `*_load`, `devmatch(8)` and `linker.hints`, behaving as on FreeBSD 15.1 |
| G5 | **Unload is safe by construction**: no code or data of an unloaded module is reachable, using the framework-owned detach (DRIVER-MODEL.md §10.2) rather than per-driver discipline |
| G6 | **A driver crate is the same source built in or as a module.** Which one is a build decision, not a code change |
| G7 | **No performance cost** on the static kernel's paths, and none on a module's data path beyond calls through its PLT (ADR-0014) |
| G8 | Within the hard rules: stable Rust, built-in targets, no external crates, both ISAs |

### 1.2 Non-goals

- **Loading FreeBSD `.ko` files.** FreeBSD KLDs are C against FreeBSD's kernel internals. Not
  possible and not wanted.
- **A stable driver ABI.** A module loads only into a kernel from the same build (§6.2). The
  internal API stays free to change (DRIVER-MODEL.md §1.2).
- **Third-party or out-of-tree modules.** Every module is a workspace crate built by
  `cargo xtask`.
- **Per-board kernels.** No `GENERIC-SKY1`. A machine that needs a driver removed to boot has a
  driver bug.
- **Modules for small drivers.** Storage, network, input, USB, buses, timers, consoles, and
  everything needed to mount a UFS root stay built in. Modules are for code whose size or rarity
  earns the boundary (§5.1).

### 1.3 Code that is not a driver

The goal is that a machine does not carry code its user does not need. Two subsystems that FreeBSD
ships as modules fit it as well as any GPU driver:

- **OpenZFS** (`zfs.ko`). A UFS system never uses it. Its size here has not been measured, but it
  is expected to be larger than all the GPU code together.
- **`pf`** (`pf.ko`, with `pflog` and `pfsync`). A machine without `pf_enable` never uses it, and
  FreeBSD's `GENERIC` leaves it out.

Neither is written yet, so both can be written against the boundary from the start.

## 2. Where the bytes are

The release kernels are about 5.4 MB of text on x86_64 (2026-11-10). With fat LTO and
`--gc-sections`, a driver that no table names is already removed from the image. So "not compiled
in" is decided by the table, and Cargo dependency gating only saves build time. The drivers
mis-placed today are small. The real pressure is ahead:

- Linux's amdgpu is several million lines, much of it generated register headers; a native RDNA2
  driver will be larger than today's whole kernel, plus tens of MB of firmware (already outside
  the image, DRIVER-MODEL.md §8.6).
- `panthor`, the Linlon display aggregate, the VPU and NPU drivers are Sky1-only and useless on
  every QEMU, bhyve, and x86 machine.

### 2.1 Measured, 2026-12-12

The GPU drivers were written after this design and are built in. Their text in the release kernels
(built 2026-12-10), attributed by the crate that leads each symbol's name, so approximate:

| Crates | x86_64 | aarch64 |
|---|---|---|
| `drmn`, `amdgpu`, `amd-kms`, `nvgpu` (plug-in cards: both ISAs) | 473 KB | 406 KB |
| `panthor`, `linlondp`, `sky1-dp`, `sky1-dp-tx`, `sky1-usbdp-phy` | none | 182 KB |
| **All that could be modules** | **473 KB of 8.1 MB (6%)** | **588 KB of 7.2 MB (8%)** |
| `sys/drm` (a class, stays built in) | 164 KB | 146 KB |

The saving is modest now and grows with the drivers: `amdgpu` has no compute or video engines yet,
and the Mac Pro's D700 driver ([GRAPHICS.md](GRAPHICS.md) §18), `msm`, and NVIDIA's engines are to
come.

The drivers use `sync`, `sched`, `vm`, `vfs`, `irq`, and `sysctl` directly, which a module
linked against the kernel does as they are (ADR-0037). `drmn` is one driver for AMD and NVIDIA:
loading what a machine needs means splitting it, as FreeBSD has `amdgpu.ko` and `nvidia.ko`.

## 3. Part 1: build-time selection by architecture

### 3.1 The rule

A driver is built into an architecture's kernel when FreeBSD builds it for that architecture: the
file is `standard` or `optional` in `sys/conf/files.<arch>` (or `files.x86` for amd64) and the
device appears in that architecture's `GENERIC`. FreeBSD is the reference, so the rule is cited,
not invented:

| Driver | FreeBSD | AbyssBSD x86_64 | AbyssBSD aarch64 |
|---|---|---|---|
| `isa`, `atrtc`, `attimer`, `hpet`, `acpi_timer` | `files.x86` / `files.amd64` | yes | no |
| `ichwd`, `amdsbwd` | `files.x86` | yes | no |
| `sbsa_gwdt`, xHCI described in ACPI (`generic_xhci_acpi`) | `files.arm64` | no | yes |
| Sky1 drivers (`sky1-*`, `cix-mbox`, `cdns-gpio`, `cdnc-i2c`) | `cdnc_i2c` in `files.arm64`; the others have no counterpart | no | yes |
| PCI and USB function drivers (`nvme`, `ahci`, `rge`, `xhci` on PCI, `virtio-*`, HID, `umass`) | `files` | yes | yes |
| ACPI devices (`acpi_button`, `acpi_thermal`, `acpi_ged`, `acpi_gpiobus`, CPPC, `uart`) | `files` | yes | yes |
| `iicbus` (with `acpi_iicbus`) and `iic` | `files` (amd64 builds them as modules) | yes | yes |

One driver crate may have entries in different tables: the `xhci` crate's PCI attachment is
common and its ACPI one is aarch64 only.

A driver for a device on a plug-in card (PCIe, USB) is in both, whatever machine it was written
for. A driver for an SoC block or a chipset is in its ISA only. The same rule applies to
`PLATFORMS`: `cix-sky1` is aarch64 only, and every aarch64 kernel has it (ADR-0020 decision 6
is unchanged within an ISA).

### 3.2 The mechanism

`kernel/table` holds one table per architecture, all of them compiled on the host:

```rust
// kernel/table/src/lib.rs (as built, 2026-11-10)
macro_rules! drivers { ($($isa:expr),*) => { &[acpi::DRIVER, /* … every common entry … */ $($isa),*] } }

#[cfg(any(target_arch = "x86_64", not(target_os = "none")))]
pub static X86_64: &[DriverDecl] = drivers![isa::ISAB, isa::ISA, atrtc::DRIVER, /* … */];
#[cfg(any(target_arch = "aarch64", not(target_os = "none")))]
pub static AARCH64: &[DriverDecl] = drivers![sbsa_gwdt::DRIVER, xhci_driver::ACPI, /* … */];
// PLATFORMS_X86_64 (empty) and PLATFORMS_AARCH64 (cix-sky1) likewise.

/// The table this kernel uses.
#[cfg(target_arch = "x86_64")]  pub use X86_64 as DRIVERS;
#[cfg(target_arch = "aarch64")] pub use AARCH64 as DRIVERS;
```

- Each ISA's table is one `static`: the common entries, written once in the `drivers!` macro,
  then the ISA's own. Order breaks no ties (the check forbids them), so the ISA's entries
  following the common ones changes nothing.
- The kernel itself names one arch-only driver crate, `sbsa-gwdt` (the GTDT watchdog nexus
  children in `kernel/src/devices.rs`). That dependency and code are aarch64 only.
- **Dependencies are gated so the host sees everything and a kernel target sees its own ISA.**
  Arch-only driver crates move to target-scoped dependencies:

  ```toml
  [target.'cfg(any(target_arch = "aarch64", not(target_os = "none")))'.dependencies]
  sky1-clk = { path = "../../platform/cix/sky1/clk" }
  [target.'cfg(any(target_arch = "x86_64", not(target_os = "none")))'.dependencies]
  ichwd = { path = "../../drivers/watchdog/ichwd" }
  ```

  On the host (`target_os = "linux"`, `"freebsd"`) every crate is present, so the tie check and
  the whole-machine corpus checks (ADR-0020 consequences) run over every table. On
  `*-unknown-none` only the ISA's crates are compiled.
- The host checks become per table: no unresolved tie **within** each architecture's table, and
  each corpus machine is checked against its own architecture's table and platforms (QEMU and
  bhyve x86 corpora against `X86_64`; QEMU aarch64 and the Orange Pi 6 Plus against `AARCH64`).
  A new check fails if an ACPI device of a corpus machine matches no driver in its ISA's table
  but does match one in another's: that is a driver placed in the wrong table. Another pins the
  difference between the tables to the ISA lists, so the common part cannot drift.
- The `kldstat`/`modfind` built-in list (`kernel/src/syscall/misc.rs` `MODULES`) stays as it is.
  It is a hand-written list of FreeBSD module names (file systems, GEOM classes, `bus/driver`
  pairs) and names no arch-only driver, so there is nothing to derive from the table yet.
- Driver crates themselves stay ISA-neutral and host-testable (DRIVER-MODEL.md G8, G9). No
  `cfg(target_arch)` appears in `drivers/` or `platform/`.

No Cargo features are introduced. There is exactly one configuration per ISA, so a feature matrix
would be untested surface. (The `#[cfg(feature = "nvme")]` sketch in DRIVER-MODEL.md §7.1 is
replaced by this.)

### 3.3 What Part 1 is not

There are no named kernel configurations (FreeBSD's `GENERIC`/`MINIMAL`). FreeBSD's `MINIMAL`
exists because its module system makes a small kernel plus modules practical; Part 2 gives the
same result for the drivers where it matters, without a second static configuration to test.

## 4. Part 2: loadable modules, overview

```
 build (xtask)                                 run time
 ─────────────                                 ────────
 drivers/amdgpu  ──┐                           kldload amdgpu   (rc kld_list, devmatch, loader)
 modules/amdgpu  ──┼─► amdgpu.ko  ─────────►   kern_linker: verify build id
                   │   (ET_DYN, PIC,              map RX/RW/RO, apply relocations, resolving
                   │    undefined symbols)        imports in the kernel's export table
 kernel tables  ───┴─► kernel                     call e_entry -> &ModuleDecl
                                                  register DriverDecls; manager reprobes
                                               kldunload: detach bindings (§10.2), drain,
                                                  wait epoch, unmap
```

The central choice (ADR-0037): **a module calls kernel functions by symbol**, as a FreeBSD KLD
does, within one build. It is a position-independent ELF image; what it does not define, the
loader finds in a table the kernel carries. Consequences:

- A driver moves into a module without changing its source.
- The kernel keeps fat LTO. It lists what modules may import in `#[used]` tables (§5.3), and the
  build fails on an import the kernel lacks.
- The linker resolves names: `RELATIVE`, `JUMP_SLOT` and `GLOB_DAT`. Calls go through the module's
  PLT, so there are no branch veneers and no placement constraint.
- Nothing is a stable ABI. Kernel and modules are one build (§6.2), so both see the same types.

ADR-0021 first chose modules that import nothing and call through `kapi` traits. The GPU drivers
were written against the kernel crates, and the spike (§11 question 9) showed that they can be
linked as they are.

## 5. Module boundary

### 5.1 Which drivers are modules

A driver or subsystem is built as a module when all hold:

- it is large (its text would be a significant fraction of the kernel), or most machines of its
  ISA never use it;
- nothing needed to reach mountroot depends on it (the console falls back to the EFI framebuffer
  through `fb-console`, and later `gop-kms`), **or the loader preloads it** (§7.1), as for `zfs`
  on a ZFS root;
- FreeBSD ships it as a module (`drm-kmod`'s `amdgpu.ko`, `i915kms.ko`, NVIDIA's `nvidia.ko`,
  base's `zfs.ko` and `pf.ko`).

Initial list: `amdgpu`, `nvgpu` (NVIDIA), `panthor`, `linlondp` (the Sky1 display aggregate: the
Linlon display processor, the DisplayPort transmitter, and the PHY only it uses), `zfs` and `pf`,
and later `msm` and the VPU and NPU drivers. `gop-kms` and `virtio-gpu` stay built
in: they are small, they are the test vehicles, and `gop-kms` is the console's handover target.

`sys/drm` itself (the class: files, GEM, KMS core, fences) is **built in**. FreeBSD splits it
into `drm.ko`; we do not need to, and a built-in class keeps every module dependency one level
deep (§8.3).

### 5.2 Crate layout

```
drivers/amdgpu/     the driver, unchanged: forbid(unsafe_code), DriverDecl
modules/amdgpu/     a shim crate (a library) with the entry point, which names its DriverDecls
sys/module/         ModuleDecl, BuildId, the shim's macro: entry point and allocator
lib/base/export/    the kernel's keep tables and witnesses, and the export table's format
```

**A module may not hold a second copy of kernel state.** Its link takes the module's own crates,
`core`, `alloc`, `compiler_builtins`, and pure crates; every kernel crate's function and static
that it uses stays undefined and is imported. Generic code instantiated for the module's own
types is the module's. `cargo xtask` checks that a module defines no symbol of a crate that has
statics, other than such instantiations.

The same driver crate links into the static kernel when it is listed in `DRIVERS` (G6).

### 5.3 What the kernel exports, and `ModuleDecl`

Today's LTO deletes or inlines most functions a module needs. Each kernel crate therefore names
them in a `#[used]` table, which keeps them as functions at their own names:

- A public item is named in the kernel crate's table; a private one in its own crate's.
- A `Drop` implementation cannot be named, so one that a module calls is `#[inline]` and calls a
  method of its own, which the table names.
- **A name is not enough.** Fat LTO changes how a local function is called, or how a local static
  is laid out, wherever it sees every use. It cannot where the address escapes into a table, so
  xtask exports a local symbol only if a table holds it. (A spike that resolved by name alone would
  have called `Arc::drop_slow` with one argument where the kernel's now takes two.)
- What the standard library keeps private cannot be named either. Where a module imports it, a
  **stand-in** is given instead: a kernel function with the same signature and effect, for
  `Arc::drop_slow` and the out-of-memory handler.
- A generic instantiation is named from the crate that instantiates it. Below `opt-level` 2 rustc
  shares one crate's instantiation with the crates that depend on it, so a module's own crates are
  built at 2 in the `dev` profile too (the root `Cargo.toml`): they make their own.
- `RawVec::grow_one` is private too, but writes through its one argument, so its convention cannot
  change and it is exported as it is. Where function merging has folded an instantiation into an
  identical one and its name is gone, a **witness**, a kernel function that calls it, shows what
  survived: the kernel is linked with `--emit-relocs`, and xtask reads the witness's call.

The kernel's export table (name and address, sorted) holds **exactly what the modules of its build
import**: a module loads into no other kernel, so nothing else would be looked up. `cargo xtask`
links the modules, finds each import in the kernel by name or through a witness, fails the build on
one it cannot find, and writes the table into the kernel image's `.abyss_exports` section. The
relocations that `--emit-relocs` kept are then removed. The finished kernel and its modules are in
`target/<target>/<profile>/out/`.

```rust
// sys/module
pub struct ModuleDecl {
    pub build: BuildId,                   // must equal the kernel's (§6.2)
    pub name: &'static str,               // "amdgpu", FreeBSD's module name
    pub version: i32,                     // MODULE_VERSION
    pub drivers: &'static [DriverDecl],   // offered to the matcher like DRIVERS
    pub depends: &'static [&'static str], // MODULE_DEPEND names; built-in ones are satisfied
    pub load: Option<Handler>,            // §5.4; an error unloads the module again
    pub unload: Option<Handler>,          // before anything is taken away; an error refuses
}                                         // S6 adds the PNP records of linker.hints (§8.2)
```

The module's `#[global_allocator]` forwards to kernel functions exported for it by name, and the
shim stands in for the marker rustc's allocator shim would define. Panics go to the kernel's handler,
an import like any other.

The `'static` lifetimes here are a lie that the linker makes true: the module's memory lives until
`kldunload` has proved nothing refers to it (§7). Every route by which the kernel can hold a
module reference is enumerated in §7.2.

### 5.4 Modules that are not drivers

`zfs` and `pf` attach to no device, so they have no binding, and §7 rests on bindings. They need:

- **A module context.** It owns what a subsystem registers, as a binding owns what a driver does: a
  file system type (`zfs`), a control device (`/dev/zfs`, `/dev/pf`), packet filter hooks, cloned
  interfaces (`pflog`, `pfsync`), sysctls, threads, callouts, and task queues. Unload revokes and
  drains them in a fixed order, through the same ledger. `ModuleDecl` gains a load handler that is
  given the context. `zfs` also needs an unload handler, to stop its own threads and caches before
  the ledger drains ([ADR-0038](adr/0038-openzfs.md)).
- **A refusal to unload.** `EBUSY` while a dataset is mounted, a volume has a device node or fault
  injection is on, as FreeBSD's `zfs.ko` answers; an imported pool alone does not refuse it. `pf` unloads as
  FreeBSD's does.
- **More exports.** VFS and vnodes, the buffer and page interfaces, GEOM providers for ZFS;
  mbufs, `ifnet`, and the filter hooks for `pf`. `pf`'s hooks are on the packet path, so their
  calls count against [ADR-0014](adr/0014-performance-parity-per-component.md).
- **C code, for ZFS.** The porting layer is Rust inside the module and is what imports kernel
  symbols; OpenZFS's C is compiled position-independent and linked into the same image, its calls
  into the layer resolved at link time. `BuildId` must include the C compiler and the C sources.

A module may have statics of its own (the driver's, or OpenZFS's). §5.2 forbids only a second
copy of the kernel's.

## 6. Building and verifying a module

### 6.1 Build

`cargo xtask build` builds the kernel and the shim of every module listed for the architecture
(`MODULES` in `xtask/src/module.rs`, which also names each module's own crates) in one Cargo
invocation, so every shared crate is compiled identically:

- xtask links each module itself with `rust-lld -shared`, from the shim's object and the
  libraries of the module's own crates, `core`, `alloc`, `compiler_builtins` and pure crates, with
  only the entry point exported, `--gc-sections`, and `-z separate-loadable-segments` so that
  `PT_GNU_RELRO` starts on a page.
- xtask checks the result: `ET_DYN`; relocations only `RELATIVE`, `JUMP_SLOT`, `GLOB_DAT` and the
  absolute 64-bit word (which only debug builds have, in tables of imported functions); every
  undefined symbol in the kernel's export table; no `DT_NEEDED`, `PT_INTERP`, TLS, or
  writable-and-executable segment; a page-aligned `PT_GNU_RELRO`.
- The file is `<name>.ko` in `/boot/kernel/` beside the kernel, which is where FreeBSD's
  `kern.module_path` looks first. `xtask image` installs it (S4).

### 6.2 Build identity

`BuildId` is a 32-byte hash, computed by xtask and passed to both the kernel and each module
through an environment variable read with `env!`: the `rustc -vV` output, the target, the profile,
`RUSTFLAGS`, and the sources of the workspace.

The kernel refuses a module whose `BuildId` differs, with `ENOEXEC` and a log line naming both
hashes. A kernel and its modules are one release unit, as FreeBSD's kernel and `/boot/kernel/*.ko`
are. Imported names also carry the hashes of the crates they come from, so a mismatched module
would fail to resolve as well; no layout table is needed.

## 7. Loading and unloading (`sys/kld`)

`sys/kld` parses and relocates a module file and numbers the loaded files and modules;
`kernel/src/kld.rs` maps, enters, registers and unmaps them; the system calls are in
`kernel/src/syscall/kld.rs` (FreeBSD's `kern_linker.c` and `kern_module.c` behavior).

### 7.1 Load

1. **Policy** (FreeBSD's `kern_kldload`): securelevel ≤ 0, `PRIV_KLD_LOAD`, the file resolved
   along `kern.module_path`, `EEXIST` if a module of that name is loaded or built in (today's
   behavior for built-ins, kept).
2. **Read and parse** with `lib/data/elf`. The file is untrusted input until verified: parse errors are
   `ENOEXEC`, never a panic, and the parser is fuzzed.
3. **Relocate** a copy of the image, in ordinary memory, for the address it will have:
   `base + addend` for each `RELATIVE` entry, and for each `JUMP_SLOT` and `GLOB_DAT` the address
   of its name in the kernel's export table; a name that is not there is `ENOEXEC`, logged. A
   relocation into the text is refused.
4. **Map** it into a kernel VA region with a guard page on each side: the pages are filled
   through the direct map and mapped once, text `RX`, read-only and RELRO data `R`, data and BSS
   `RW`. No page is ever both writable and executable, or remapped.
5. **Enter**: call `e_entry`, which returns the `ModuleDecl`. Compare `BuildId` before reading
   anything else of it, then check `depends`. Any failure unmaps and returns `ENOEXEC` or `ENOENT`
   (missing dependency, as FreeBSD).
6. **Register**: the `DriverDecl`s join the matcher as a new source (DRIVER-MODEL.md §14). The
   host tie check already covers them (§9). The device manager offers every unbound node to the
   new drivers, FreeBSD's `devclass_driver_added`, and attaches through the normal graph order.
   A node a module driver outranks while it is bound to a built-in driver is **not** rebound,
   as on FreeBSD; `devctl set driver` does that explicitly.
7. `kldstat` now shows the file with its modules.

The loader can do steps 2–4 before the kernel runs (`amdgpu_load="YES"` in `loader.conf`), handing
the mapped, unrelocated image over in `bootproto` as FreeBSD's preloaded modules are; the kernel
then runs steps 5–7 at the same point it starts the device manager. This is a later step (§10);
`kld_list` in `rc.conf` is enough for GPU drivers, since nothing before multi-user needs them.

### 7.2 What can point into a module

The kernel reaches module code and data only through these, all created through a binding or the
module record:

| Reference | Created by | Released by |
|---|---|---|
| A `DriverDecl` in the matcher | step 6 | removal from the matcher, under the topology lock |
| A binding (the driver's state, its vtables) | attach | detach (DRIVER-MODEL.md §10.2) |
| Interrupt handlers, callouts, task-queue entries, threads | the binding's context | detach's async teardown step |
| Class publications (`/dev/dri/*` cdevs, sysctl nodes, KMS objects) | the binding | detach's revoke step (gates) |
| `&'static dyn` objects in user-visible handles | a publication | the gate: after revocation no call reaches the object; the handle may outlive the module but holds no module pointer (§7.4) |
| `&'static str` and other borrowed module data | registration | must be copied into kernel memory at registration if it can outlive the module (driver names, sysctl descriptions) |
| Fences and dma-bufs exported to other devices | the binding | §7.5: none is left once no graphics object is |
| A sysctl handler or write running outside the tree's lock | a driver's node | the node goes at detach; unload waits for the calls already made |
| The graphics card's interrupt handler, held by `vgapci` | the driver's start | the driver's stop (`clear_sink`, which waits for the calls inside), whether or not its interrupts came up |
| The Mac's power limit listener, held by `asmc` | the driver's watching thread | that thread, before it ends; unload waits for the thread |
| The text of a failed attach, kept in the node's state | attach | copied on the way in |
| Lock classes counted for contention | a contended lock | forgotten before the file is unmapped |

Rules:

- A module registers only through a binding or its module context, which release what they took.
  A module calls the kernel directly, so the types no longer prevent a kernel function from
  keeping a pointer some other way: each exported function that takes a `'static` reference is
  reviewed for it when it is added to a table.
- Module data that a kernel structure must keep past detach (a driver's name in a devclass that
  outlives it, a lock class's name) is copied on registration.

### 7.3 Unload

`kldunload` (FreeBSD's `MOD_UNLOAD`, `devclass_delete_driver`):

1. Remove the module's `DriverDecl`s from the matcher so nothing new binds.
2. Detach every binding of each of its drivers, children first, through the framework's fixed
   sequence: revoke publications, stop, tear down async sources, drop, check the ledger
   (DRIVER-MODEL.md §10.2). Detach cannot fail in this model, but a class can decline
   unload while its devices are in use, as the graphics class does (§7.5).
3. Wait one grace period of every epoch and for the module's **code reference count** to reach
   zero. Each entry from the kernel into module code through one of its trait objects or function
   pointers (in practice the per-binding gate already counts these) holds it; a thread blocked inside the module (a
   sleeping driver call) holds it. Revoking publications waits for those calls, before the stop
   step, so a driver's wait for its device has a time limit.
4. Unmap. Leftover counts after a bounded wait are a framework bug, reported by verifier mode
   (DRIVER-MODEL.md §13.1) with the holder named; the module stays mapped and `kldunload` returns
   `EBUSY` rather than unmapping live code.

The ledger and gates already exist for detach; §7 adds the module code count and the epoch wait.
This is the part of the design that FreeBSD lacks (its KLD unload relies on each driver's detach
being correct) and that the driver model makes tractable.

### 7.4 After unload

User handles that outlive the module (an open `/dev/dri/card0` under `-f`) are gated: calls
return `ENODEV`, mappings fault to `SIGBUS`, and close runs class code only. Reloading the module
rebinds the device as a new attach; old handles stay dead.

A plain character device a module driver publishes (`StartCx::publish_dev`) is a node the kernel
owns, which forwards `read`, `write` and `ioctl` and nothing else. Once revoked they return
`ENXIO`, as FreeBSD's destroyed devices do.

### 7.5 Graphics modules

A graphics driver gives userland objects that keep its code alive past detach: an open file, a
buffer, a synchronization object, a fence file, each able to call back into the driver when it is
closed, mapped or polled. Rather than revoke them one by one, **a module that depends on `drmn`
stays while any of them exists**:

- `sys/drm` counts them. `drm::quiesce()` succeeds only at zero and refuses new opens (`ENXIO`)
  until the unload is over; otherwise `kldunload` returns `EBUSY`. **`kldunload -f` is refused
  too**, a deviation from §7.3: revoking what a program holds safely is not done. Stop the
  compositor, then unload. The count is of every card's objects, so a session on one vendor's card
  also holds the other's module.
- A mapping is not counted: it holds the memory object the core made, not the buffer, and reaches
  no driver code.
- What a display still shows after its client has gone is not userland's. `quiesce` first asks each
  card with no open file to let go of it (`DrmDriver::release_display`): the driver puts the console
  back, and the core forgets the committed state. A display that cannot show the console again keeps
  the buffers, and the module stays.
- Showing the console is only half of it: a detach must not then take the signal away. Where the
  drivers behind a display leave with it (`linlondp`'s transmitter and PHY), `komeda`'s stop leaves
  the output lit, as firmware hands one over: the clock enables stay counted for the next attach to
  take over (`ClockHandle::leave_enabled`), the link and PHY are not shut down, and that attach
  adopts the running link.
- The registry owns each card from `register` to `unregister`, and device nodes hold it weakly.

What is left after the drivers are detached is waited for, for up to 10 seconds, after which
`kldunload` returns `EBUSY` with the file still mapped (and can be asked again). In this order,
since each can start the next:

- every sysctl handler that was running outside the tree's lock returned;
- every unregistered card freed;
- every thread started with a closure whose code is in the module exited (`sched` notes where each
  one's code is, so a driver's thread need not be joined to be safe).

A driver's detach must also leave the **device** with nothing to read or write, since its memory is
freed next. `amdgpu` closes a gate that every trigger and every thread that touches the chip goes
through, waits for those inside, and only then stops the interrupts and the display. It then halts
the engines the start-up set running, since the security processor's memory, which holds their
firmware, is given back next; the next load sends the firmware again whenever it has no such memory
of its own, whatever the run-list controller's boot-complete bit says. It turns bus mastering off
last, so whatever an engine still has mapped, nothing leaves the device. `nvgpu` registers no flush
page once released.

Nothing built in keeps a pointer into a driver: the card's `hw.dri` and `dev.drm` nodes are made
and removed by `sys/drm`, firmware images and tunables are read through `sys/drm`'s environment
rather than through a function the kernel puts into the driver, `vgapci`'s interrupt sink can be
removed, and `asmc` calls its listeners under its lock.

`drmn`, FreeBSD `drm-kmod`'s name for the framework (`drm.ko`), is built in; `amdgpu`, `panthor`
and `linlondp` depend on it. `nvgpu` makes no graphics objects yet, and does not.

**Run on the Orange Pi 6 Plus (2026-12-13):** `linlondp` and `panthor` load by `kld_list` and by
hand, Sway renders on the Mali at 60 Hz, `kldunload` and `kldunload -f` are refused while it runs,
and after it exits both unload, the console stays on the monitor and goes on drawing, and they
reload and run Sway again, twice over, with no leaked grant and no IOMMU fault logged. Card and
render node numbers follow the load order, so scripts find a card by `hw.dri`, not by number. The
board found two defects QEMU could not: `komeda`'s hot-plug callback held the card, so the unload
failed, and the unload left the monitor without a signal.

**Run on the X870E (2026-12-13):** `nvgpu` loads and unloads twice. `amdgpu` loads, takes the
screen from the firmware card, renders through `radeonsi` under Sway, refuses to unload while Sway
runs, unloads with the console left on the monitor, and renders again on each of three reloads. Its
first reload had no 3D (the kernel interface queue never read its ring), which the halt above fixed.

**Open:** each `linlondp` load keeps one more console framebuffer (7 MiB at 1680x1050), never
freed; and with `linlondp` unloaded nothing answers a monitor being unplugged and plugged back.

## 8. Userland

### 8.1 Syscalls and sysctls

`kldload`, `kldunload`, `kldunloadf`, `kldfind`, `kldnext`, `kldstat`, `kldfirstmod`, `kldsym`
(answers `ENOENT`: modules export no symbols), `modnext`, `modfnext`, `modstat`, `modfind`, and
`kern.module_path`, as FreeBSD 15.1, checked by differential tests of `kldstat -v`,
`kldload`/`kldunload` exit codes and messages, and `kldxref`. Built-in modules keep their current
answers (the kernel file, id 1).

### 8.2 Automatic loading: `devmatch`

FreeBSD loads drivers for unclaimed devices with `devmatch(8)`, run from `devd` on `nomatch`
events and at boot (`rc.d/devmatch`), reading the PNP tables that `kldxref` writes to
`/boot/kernel/linker.hints` from each `.ko`'s `MODULE_PNP_INFO`. Stock `devd`, `devmatch`,
`rc.d/devmatch` and `rc.d/kldxref` do the same here.

- Each `.ko` carries FreeBSD's records (`sys/sys/module.h`): the section `set_modmetadata_set`
  with the module's name, its version, and a PNP table for each bus. `module!` makes them at
  compile time from the drivers' match tables (`sys/module/src/pnp.rs`), so the two cannot
  differ: `acpi` tables from `_HID`s, `pci` tables from PCI IDs, `vgapci` tables from the
  class of the child a graphics driver matches.
- xtask writes `linker.hints` from those records, installed with the modules (images and
  `deploy`). It is byte for byte what FreeBSD 15.1's `kldxref` writes from the same files, so a
  `kldxref` run on the installed system changes nothing.

**A graphics card loads with no configuration, which FreeBSD 15.1 does not do.** There `vgapci`
attaches to the card and adds a child named `drmn`; `devmatch` skips attached and named devices,
so `drm-kmod` asks for `kld_list="amdgpu"` in `rc.conf`. Here `vgapci`'s child has no name until
a driver claims it, and its `pnpinfo` is the card's PCI identity, so `devmatch` matches it on bus
`vgapci`. `amdgpu` and `nvgpu` choose their chip by reading it, so their tables name their
vendor and any device; a chip a driver does not know is left to the firmware's display.
`devmatch_blocklist` and `devmatch_enable="NO"` in `rc.conf` turn this off, and `kld_list` still
works. A driver's unit (`drmn0`) is taken when it attaches, so two graphics cards are numbered
in the order their modules load, where FreeBSD numbers them as `vgapci` finds them.

### 8.3 Dependencies

`MODULE_DEPEND` names resolve against built-in modules first (always satisfied, as today) and
then loaded ones. Since classes are built in (§5.1), driver modules depend only on the kernel.
Module-to-module dependencies (a module exporting services to another) are not in this design;
they would need a module to export symbols as the kernel does, and are deferred until a driver
needs one.

## 9. Testing

- **Host**: the per-architecture tie checks and corpus checks of §3.2; the tie check over each
  table plus every module of that architecture; `lib/data/elf` relocation and verification against
  generated and hostile objects (fuzzed); xtask's import check; the
  `linker.hints` encoder against files `kldxref` produced on the build server.
- **Boot tier (QEMU)**: the test module `ktest_edu` (`drivers/misc/edu`, a driver for QEMU's
  `edu` device) is loaded, attaches, serves I/O, and is unloaded, both ISAs. A load–unload stress
  loop under I/O and with an open device node, with verifier mode on, before any GPU module
  exists. `tests/user/kld.c` does this and the negative cases; the boot cases `x86_64-kld` and
  `aarch64-kld` run it alone, verifier on, and end with the securelevel refusal. `xtask` puts
  the test modules on the test kernels' memory disk, with the damaged copies it makes of one.
  `ktest_edu` also has a thread it does not join and a slow sysctl, so the stress loop unloads
  with both to wait for. `ktest_spl` (`modules/ktest-spl`) is `zfs.ko`'s porting layer with a
  test of it in C (ZFS.md §8 step 3). `amdgpu` is on the memory disk too: it binds nothing in a guest, and with
  the firmware framebuffer's card open `kldunload` of it must answer `EBUSY`, forced or not.
- **`devmatch`** (S6): the multi-user boot, both ISAs, has QEMU's `edu` device and the test
  module among the installed ones; stock `devmatch` loads it, names `amdgpu` and `nvgpu` for
  their cards, and stock `kldxref` writes the same `linker.hints`. On the X870E, with nothing
  configured, `amdgpu` and `nvgpu` load at boot. `i915kms` (2026-12-23) is chosen the same way, for any Intel graphics;
  `vgapci` gives it only the chips it knows.
- **Negative**: a module from another build (`ENOEXEC`), a tampered relocation (`ENOEXEC`), an
  unknown import, an unaligned RELRO, a missing dependency (`ENOENT`), load above securelevel 0 (`EPERM`).
- **Differential**: `kldload`/`kldstat`/`kldunload`/`devmatch -p` transcripts against FreeBSD
  15.1 in bhyve, with a FreeBSD module of the same name where one exists.

## 10. Phasing

S1 (per-architecture tables, §3) was done on 2026-11-10. The rest is Release 2 work
([ADR-0036](adr/0036-release-2-loadable-modules.md)), in this order:

| Step | When | Work | Exit |
|---|---|---|---|
| **S2** Boundary spike | Done 2026-12-12 | §11 questions 8 and 9 (`spikes/boundary` and `spikes/kmod` on `spike/boundary`) | ADR-0037 |
| **S3** Exports | Done 2026-12-12 | The `#[used]` tables and witnesses of §5.3; the kernel's export table; `sys/module`; xtask links `panthor` as a module and checks its imports | A `panthor.ko` whose imports all resolve; the kernel passes its tests and performance gates |
| **S4** Load and unload | Done 2026-12-12 | `sys/kld`, the build path of §6, the syscalls of §8.1, code counts and the epoch wait (§7.3), the test module | §9's boot and negative cases pass on both ISAs, with load–unload stress |
| **S5** GPU modules | Done 2026-12-13, run on the Orange Pi 6 Plus and the X870E | `drmn` split by vendor; `amdgpu`, `nvgpu`, `panthor`, `linlondp`, each still linkable built in (G6); what the kernel holds of them, and unload (§7.5) | The kernels carry none of them; `kld_list` brings up Sway |
| **S6** `devmatch` | Done 2026-12-13, run on the X870E (the Orange Pi's ACPI tables not yet) | `linker.hints`, `MODULE_PNP_INFO` records | A GPU loads with no configuration |
| **S7** `pf` | With RELEASE2.md §10's `pf` | The module context (§5.4); `pf` written as a module | `rc.d/pf` loads it; the network gate passes with it loaded and without |
| **S8** Preload and `zfs` | With M-Z | `loader.conf` `*_load`, the `bootproto` handover, `zfs.ko` | A ZFS root boots with `zfs_load="YES"`; a UFS system carries no ZFS code |


## 11. Open questions

1. **`cdylib` on `*-unknown-none`.** Answered by the spike (branch `spike/modules`, `spikes/kmod/README.md`)
   (2026-11-10, Rust 1.99): both built-in targets refuse `cdylib`. A `no_main` bin linked as a
   static PIE works on both ISAs on stable, with `_start` as `e_entry` and no dynamic symbols;
   §6.1 now specifies it. The spike loads, runs, unloads, and refuses modules on x86_64 and
   aarch64 with a `no_std` harness built for the same targets.
2. **Allocator and panic forwarding.** Forwarding works (spike). A per-module allocation ledger
   (for leak reports at unload) cannot count at the forwarding layer, because ownership crosses
   the boundary: the module allocates its `Box<dyn Binding>` and the kernel frees it on detach.
   It must tag allocations by origin. Is that worth a header per allocation? Proposed: yes in
   verifier mode only.
3. **Cross-device objects.** A dma-buf or fence exported by a module driver and imported by a
   built-in one (scanout of a `panthor` buffer on the Linlon display, if they are separate
   modules) must not keep module code alive. GRAPHICS.md §4.4 and §5 should place every such
   object's ops in `sys/drm` with the driver reached only through its binding. To confirm when
   GRAPHICS.md is finalized.
4. **`linker.hints` from `kldxref`.** Answered 2026-12-13 (S6): the `.ko` files carry the
   records, and FreeBSD 15.1's `kldxref` writes the same bytes xtask does (§8.2).
5. **KVA placement.** No placement constraint is needed for correctness (no kernel symbols are
   imported), but should modules sit near the kernel for TLB and branch-predictor locality, and
   does that matter at GPU-driver call rates? Measure in S3, don't assume.
6. **Firmware with modules.** A module and its firmware images both live under `/boot`. Should
   `xtask image` install firmware only for modules installed, or always? Probably always; firmware
   is selected by GPU ID at attach (DRIVER-MODEL.md §8.6).
7. **Do any non-GPU drivers want to be modules?** Candidates: Wi-Fi (the X870E's WIFI7), Bluetooth,
   the VPU and NPU. Decide per driver against §5.1, not by default.
8. **C in a module** (§5.4). Answered for both ISAs by the second spike (branch `spike/boundary`,
   `spikes/boundary/README.md`): it works, with C standing in for OpenZFS. The question was: does a static PIE of Rust and C build on both ISAs with
   only `RELATIVE` relocations, no TLS, and no undefined symbols? RV64 too, once Phase 12 has a
   kernel.
9. **Is "no kernel symbols" still the right boundary?** The choice was made before the GPU drivers
   existed. The alternative is modules with undefined symbols that the kernel resolves at load, as
   FreeBSD's linker does: driver source stays mostly as it is, but the kernel must keep and export
   symbols (limiting LTO), the linker needs symbol relocations and branch veneers, and it is not
   known that Cargo on stable can build a module that leaves a dependency's code to the kernel.
   Spike both on `panthor` (S2). ADR-0021 decision 3 stands unless the spike says otherwise.
   **Decided** 2026-12-12 by [ADR-0037](adr/0037-symbol-linked-modules.md): symbol linking, with
   `#[used]` tables. It needs no driver source change; the other way of keeping the symbols, LTO in
   the linker, fails the performance gate.
10. **References into a module from kernel registries.** Answered 2026-12-13 by an audit of
    what the built modules import and what the kernel keeps of it (§7.2): none dangles. The
    witness holds a lock class only while its lock is held. The imports show every kernel static
    a module reaches, but not what code compiled into a module stores through a reference the
    kernel hands it, so a new such reference is reviewed where it is added.
11. **Generic instantiations the compiler folds away.** Answered 2026-12-12 by witnesses (§5.3).
    Open within it: xtask must find the witnesses it needs from a module's unresolved imports, and
    a generic type a module can name may still have no witness until one is written.