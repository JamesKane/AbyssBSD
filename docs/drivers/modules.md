# Source layout, driver selection and loadable modules

Status: built

Where drivers, libraries and platform code live; which of them each kernel carries; loadable
modules; and the platform crates that hold vendor knowledge. The framework they plug into is the
[Driver model](model.md).

## 1. Goals and non-goals

| # | Goal |
|---|---|
| G1 | **One kernel per architecture boots every supported machine** of that architecture with no board option. Selection is by ISA, never by board |
| G2 | **The driver set is reviewable code**: tables, not linker sections |
| G3 | **Host checks see every driver**: the match-tie and corpus checks cover every architecture's table and every module |
| G4 | **FreeBSD's userland view of modules**: `kldload`, `kldunload`, `kldstat`, `modfind`, `kern.module_path`, `kld_list`, `loader.conf` `*_load`, `devmatch(8)`, `linker.hints` |
| G5 | **Unload is safe**: no code or data of an unloaded module is reachable, using the framework-owned detach |
| G6 | **A driver crate is the same source built in or as a module** |
| G7 | **No performance cost** on the static kernel, and none on a module's data path beyond calls through its PLT |
| G8 | Stable Rust, built-in targets, no external crates, both ISAs |

Non-goals:

- Loading FreeBSD `.ko` files.
- A stable driver ABI. A module loads only into a kernel of its own build (§6.2).
- Third-party or out-of-tree modules. Every module is a workspace crate built by `cargo xtask`.
- Per-board kernels. A machine that needs a driver removed to boot has a driver bug.
- Modules for small drivers. Storage, network, input, USB, buses, timers, consoles and everything
  needed to mount a UFS root stay built in (§5.1).

## 2. Source layout

| Path | Holds |
|---|---|
| `drivers/<class>/<name>/` | Drivers by what the hardware is: `block`, `net`, `usb`, `gpu`, `sound`, `input`, `char`, `bus`, `gpio`, `iommu`, `time`, `watchdog`, `monitoring`, `misc` |
| `drivers/gpu/<maker>/` | `amd`, `arm`, `cix`, `intel`, `nvidia`, `virtio`, `firmware`, `common`, plus `vgapci` |
| `<driver>/hw`, `<driver>/driver` | A driver's pure, host-tested hardware logic beside the driver (no `unsafe`, no kernel dependencies) |
| `platform/<vendor>/<soc or family>/description/` | A platform description (§10): data only, no `unsafe`, no kernel dependencies |
| `platform/<vendor>/<soc or family>/<name>/` | Drivers for blocks that exist only in that SoC or board (clocks, power domains, pins, resets, syscons, timers, mailboxes; Apple's SMC). A block licensed to many chips stays under `drivers/<class>`, and so does a display or USB block |
| `lib/base`, `lib/data`, `lib/fs`, `lib/firmware`, `lib/cpu`, `lib/protocol` | Libraries that are not one driver's hardware logic: types and utilities; checksums, ciphers and formats; file systems; firmware tables and languages; page tables and CPU features; device and terminal protocols. `lib/pcm` is audio |
| `modules/<name>/` | Loadable module shims (§5.2) |
| `sys/`, `kernel/`, `arch/`, `boot/`, `tools/`, `xtask/` | Outside this taxonomy |

Within a package that serves several kinds of hardware (`amdgpu`: Southern Islands `si/`, RDNA2
`rdna2/`), each kind has its own subdirectory and the top names no one kind's registers.

Moving a file changes the depth of relative paths. A test that skips when its file is missing then
passes, so after a merge across a move, check that every relative path reaches something.

## 3. Build-time selection by architecture

### 3.1 The rule

A driver is in an architecture's kernel when FreeBSD builds it for that architecture
(`sys/conf/files.<arch>` or `files.x86`, and `GENERIC`).

| Drivers | x86_64 | aarch64 |
|---|---|---|
| `isa`, `atrtc`, x86 timers, `ichwd`, `amdsbwd` | yes | no |
| `sbsa_gwdt`, ACPI-described xHCI, Sky1 drivers (`sky1-*`, `cix-mbox`, `cdns-gpio`, `cdnc-i2c`), Qualcomm pins and I²C (`tlmm`, `geni-iic`), `acpi-tad` | no | yes |
| PCI and USB function drivers, ACPI device drivers, `iicbus` and `iic` | yes | yes |

A driver for a plug-in card (PCIe, USB) is in both; one for an SoC block or chipset only in its
ISA. One crate may have entries in both tables (xHCI: PCI common, ACPI aarch64 only). Platforms
follow the same rule, and every kernel of an ISA has all of that ISA's platforms.

### 3.2 The mechanism

`kernel/table` holds one table per ISA (`X86_64`, `AARCH64`, built by a `drivers!` macro from the
common entries plus the ISA's own), and `PLATFORMS_X86_64` / `PLATFORMS_AARCH64`. `DRIVERS` and
`PLATFORMS` are the target's. Order breaks no ties, since ties are forbidden.

- Arch-only driver crates are target-scoped dependencies that every host build also sees:
  `[target.'cfg(any(target_arch = "aarch64", not(target_os = "none")))'.dependencies]`. So the host
  checks cover every table, and a kernel target compiles only its ISA's crates.
- Host checks are per table: no unresolved tie within a table (also with that ISA's modules added);
  each corpus machine is checked against its own ISA's table and platforms; an ACPI device matching
  no driver in its ISA's table but one in another's fails (wrong table); and the difference between
  tables is pinned to the ISA lists.
- No Cargo features and no named kernel configurations: there is one configuration per ISA, so a
  feature matrix would be untested surface. No `cfg(target_arch)` appears in `drivers/` or
  `platform/`.

## 4. Loadable modules: overview

```
 build (xtask)                            run time
 drivers/amdgpu  ─┐                       kldload amdgpu (kld_list, devmatch, loader)
 modules/amdgpu  ─┼─► amdgpu.ko ───────►  verify build id, map, relocate against the
 kernel tables  ──┴─► kernel                kernel's export table, call e_entry -> ModuleDecl,
                                            register drivers; the manager reprobes
                                          kldunload: detach, drain, wait, unmap
```

A module calls kernel functions **by symbol**, as a FreeBSD KLD does, within one build. It is a
position-independent ELF image; the loader finds what it does not define in a table the kernel
carries. So a driver moves into a module without source changes, the kernel keeps fat LTO, and
there is no stable ABI: kernel and modules are one build and see the same types. Calls go through
the module's PLT, so there are no veneers or placement constraints. Doing the LTO in the linker
instead (`linker-plugin-lto`) keeps the symbols too but fails the performance gate, so do not switch
to it.

## 5. Module boundary

### 5.1 Which drivers are modules

A module is large or most machines of its ISA never use it; nothing needed to reach mountroot
depends on it, or the loader preloads it (§7.1); and FreeBSD ships it as a module.

| Module | ISAs | Notes |
|---|---|---|
| `amdgpu`, `nvgpu` | both | `drmn` is split per vendor (`drivers/gpu/{amd,nvidia,intel}/drmn`) |
| `i915kms` | x86_64 | |
| `panthor`, `linlondp` | aarch64 | `linlondp` holds the display processor, DisplayPort transmitter and PHY |
| `msm` | aarch64 | The Adreno 690 of the Radxa Dragon Q8B, as far as it is built |
| `zfs` | both | C code plus a Rust porting layer ([ZFS](../storage/zfs.md)); installed systems preload it with `zfs_load` |
| `accf_data`, `accf_http`, `accf_dns`, `accf_tls` | both | Accept filters ([networking](../net/networking.md) §14) |
| `pf`, `pflog` | both | Loaded where `rc.conf` says `pf_enable` ([pf](../net/pf.md)) |
| `ktest_edu`, `ktest_nodep`, `ktest_fs`, `ktest_spl` | both | Test only |

The list is `MODULES` in `xtask/src/module.rs`. Built in: `sys/drm` (so every driver module depends
only on the kernel), `gop-kms` (the console's handover target) and `virtio-gpu` (small, the test
vehicles).

### 5.2 Crate layout

```
drivers/…            the driver, unchanged: forbid(unsafe_code), DriverDecl
modules/<name>/      a shim library with the entry point, naming its DriverDecls or handlers
sys/module/          ModuleDecl, BuildId, the `module!` macro: entry point, allocator, PNP records
lib/base/export/     the kernel's keep tables and witnesses, and the export table's format
```

**A module may not hold a second copy of kernel state.** Its link takes the module's own crates
(listed in `MODULES`), `core`, `alloc`, `compiler_builtins` and pure crates; every kernel crate's
function and static it uses stays undefined and is imported. Generic code instantiated for the
module's types belongs to the module. A module may have its own statics. The same driver crate links
into the static kernel when a table lists it.

### 5.3 What the kernel exports, and `ModuleDecl`

LTO deletes or inlines most functions a module needs, so each kernel crate names them in a
`#[used]` table:

- A public item is named in the kernel crate's table, a private one in its own crate's.
- A `Drop` impl cannot be named, so one a module calls is `#[inline]` and calls a method that is
  named.
- **A name is not enough.** Fat LTO changes a local function's calling convention, or a local
  static's layout, wherever it sees every use. It cannot when the address escapes into a table, so
  xtask exports a Rust symbol only if a table holds it.
- **The rule is the same in every build.** A debug kernel still has every function under its own
  name, but xtask does not give a module one that no table holds: a debug build fails on the
  import a release build would fail on, and lists every module's at once. A small function a
  module calls (an accessor, a constructor, a `Drop`) is therefore `#[inline]`, so that the module
  has its own copy whatever the optimizer decides, and what it calls in turn is named or inline.
- Private standard-library functions cannot be named. `Arc::drop_slow` and the out-of-memory
  handler get **stand-ins**: kernel functions with the same signature and effect.
- A generic instantiation is named from the crate that instantiates it. Below `opt-level` 2 rustc
  shares instantiations with dependents, so a module's own crates are built at 2 in `dev` too: the
  workspace's `Cargo.toml` lists each, and `cargo xtask check` fails on one it lacks.
- `RawVec::grow_one` is private but writes through its one argument, so it is exported as is. Where
  function merging folded an instantiation into an identical one, a **witness** (a kernel function
  that calls it) shows the survivor: the kernel links with `--emit-relocs` and xtask reads the call.

The export table (sorted name and address, in section `.abyss_exports`) holds exactly what the
modules of the build import. xtask links the modules, resolves each import by name or witness, fails
the build on one it cannot find, writes the table into the kernel image and strips the kept
relocations. Outputs are in `target/<target>/<profile>/out/`.

`ModuleDecl` (`sys/module`):

| Field | Meaning |
|---|---|
| `build` | `BuildId`, which must equal the kernel's (§6.2) |
| `name`, `version` | FreeBSD's module name and `MODULE_VERSION` |
| `drivers` | `DriverDecl`s offered to the matcher |
| `depends` | `MODULE_DEPEND` names; built-in ones are satisfied |
| `load` | Handler; an error unloads the module again (after `unload`) |
| `unload` | Run before anything is taken away; an error refuses the unload. It copes with a partly failed `load`. A module with drivers has none |

The module's `#[global_allocator]` forwards to exported kernel functions; panics go to the kernel's
handler, an import like any other. The `'static` lifetimes are made true by unload (§7).

### 5.4 Modules that are not drivers

`zfs` and `pf` attach to no device, so they use `load` and `unload`. Their registrations (a file
system type, a control device, packet filter hooks, cloned interfaces, sysctls, threads, callouts,
task queues) are revoked and drained before the module goes. `zfs.ko` answers `EBUSY` while a
dataset is mounted, a volume has a device node or fault injection is on, as FreeBSD's does; an
imported pool alone does not refuse. Its OpenZFS C is compiled position-independent and linked into
the same image, calling into the Rust porting layer, which is what imports kernel symbols.

## 6. Building and verifying a module

### 6.1 Build

`cargo xtask build` builds the kernel and each listed module's shim in one Cargo invocation, so
shared crates compile identically. xtask then links each module with `rust-lld -shared` (entry point
the only export, `--gc-sections`, `-z separate-loadable-segments` so `PT_GNU_RELRO` starts a page)
and checks the result: `ET_DYN`; relocations only `RELATIVE`, `JUMP_SLOT`, `GLOB_DAT` and the
absolute 64-bit word (only debug builds have the last); every undefined symbol in the export table;
no `DT_NEEDED`, `PT_INTERP`, TLS or writable-and-executable segment; page-aligned `PT_GNU_RELRO`.
The file is `<name>.ko` in `/boot/kernel.ABYSSBSD/` beside the kernel.

### 6.2 Build identity

`BuildId` is a SHA-256 over `rustc -vV`, the C compiler's identity, the target, profile, `ktest`
setting, the `*RUSTFLAGS` and `CARGO_PROFILE_*` variables, and the workspace sources (C included).
It reaches kernel and modules as `ABYSS_BUILD_ID`. A module with another id is refused (`ENOEXEC`,
both ids logged). A kernel and its modules are one release unit. Imported names also carry crate
hashes, so a mismatch would fail to resolve too.

## 7. Loading and unloading

`sys/kld` parses and relocates a module and numbers files and modules; `kernel/src/kld.rs` maps,
enters, registers and unmaps; the system calls are in `kernel/src/syscall/kld.rs`.

### 7.1 Load

1. **Policy** (`kern_kldload`): securelevel ≤ 0, `PRIV_KLD_LOAD`, the name searched as `<name>.ko`
   and `<name>` in `kern.module_path`, `EEXIST` if loaded or built in.
2. **Parse** with `lib/data/elf`. The file is untrusted: errors are `ENOEXEC`, never a panic; the
   parser is fuzzed.
3. **Relocate** a copy in ordinary memory for its final address. A name not in the export table is
   `ENOEXEC`, logged. A relocation into the text is refused.
4. **Map** into a kernel VA region with guard pages: filled through the direct map and mapped once,
   text `RX`, read-only and RELRO `R`, data and BSS `RW`. No page is ever writable and executable,
   or remapped.
5. **Enter** `e_entry`, which returns the `ModuleDecl`. Compare `BuildId` before reading anything
   else, then check `depends` (`ENOENT` if missing). A failure unmaps.
6. **Register**: the manager offers every unbound node to the new drivers
   (`devclass_driver_added`) and attaches in graph order. A node bound to a built-in driver is not
   rebound even if the new driver outranks it (`devctl set driver` does that).
7. `kldstat` shows the file and its modules.

**Preload.** The loader reads the modules `loader.conf` asks for (`name_load="YES"`, and `zfs.ko`
for a ZFS root) into boot data, at most 8. The kernel loads them (steps 2–7) before mounting root,
since root may be one of theirs.

### 7.2 What can point into a module

| Reference | Released by |
|---|---|
| A `DriverDecl` in the matcher | removal under the topology lock |
| A binding (state, vtables) | detach |
| Interrupt handlers, tasks, threads | detach's async teardown |
| Class publications (cdevs, sysctls, KMS objects) | detach's revoke step (gates) |
| `&'static dyn` objects in user handles | after revocation no call reaches the object; the handle holds no module pointer |
| Borrowed module data (`&'static str`) | copied into kernel memory at registration if it can outlive the module (driver names, sysctl descriptions, lock class names, failure text) |
| Fences and dma-bufs exported to other devices | §7.5: none is left once no graphics object is |
| A sysctl handler running outside the tree's lock | unload waits for calls already made |
| The graphics card's interrupt handler, held by `vgapci` | the driver's stop (`clear_sink`, waiting for calls inside) |
| The Mac's power-limit listener, held by `asmc` | the watching thread, before it ends; unload waits for it |
| Lock classes counted for contention | forgotten before unmapping |

A module registers only through a binding or its handlers, which release what they took. A module
calls the kernel directly, so the type system does not stop a kernel function from keeping a
pointer: **each exported function that takes a `'static` reference is reviewed for it when added to
a table**, as is any new reference the kernel hands a module to store through.

### 7.3 Unload

1. Refuse (`EBUSY`) if a loaded module depends on it (`-f` overrides this) or an earlier unload
   pinned the file.
2. Quiesce a graphics module (§7.5), then run the `unload` handler. A module's own refusal comes
   before anything of it is taken away.
3. Remove its drivers from the matcher and detach every binding, children first, by the fixed
   sequence ([model.md](model.md) §10.2). A detach that leaked grants pins the file: it stays
   mapped.
4. Drain, for at most 10 s: sysctl handlers, unregistered graphics cards, threads whose code is in
   the module. On timeout return `EBUSY` with the file mapped; it can be asked again.
5. Quiesce network deferrals and MSI, interrupt every CPU, then unmap. Never unmap live code.

### 7.4 After unload

Handles that outlive the module are gated: calls fail, mappings fault with `SIGBUS`, and close runs
class code only. A character device published with `publish_dev` answers `ENXIO` once revoked.
Reloading binds the device as a new attach; old handles stay dead.

### 7.5 Graphics modules

A graphics driver gives programs objects (open files, buffers, sync objects, fence files) that call
back into it, so **a module depending on `drmn` stays while any of them exists**, on any card:

- `drm::quiesce()` succeeds only at zero and refuses new opens (`ENXIO`) until the unload is over.
  Otherwise `kldunload` returns `EBUSY`, and **`kldunload -f` is refused too** (a deviation: revoking
  what a program holds is not done). Stop the compositor first.
- A mapping is not counted: it holds the core's memory object and reaches no driver code.
- `quiesce` asks each card with no open file to release its display
  (`DrmDriver::release_display`): the driver restores the console and the core forgets the committed
  state. A display that cannot show the console keeps the module loaded.
- A detach must not take the signal away. Where the drivers behind a display leave with it, the
  stop leaves the output lit, clocks counted for the next attach (`ClockHandle::leave_enabled`),
  and that attach adopts the running link.
- The registry owns each card from `register` to `unregister`; device nodes hold it weakly.
- **A detach leaves the device nothing to read or write**, since its memory is freed next. `amdgpu`
  closes a gate that every trigger and chip-touching thread passes, waits for those inside, stops
  interrupts and the display, halts the engines the start-up began (their firmware's memory goes
  next, so the next load sends the firmware again), and turns bus mastering off last.
- Nothing built in keeps a pointer into a driver: `sys/drm` makes and removes `hw.dri` and `dev.drm`
  nodes; firmware and tunables are read through `sys/drm`'s environment; `vgapci`'s interrupt sink is
  removable.

Card and render node numbers follow load order, so scripts find a card by `hw.dri`.

Open defects: each `linlondp` load keeps one more console framebuffer (7 MiB at 1680x1050), never
freed; with `linlondp` unloaded nothing handles a monitor being unplugged and replugged.

## 8. Userland

### 8.1 Syscalls and sysctls

`kldload`, `kldunload`, `kldunloadf`, `kldfind`, `kldnext`, `kldstat`, `kldfirstmod`, `modnext`,
`modfnext`, `modstat`, `modfind` and `kern.module_path`
(`/boot/kernel.ABYSSBSD;/boot/modules;/boot/firmware;/boot/dtb;/boot/dtb/overlays`) as FreeBSD. `kldsym`
answers `ENOENT` (modules export no symbols). Built-ins keep their answers (the kernel file, id 1).

### 8.2 Automatic loading: `devmatch`

FreeBSD's stock `devd`, `devmatch(8)`, `rc.d/devmatch` and `rc.d/kldxref` load drivers for
unclaimed devices from `/boot/kernel.ABYSSBSD/linker.hints`.

- Each `.ko` carries FreeBSD's records (`set_modmetadata_set`: module name, version, a PNP table per
  bus), made at compile time by `module!` from the drivers' match tables (`sys/module/src/pnp.rs`),
  so the two cannot differ: `acpi` from `_HID`s, `pci` from PCI IDs, `vgapci` from the class of the
  child a graphics driver matches.
- xtask writes `linker.hints` from them, byte for byte what FreeBSD's `kldxref` writes from the same
  files, so running `kldxref` changes nothing.
- **A graphics card loads with no configuration**, unlike FreeBSD. `vgapci`'s child has no name
  until a driver claims it and its pnpinfo is the card's PCI identity, so `devmatch` matches it on
  bus `vgapci`. The GPU tables name their vendor and any device; a chip a driver does not know keeps
  the firmware's display. `devmatch_blocklist`, `devmatch_enable="NO"` and `kld_list` work as usual.
  A `drmn` unit is taken at attach, so cards are numbered in load order (FreeBSD numbers them as
  `vgapci` finds them).

### 8.3 Dependencies

`MODULE_DEPEND` names resolve against built-ins (always satisfied), then loaded modules. Classes are
built in, so driver modules depend only on the kernel. Module-to-module symbol exports are not
supported.

## 9. Testing

- **Host**: the per-ISA tie and corpus checks (§3.2), including each ISA's modules; `lib/data/elf`
  and `sys/kld` relocation and verification against generated and hostile objects; xtask's import
  check; the `linker.hints` encoder against `kldxref` output.
- **Boot tier**: `ktest_edu` (`drivers/misc/edu`, QEMU's `edu` device) is loaded, serves I/O and is
  unloaded, with a load-unload stress loop under I/O and an open node, verifier on, both ISAs
  (`tests/user/kld.c`, cases `x86_64-kld`, `aarch64-kld`, plus `-reboot` and `-lowmem`). It has an
  unjoined thread and a slow sysctl, so unload waits for both. `ktest_spl` tests the ZFS porting
  layer in C. `amdgpu` binds nothing in a guest, and with the firmware framebuffer's card open
  `kldunload` must answer `EBUSY`, forced or not.
- **`devmatch`**: the multi-user boot has `edu` and the test module; stock `devmatch` loads it and
  names `amdgpu` and `nvgpu` for their cards.
- **Negative**: a module of another build, a tampered relocation, an unknown import, an unaligned
  RELRO, a missing dependency, a load above securelevel 0. xtask makes the damaged copies from
  `ktest_edu`.
- **Differential**: `kldload`/`kldstat`/`kldunload`/`devmatch -p` transcripts against FreeBSD.

## 10. Platform crates

Platform knowledge is separated by kind:

| Kind | Home |
|---|---|
| Standard ACPI and generic devicetree `_DSD` names | `sys/acpi`, `lib/firmware/devtree::dsd` |
| Vendor conventions: data in a non-standard form (CIX's AML lookup tables, vendor-prefixed `_DSD` bindings) | `platform/<soc>/description` |
| Corrections where firmware is wrong or silent | `platform/<soc>/description`, as `const` data |
| Hardware drivers | `drivers/` or `platform/<soc>/`, matched on `_HID`/`_CID`, quirks on match entries |

A platform crate changes what firmware *says*. A driver decides what the hardware *does*, and never
matches on a board. A platform never holds code that runs against hardware.

### 10.1 The interface

`lib/firmware/acpi-platform::PlatformSource`, depending only on `lib/firmware/aml` and
`lib/firmware/devtree`:

| Method | Purpose |
|---|---|
| `name` | In diagnostics and edge origins (`cix-sky1`) |
| `applies` | Whether this firmware is this platform's, by identity or a present namespace object. Required |
| `extract` | The vendor tables read into `Extracted`: a `Description` (clocks, resets, resource names, links, reserved memory, shared ranges, agents (what no namespace device stands for, by its register windows), power domains, power sequences, extra memory), plus malformed and unresolved entries |
| `osi` | `_OSI` changes, applied before the DSDT loads |
| `properties` | Typed device properties (`DeviceProperty { hid, name, value, why }`), static data |
| `kept_smmus` | SMMUv3s the IORT lists but firmware keeps for itself, by register base |
| `reference_kinds` | Vendor `_DSD` reference property names and the edge each makes |
| `register_windows` | `_DSD` names that point at a register window another device owns (leased through `RegisterRegion`) |

`FirmwareIdentity` is the OEM ID, OEM table ID, revision and SMBIOS maker, product and family (empty
without SMBIOS).

Rules:

- `sys/acpi` names no vendor, and applies what platforms supply. `cargo xtask check` rejects vendor
  names and IDs in identifiers and strings of non-test code in `sys/acpi`, `lib/firmware/devtree` and
  `lib/firmware/acpi-platform` (comments and tests may name a board).
- A platform crate never depends on `sys/acpi` (except as a dev-dependency, to build its machine's
  graph in tests), and `sys/acpi` never depends on a platform crate.
- The graph builder runs every platform that applies and concatenates results. Two entries for one
  consumer and line name are a diagnostic, never a silent overwrite.
- `_DSD` names are classified by the generic table, then by each applying platform; unknown names are
  reported.
- `_OSI` changes are the union of all platforms' (drops first, then additions, so order does not
  matter). A change may name a FreeBSD tunable that vetoes it (`hw.acpi.apple_darwin_osi=0`). A
  platform adding a vendor string another drops is a diagnostic the corpus checks fail on.
- A device's `_DSD` property wins over a platform property of the same name
  (`sys/acpi::properties::property`). A property for a device that does not exist is a diagnostic.
- Platforms are listed in `kernel/table` (`PLATFORMS_*`) and reach `sys/acpi` through `acpi::Ops`.
  They are chosen by firmware identity alone; there is no per-board build feature or boot option.
  The host check asserts each corpus machine is claimed by at most one. Whole-machine checks (only
  soft edges close cycles; every `_DSD` reference classified) are `kernel/table`'s tests.
- One crate per SoC or firmware family. Adding one is a new crate, one `PLATFORMS` line and a
  corpus under `tests/corpus/acpi/`; `sys/acpi` changes only for a new *kind* of entry.

### 10.2 The platforms

| Crate | Applies to | Gives |
|---|---|---|
| `platform/cix/sky1/description` | A present `CIXA1019` | CIX's `CLKT`, `RSTL`, `RSNL`, `DLKL`, `RSVL` tables and vendor `_DSD` names, shared ranges, power sequences |
| `platform/apple/mac/description` | Macs with Apple's EFI | `_OSI("Darwin")` (dropping the Windows strings) for Apple's SMBIOS makers; SMC (`APP0001`) fan sensor keys, curve and limits for `MacPro6,1` |
| `platform/qualcomm/sc8280xp/description` | Qualcomm's root table for the chip | The SMMUv3 its hypervisor keeps; the four temperature sensor controllers, and the two CPU frequency controls, which no ACPI device stands for |

The `asmc` driver (`platform/apple/mac/smc`) implements the fan-floor policy from those properties;
with none, the SMC's own curve runs.

## 11. Not built and open

- A module-to-module dependency (a module exporting symbols).
- Per-module allocation ledger for leak reports at unload. Ownership crosses the boundary, so it
  must tag allocations by origin.
- Modules for other drivers (Wi-Fi, Bluetooth, VPU, NPU), decided per driver against §5.1.
- Whether modules should be placed near the kernel for TLB and predictor locality is unmeasured.
- The unbuilt platform correction kinds in [model.md](model.md) §5.5.
