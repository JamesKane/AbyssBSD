# Driver model

Status: built

The device framework in `sys/bus` and its neighbors: how AbyssBSD finds devices, chooses drivers,
gives them their hardware, runs them and takes them away. Related documents: [Writing
drivers](writing-drivers.md), [Source layout, selection and modules](modules.md) and [IOMMU](iommu.md).

In short: FreeBSD's newbus as userland sees it, with internals close to Windows' WDF and Rust for
Linux. The framework owns the lifecycle. Matching is data. A dependency graph replaces bus passes.
The device node, the binding and the user-visible handle are three separate lifetimes in the types.
Every asynchronous way into a driver is created through its binding, so detach can drain all of
them. Driver crates contain no `unsafe`.

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal |
|---|---|
| G1 | **FreeBSD's userland view**: device names and units, `devinfo`, `devctl`, `devd` events, `sysctl dev.*`, `pciconf` and `/dev` nodes behave as on FreeBSD 15.2 ([Compatibility](../overview/compatibility.md)) |
| G2 | **Detach is always safe**: no use of a driver or its hardware after detach, whatever triggered it |
| G3 | **Ordering is derived, not configured**: attach and shutdown order come from one dependency graph |
| G4 | **Drivers are safe Rust**: `#![forbid(unsafe_code)]` in every driver crate under `drivers/` and `platform/` |
| G5 | **No performance cost against FreeBSD** on interrupt, I/O submission, completion and DMA paths ([Performance](../dev/performance.md)) |
| G6 | **Wrong execution context is a compile error**: no sleeping in interrupt context |
| G7 | **Hostile or broken devices do not crash the kernel**: device-written data is untrusted, and the IOMMU confines DMA where there is one |
| G8 | **Host-testable logic**: matching, dependency resolution, naming and the userland encodings run under `cargo test` |
| G9 | **Both ISAs**: nothing assumes x86 port I/O, TSO or 4 KiB IOMMU pages |

### 1.2 Non-goals

- A stable or binary driver ABI. A loadable module belongs to one kernel build
  ([modules.md](modules.md) §6.2). A frozen ABI freezes mistakes.
- Drivers in user space or isolated domains. The data-path cost is far beyond the performance bound.
- Driver restart after a panic. A panic is a kernel bug and stops the system.
- Flattened device tree enumeration. The system is ACPI only.
- Linux interfaces: sysfs, uevents, modalias, devres, LinuxKPI.

## 2. Design principles

1. **The framework owns the state machine.** Drivers supply callbacks. The framework decides when
   they run and in what order.
2. **Every way into a driver goes through its binding.** Interrupt handlers, class calls, cdev
   operations and child calls are registered with it, so detach drains a known, finite set.
3. **Three lifetimes, three types**: node (`DeviceId`), binding, and gated handles. Memory that lives
   for the binding can never back a user-visible object.
4. **Matching is data**, ranked with FreeBSD's values, and checked for ambiguity on the host.
5. **Dependencies are explicit and named.** A device waits for named suppliers, never for a blind
   retry.
6. **Concurrency is declared.** Drivers are serialized by default and concurrent by opt-in, and
   nothing on the data path hops threads. Per-driver threads and queues cost too much.
7. **Drivers get grants, not hardware**: typed handles to their own MMIO, interrupts and DMA.
8. **Device memory is plain old data.** Drivers reach device-written memory only by copy-in and
   copy-out of POD types, and they validate what they read.
9. **Classes own protocol logic.** Leaf drivers implement a narrow class trait; the class owns
   naming, queueing and the user interface.
10. **No state spill.** A driver has no per-device globals. Its state lives in the instance the
    framework holds, so detach and re-attach are exact.

## 3. Overview

```
 userland      devinfo  devctl  devd  pciconf  sysctl dev.*   /dev nodes   ifconfig
 ───────────────────────────────────────────────────────────────────────────────────
 projections   hw.bus.*, dev.*, /dev/devctl, /dev/devctl2 | devfs, GEOM, ifnets  (§11)
 classes (§9)  storage  net  tty  console  input  sound  drm  ...  | providers: clock,
                                                                    reset, power, gpio, i2c
 device manager (§4-§6)  tree · matcher · dependency graph · lifecycle · attach workers
 drivers (§7)  nvme  ahci  virtio-blk  xhci  rge  ...   (safe Rust)
 buses (§5)    acpi ── pci ── virtio ── usb ── iicbus
 broker (§8)   resource spaces · irq domains · DMA tags / IOMMU · power
 HAL / arch    mmu, interrupt entry, barriers, cache maintenance
```

### 3.1 Crates

| Crate | Contents | `unsafe` |
|---|---|---|
| `lib/firmware/devtree` | Pure logic: match ranking, ID types, dependency graph, unit allocation, resource managers, platform description types. Host-tested | forbidden |
| `sys/bus` | Device manager, node table, lifecycle, bindings, gates, contexts, attach workers, `Driver` trait, providers, devctl support, `hw.bus.*` and `dev.*` | small and audited |
| `sys/irq` | IRQ domains, filter and ithread dispatch, cascaded domains, storm detection | small |
| `sys/vm` (`dma`) | `DmaTag` and its backends (direct, bounce, IOMMU), coherent memory, mappings, pools | yes |
| `sys/acpi`, `sys/pci`, `sys/virtio`, `sys/usb` | Bus drivers: enumeration, per-bus child data, child resources | `sys/pci`: config-space MMIO |
| `lib/cpu/iommu`, `sys/iommu`, `drivers/iommu/smmu` | IOMMU logic, framework and the SMMUv3 driver ([iommu.md](iommu.md)) | only `sys/iommu` |
| `lib/base/regs` | Typed MMIO register blocks, `DeviceShared` | yes |
| `drivers/`, `platform/` | Leaf drivers and their pure crates | forbidden |
| `kernel/table` | The driver and platform tables of each build (§7.1) | — |

Drivers depend on `sys/bus`, `sys/irq`, `sys/vm` (DMA), `sys/sync`, `sys/sched` (locks), class
crates and `lib/base/regs`. They never depend on an `arch/<isa>` crate.

## 4. Objects and lifetimes

### 4.1 The three lifetimes

| Object | Type | Lives | Holds | Who may hold it |
|---|---|---|---|---|
| Device node | `DeviceId` (generational, so stale ids fail) | From discovery by a bus to deletion | Name, unit, parent, identity, bus data, resources, state, flags, sysctl node | Anyone |
| Binding | `Binding<D>`, owned by the manager | From the start of `attach` to the end of detach | The driver instance `D`, its grants, async sources and publications | Only the manager. Drivers see `&D` in callbacks |
| Handle | A `Gate`-protected object: cdev, GEOM provider, ifnet, console, class object | From publication until its last user lets go | A gate to the binding plus class state | Subsystems and open files |

- A binding never outlives its node. A node can outlive any number of bindings.
- A handle may outlive the binding. Its operations then fail with `ENXIO` (`destroy_dev`
  semantics). Class-owned state (a disk's name, an ifnet's counters) stays valid until the last
  reference.
- Driver state cannot escape the binding. Callbacks receive `&D` for the call. `D` is not `Clone`
  and the framework never hands out an `Arc<D>`. A driver that moves an owned resource into
  something long-lived is memory-safe but leaks it; the binding ledger reports that at detach
  (§13.1).

### 4.2 The device node

`NodeState` (`sys/bus/src/types.rs`) and FreeBSD's `DS_*` value for each:

| State | Meaning | FreeBSD |
|---|---|---|
| `NotPresent` | Discovered, no driver chosen | `DS_NOTPRESENT` |
| `Waiting(WaitReason)` | Matched; `Suppliers(..)` not attached, or the driver asked for a `Need` | `DS_NOTPRESENT` |
| `Attaching` | | `DS_ATTACHING` |
| `Attached` | | `DS_ATTACHED` |
| `Detaching(DetachReason)` | Until the binding is gone | `DS_ATTACHED` |
| `Failed(..)` | Attach failed | `DS_NOTPRESENT` |
| `Gone` | Surprise-removed, awaiting deletion | `DS_NOTPRESENT` |

The node also carries devclass, unit, description, flags and the bus's typed per-child data (§5.2),
which replaces ivars.

### 4.3 Names and units

- **The devclass is the driver's name** (`nvme`, `ahci`, `vtblk`, `pci`). FreeBSD's name is used
  wherever FreeBSD has a driver for the device. A new name is recorded in
  [Deviations](../overview/deviations.md).
- **Units are deterministic.** Discovery and matching follow bus enumeration order (ACPI namespace
  order; PCI depth first), and the unit is chosen with the driver, before attach. Attaches run in
  parallel (§6.4), but units never depend on attach timing.
- **Bridges are numbered serially**, as FreeBSD's one-at-a-time depth-first attach numbers them (a
  host bridge's root ports are numbered before the next host bridge). A driver with
  `UnitOrder::Serial` (host and PCI-PCI bridges), and every device on the bus it provides, takes its
  unit only once every bridge before it in tree order, and that bridge's bus, has started.
- **A driver may choose the unit** (`Driver::unit`) when the system already numbers devices: `cpu`
  takes its CPU's ID. A taken unit falls back to the next free one.
- **A failed attach frees the unit**, as `device_attach` does, unless the devclass was fixed at
  creation or `hw.bus.disable_failed_devices` is set (the device then stays disabled with its
  unit). `lib/firmware/devtree::units` implements this.
- **Hints**: `hint.<driver>.<unit>.disabled=1` is honored, and a disabled device keeps its unit.
  `Driver::HINTS` lists the units `device.hints` wires by I/O port. Other wiring hints are not
  supported.
- Class objects are named by their class: `nvme0` publishes disks `nda0` and `nda1`, `uart0`
  publishes `ttyu0`.

### 4.4 Topology lock

One `SxLock` protects the tree's structure: adding and removing nodes, parent links, devclass and
unit tables. It is held only for structural edits and consistent snapshots.

- **It is never held across a driver callback.** The node's state is the exclusion mechanism: a node
  in `Attaching` or `Detaching` belongs to the worker running the transition.
- Lock order, checked by the witness: topology → node state → binding serializer (§6.5) → driver
  locks. A callback may create children (taking the topology lock briefly) but cannot hold it.

## 5. Buses

A bus is a driver that adds children to its node: `acpi`, the PCI buses, virtio-pci, USB hubs,
`iicbus`, `ahci`'s channels. There is no separate bus trait. The platform root replaces FreeBSD's
`nexus`.

### 5.1 Bus drivers

A bus driver calls `StartCx::add_child(ident, bus_data, resources)`, or `add_child_with_deps` to add
firmware dependencies. It then handles for its children:

| Concern | Mechanism |
|---|---|
| Identity and matching | `Ident` variant (`Pci`, `Acpi`, `Virtio`, `Usb`, `Hid`, `Iic`, `Channel`, ...) matched against `Ids` |
| pnpinfo and location strings | Formatted from `Ident`, byte for byte as FreeBSD (§11.2) |
| Resources | The `Resource` list: memory, I/O ports, IRQ |
| DMA limits, translation, requester ID | `set_dma_constraints`, `set_dma_translation`, `set_requester_id` |
| Clock, reset and power lines | `set_lines` |
| Making sure a child stopped | `set_quiesce_hook` (§8.4) |

### 5.2 Typed child views instead of ivars

Each bus gives its children typed data, read with `AttachCx::bus_data::<T>()` (`PciChild`,
`VirtioDevice`, `UsbInterface`, ...). This replaces `BUS_READ_IVAR`. ACPI devices expose
`_HID`/`_CID`/`_UID`, `_ADR`, `_DSD` properties as typed values (mirroring
`device_get_property()`), `_DSM` evaluation and the handle for notify registration.

A PCI function that firmware also describes in the namespace has an **ACPI companion**, as in
`acpi_pci`. `sys/pci` cannot depend on `sys/acpi`, so the accessor is `acpi::companion(cx)`, which
works for any node whose identity carries a namespace path. `acpi0` also builds dependencies for
devices named only by `_ADR` and hands them to the manager by the consumer's path
(`add_companion_dependency`); the manager applies them to the node that claims the path, whether it
exists yet or not.

Not built: bringing a companion to D0 through ACPI when PCI power management reports the function
out of D0 (`acpi_pci_set_powerstate_method`).

### 5.3 Multi-function devices

- **Transport buses.** virtio-pci attaches to the PCI function and adds a virtio child (`vtblk0` on
  `virtio_pci0`), as FreeBSD does. A USB hub is the same.
- **Function children.** A driver that splits one device into parts adds children, as
  `device_add_child` does.
- **Aggregates.** A device that needs several others is a node with several suppliers (§6). It
  attaches when all of them have. An aggregate with no firmware node gets a synthetic node.
- **Several PCI functions, one chip.** The function whose BAR holds shared registers publishes a
  provider (§9.3), and its siblings depend on it with `Need::Device`.

### 5.4 The platform root and early devices

Some devices work before the tree exists: the early console, interrupt controllers, timers and the
watchdog. The kernel initializes them directly from ACPI static tables. When the tree is built, the
platform root creates nodes for them and adopts them as already `Attached`, without running `attach`
again. The ACPI bus recognizes their namespace objects and attaches no second driver. An adopted
device is never detached by `devctl`.

This replaces FreeBSD's ROOT, CPU, RESOURCE, INTERRUPT, TIMER and SCHEDULER bus passes: everything
they order is either initialized before the tree or ordered by the graph.

### 5.5 Platform description and overlays

ACPI tables on arm64 SoCs are often incomplete or wrong. A supported platform may have a **platform
description**: data in its own crate under `platform/`, selected by firmware identity, host-tested
against captured tables. It is FreeBSD's `acpi_quirks` made data and widened. The crate interface is
in [modules.md](modules.md) §10.

| Entry | Example | State |
|---|---|---|
| Vendor tables that live in AML (CIX's `CLKT`, `RSTL`, `RSNL`, `DLKL`, `RSVL`) and vendor `_DSD` names | Sky1 clock and reset lines, device links, reserved memory | built |
| Declare a shared range (§8.1) | Sky1's SCMI shared memory inside its mailbox window | built |
| Power-up sequences (§8.5) | Sky1 | built |
| Typed device properties, as `_DSD`'s; firmware `_DSD` wins | Mac Pro SMC fan-floor table | built |
| Change `_OSI` before the DSDT loads | Apple Macs answer `Darwin` and drop the Windows strings | built |
| Fix a `_CRS` resource; override an attribute such as `_CCA`; split a node into function children; create a synthetic node; add edges and provider bindings | Q8B GMU interrupts, clock controllers, `PEP0` consumers | not built: each kind gets one generic applier in `sys/acpi` with the first driver that needs one |

Rules:

- The description changes what firmware *says*, never driver behavior. Driver quirks stay on match
  entries (§7.2).
- Every entry names the firmware defect or omission it addresses, and the corpus test fails if an
  entry no longer applies.
- It is not a board knob. It is selected by firmware identity, needs no user action, and is part of
  the kernel.

## 6. Dependencies and ordering

### 6.1 The dependency graph

The manager keeps a directed graph of supplier → consumer edges between nodes. Edges come from
firmware before any driver runs:

| Source | Edge |
|---|---|
| Tree | parent → child |
| ACPI `_DEP` | listed object → device. **Settle**: ACPI makes it a hint for the start order, and FreeBSD attaches without reading it |
| `_CRS` resource sources | GPIO, I2C, SPI, UART controller or interrupt combiner → device. **Settle** for a `GpioInt` beside a wired interrupt (a wake signal), and for a PCI function's companion (a root port's PERST#) |
| ACPI power resources (`_PR0`, `_PR3`) | provider → device |
| PCC operation regions | `acpi0` → device whose AML uses the channel |
| IORT | SMMU → each PCI host bridge and named component it translates (**Settle**; [iommu.md](iommu.md) §4.3) |
| MADT / GSI routing | interrupt controller → device (mostly satisfied by adoption) |
| `_PRT` link devices | PCI interrupt link → device |
| `_CRS` `FixedDMA` | DMA engine → device. Optional |
| `_CRS` `PinFunction`, `PinConfig`, `PinGroup*` | pin controller → device |
| `GenericSerialBus`, `GeneralPurposeIo`, `EmbeddedControl`, `SMBus`, `IPMI` operation regions | controller, or region-declaring device → device whose AML uses it. Optional: the consumer attaches first and learns of the handler by `_REG` (§9.3) |
| `_DSD` reference properties from a table of known names (`mboxes`, `shmem`, `power-domains`, `phys`, `phy-handle`, ...) | referenced object → device, with the kind the table gives |
| `_DSD` graph ports and endpoints | upstream → downstream in a media pipeline |
| Platform description (§5.5) | whatever it declares |
| Driver-declared (rare) | `AttachError::Wait(Need)` |

| Kind | Attach | Shutdown order | Example |
|---|---|---|---|
| **Required** | Consumer waits for the supplier | Ordered | `GpioIo`, a serial bus |
| **Optional** | Consumer attaches without it and is told when it appears | Ordered once present | An I2S port an audio card can do without |
| **Order** | Not gated | Ordered | A USB4 port's `usb4-host-interface` reference |
| **Power** | Consumer waits | Ordered; the supplier stays powered while the consumer is | A DP transmitter in the display controller's power domain |
| **Settle** | Consumer waits until the supplier has *settled*: attached, failed, or matched by no driver. Then it attaches whatever the outcome | Ordered while the supplier is attached, as Required. A `detach` of the supplier alone takes the consumer only if it uses one of its providers, or is translated by it | An SMMU and its host bridges; what a `_DEP` names |

Order and Power stay apart from Required because of cycles: a DP transmitter needs the display
processor's power domain while the processor uses the transmitter as its encoder.

A supplier is not always a device. An object with `_STA = 0` that exists only to be referenced, or a
data-only child, resolves to a sub-handle of the provider that owns it. An unresolved required
reference is a logged, typed, diagnosable state, never a hang.

The graph logic (insertion, cycle detection, topological order, "what blocks whom") lives in
`lib/firmware/devtree` and is tested against the ACPI corpus.

### 6.2 Attach order

1. The manager matches a node as soon as its bus creates it (§7.2) and allocates the unit.
2. If every required supplier is attached (and every Settle supplier settled), the node goes to the
   attach workers. Otherwise it waits.
3. When a node settles, the manager re-examines only its consumers. There is no global retry.
4. A driver that finds it needs something firmware did not describe returns
   `AttachError::Wait(Need)`. A `Wait` without a name is not representable:
   `Need::Firmware(path)` (an ACPI node) or `Need::Device(id)` (a node the driver knows).
5. At the end of boot the manager logs every node still waiting and why (`Manager::waiting`).

**Cycles** are reported at graph build. They are broken by dropping Optional and Order edges first
(Settle is also soft), then non-tree edges whose consumer is the cycle's ancestor. Tree and Power
edges are never dropped. A cycle that cannot be broken leaves its nodes failed, with the cycle in
the log.

### 6.3 Shutdown, suspend, and resume order

The same graph orders system transitions. Shutdown, reboot and poweroff run consumers before
suppliers, and independent subtrees in parallel. Each driver's `stop` halts DMA and masks
interrupts, so a warm reset finds no device still writing memory. So an IOMMU or GPIO controller
stays up until its last consumer is down. The crash-dump device is shut down last
([dumps](../kernel/dumps.md)).

**Suspend and resume** of one device (`devctl suspend`, `devctl resume`) use the graph too
(`sys/bus/src/manager/power.rs`):

- What is below the device, and what uses it, suspends first, and resumes after it. If one refuses,
  those that did suspend are resumed.
- For each, the bus keeps its registers, `Driver::suspend` stops it, its interrupt handlers are kept
  from running, and the bus takes its power (`ChildOps::power_off`: D3 for a PCI function that is not
  a bridge). Resume goes the other way.
- A driver without `suspend` refuses (`EOPNOTSUPP`), and with it everything the device is below.
- A driver with `SUSPEND = SuspendBy::Detaching` has its devices detached when their parent suspends;
  they attach again once it has resumed. A USB bus does this, as FreeBSD's: its devices are taken
  for unplugged and found again, so a file system on a USB disk does not survive it. This holds even if
  the suspend is then refused by another device.
- Nothing attaches below a suspended device. A detach resumes the device, and what it is below, first.
- A device that does not come back, or whose parent did not, is reported and is lost: its driver fails
  what waits (`Driver::lost`) and stays attached, but nothing touches the device or attaches below it.
  Suspend, and a reset that keeps drivers, answer `ENXIO`; `devctl reset -d`, or a detach and attach,
  tries again.
- One rescan, suspend, resume or reset runs at a time.

These drivers suspend: `nvme`, `ahci`, `hdac` with its codecs, `xhci`, `re`, `igc`, `bge`, `rge`, the
PCI buses and bridges, and the virtio block, network, input and random devices.

Not built: suspending the whole machine (ACPI S3, or idle in S0), and suspend in the graphics, IOMMU
and other drivers.

### 6.4 Parallel attach

Ready nodes attach concurrently on one to four manager workers (the number of online CPUs, capped).
Names and units are fixed before attach (§4.3), and devctl `+` events are emitted as attaches
complete, as in FreeBSD. The boot flag `abyss.bus.serial` forces one worker for debugging.

### 6.5 Execution model

A driver declares `Driver::CONCURRENCY`:

| Value | Meaning |
|---|---|
| `Serialized` (default) | The framework holds the binding's serializer mutex around every thread-context entry point: `start`, `stop`, interrupt threads, class calls. Filters never take it |
| `Concurrent` | Entered from any thread. State is `Sync` with its own locks or per-queue ownership. Required for multi-queue storage and network drivers |

- **Nothing on the data path hops threads.** A class call runs the driver's code in the calling
  thread; a completion runs in the filter or ithread that observed it.
- **No re-entry.** A serialized driver called back while its serializer is held would deadlock.
  Classes never call into a driver from inside a completion callback that driver made; a
  resubmission goes on the class's deferred list. The witness catches recursive acquisition.

### 6.6 Contexts

Callbacks receive proof of their context. Drivers cannot build these.

| Proof | Where | Allows |
|---|---|---|
| `&IrqCx` | Interrupt filters | Spin locks, MMIO, completing to classes, scheduling the ithread. No sleeping |
| `&Sleepable` | Interrupt threads, class calls, and `AttachCx`, `StartCx`, `StopCx` (`.sleepable()`) | Everything, including sleepable locks |

Sleepable locks in `sys/sched` take `&Sleepable`, so a filter that blocks is a type error. `AttachCx`
grants resources and may sleep, but cannot publish (there is no instance yet). `StartCx` installs
handlers, publishes, adds children and provides. `StopCx` is for quiescing.

## 7. Drivers

### 7.1 Registration

There are no linker sections and no constructors. Each driver crate exports
`pub const DRIVER: DriverDecl = DriverDecl::of::<T>();`, and `kernel/table` lists the drivers of each
ISA's kernel ([modules.md](modules.md) §3). A loadable module offers its own list
([modules.md](modules.md) §5.3). The table is ordinary, reviewable code. `kldstat` and `modfind`
report built-in modules from a hand-written list of FreeBSD module names
(`kernel/src/syscall/misc.rs`).

### 7.2 Matching

`Driver::IDS` is a `const` `Ids` table for one bus (`Pci`, `Acpi`, `Virtio`, `Usb`, `Hid`, `Nexus`,
`IicAcpi`, ...). Ranks are `devtree::matching::Rank`, FreeBSD's `BUS_PROBE_*` values:

| Rank | Value | Use |
|---|---|---|
| `SPECIFIC` | 0 | Only this driver can drive it |
| `VENDOR` | -10 | Vendor-supplied driver |
| `DEFAULT` | -20 | Specific device match |
| `LOW_PRIORITY` | -40 | |
| `GENERIC` | -100 | Class-code drivers |
| `HOOVER` | -1000000 | Catches what is left |

- The manager evaluates every table against a new node's identity without running driver code. The
  best rank wins.
- **Ambiguity fails the build's host tests.** Two drivers matching one identity at equal rank is an
  error unless one lists the other in `Driver::YIELDS`. FreeBSD resolves such ties silently by
  registration order.
- A driver that must read hardware to decide does so in `attach` and returns
  `AttachError::Decline`; the next-ranked driver is tried.
- Quirks are data on the match entry, not ID checks inside the driver.
- No match emits the FreeBSD `?` nomatch event, so `devd` and `devmatch(8)` work
  ([modules.md](modules.md) §8.2).
- `devctl set driver` pins a node to a named driver, and `clear driver` removes the pin, with
  FreeBSD's `*_DETACH` flags.

### 7.3 The driver traits

One trait, `bus::Driver` (`sys/bus/src/driver.rs`), serves every bus:

| Item | Purpose |
|---|---|
| `NAME`, `IDS`, `YIELDS`, `CONCURRENCY` | Devclass and match table (§7.2), §6.5 |
| `ANNOUNCE`, `describe`, `describe_with` | How the device is announced and its `%desc` |
| `HINTS`, `UNIT_ORDER`, `unit` | Unit choice (§4.3) |
| `attach(cx) -> Result<Self, AttachError>` | Claim resources, reset and identify the hardware, build the instance. On error everything claimed drops |
| `start(&self, cx)` | The instance has its final address: install handlers, publish, add children. On error the framework detaches what was started |
| `stop(&self, cx, why)` | No more DMA, interrupts masked at the device. Must not fail. A device that does not answer is reported with `StopCx::still_running` (§8.4) |
| `may_detach()` | Asked before a voluntary detach |

`attach` and `start` are separate because handlers and publications need `&Self` at a stable
address, and `Self` does not exist until `attach` returns. There is no `detach` callback: detach is
`stop`, the framework's teardown, then `Drop` (§10.2).

`AttachError`: `Decline`, `Wait(Need)`, `Device(&str)`, `Resource(ResourceError)`, `NoMemory`.

Interrupt handlers are plain functions of the instance (`fn(&D, usize, &IrqCx) -> Filter` and
`fn(&D, usize, &Sleepable)`), not closures, so nothing captured can outlive detach.

### 7.4 An example

See the template in [Writing drivers](writing-drivers.md) §3.1.

## 8. The platform resource broker

All hardware access is by **grants**: typed, owned handles the broker creates and the binding's
ledger records. Drivers never see a physical address to map and never build an `Mmio` themselves.

### 8.1 Resource spaces

| Kind | Examples | Notes |
|---|---|---|
| Memory | PCI BARs, ACPI `_CRS` ranges, host-bridge windows | Device-nGnRE (arm64) or UC (x86); prefetchable BARs may request write-combining |
| I/O port | Legacy PCI I/O BARs, 16550 at `0x3f8` | x86 only |
| IRQ | GSIs, SPIs, MSI vectors | Through IRQ domains (§8.3) |
| Bus number | PCI bus ranges | Firmware's assignment is kept |

- **Grants are vetted.** A driver can claim only resources in its own node's list. Sensitive ranges
  (interrupt controllers, IOMMUs, ECAM, the kernel's consoles) are refused to leaf drivers.
  Failures are a `ResourceError`, logged with the driver's name.
- **Firmware-reserved ranges** (`PNP0C01`/`PNP0C02`, UEFI MMIO entries) are claimed at boot by the
  platform root, as `sysres` does.
- **Ranges AML also touches** are recorded by `acpi0` from the fields of every `SystemMemory` and
  `SystemIO` operation region, before any child attaches. A plain request for an overlapping range is
  refused (`FirmwareShared`), so no driver races firmware without knowing. A driver written to share
  asks with `mmio_shared`, `mmio_bytes_shared` or `io_ports_shared`; it only reads, or uses registers
  the fields leave alone. Regions a method creates while running are not recorded.
- **Registers no resource describes** (the control area an ACPI table names, a chipset's block at a
  fixed address) are asked for by address, with `mmio_bytes_at` or `io_ports_at`. The claim is the
  same, a firmware-shared range is granted, and RAM is refused.
- **Ranges two nodes share** are refused unless the platform description declares them
  (`SharedRange`); then both sides are granted the overlap. A register block several drivers program
  (a syscon) is never granted to them: its owner publishes a `RegisterRegion` provider that leases
  field subsets and does the read-modify-write under its own lock.
- **Splitting a claim**: a granted window can be split into typed sub-blocks.
- **FreeBSD's resource managers** (`sys/bus::rman`, `lib/firmware/devtree::rman`) are exported as
  `hw.bus.rman` for `devinfo -r` and `-u`. Grants decide who may touch a range; the rmans only list
  who holds what, with FreeBSD's names:
  - The platform root declares the nexus rmans (x86: `Interrupt request lines`, `DMA request
    lines`, `I/O ports`, `I/O memory addresses`; arm64: `I/O memory addresses`, `Interrupts`). Buses
    declare theirs as they start: `acpi0` its `ACPI I/O ports` and memory, arm64 host bridges and
    PCI-PCI bridges their windows and bus numbers, AHCI its channels' memory, each `gpiobus` its
    `GPIO Interrupts`. An rman goes when its bus detaches.
  - Held: every memory and I/O range a bus described for a node, attached or not, plus bridge
    windows, ECAM windows, bus numbers and installed interrupt handlers' lines.
  - A range is listed in the nearest ancestor's rman of its kind that manages it, else the
    platform's, in FreeBSD's order.

### 8.2 Typed register blocks

`lib/base/regs`'s `register_block!` defines a block's registers (offset, width, access) and fields.
Width and offset are fixed by the type, and writing a read-only register does not compile. Barriers
and ordering come from the HAL; drivers write no inline assembly. PCI configuration fields the bus
owns (BARs, decode enables, bus numbers, the MSI capability) are written only through bus APIs.

### 8.3 Interrupts

Interrupts form a hierarchy of **IRQ domains**, as in FreeBSD's INTRNG:

```
 amd64:  MSI-X entry → PCI MSI → LAPIC vector → CPU
         ACPI GSI    → I/O APIC → LAPIC vector → CPU
 arm64:  MSI-X entry → PCI MSI → ITS (DeviceID/EventID → LPI) → GIC redistributor → CPU
         ACPI GSI    → GIC distributor → CPU
 both:   GPIO interrupt → GPIO controller domain (threaded)
         ACPI GED / GPE → ACPI event domain (threaded)
```

- `AttachCx::irq` and `pci::bus::msix_lines`/`msi_line` return owned `IrqLine` grants.
- `StartCx::interrupt(line, filter, thread, arg)` installs handlers; `interrupt_on` also binds the
  line and its thread to a CPU, for one queue per CPU. A filter returns `Stray`, `Handled` or
  `Schedule`. Threaded-only domains accept only thread handlers.
- **Dispatch is direct**: one indirect call, no lookup, lock or allocation. Removing a handler
  clears the slot and waits for any CPU still running it, so teardown is synchronous.
- **Moving a line** (`irq::bind`, `cpuset -x`): the line is masked, the CPU it leaves takes what is
  pending, the domain changes the route (`IrqDomain::retarget`), and that CPU takes what was under
  way once more before its old root id is freed. So handlers never run on two CPUs at once, and no
  interrupt is lost: an edge or a message is raised again by software, so a filter may be called with
  nothing to do. That includes MSI-X, whose mask should keep what comes: Realtek's RTL8168H forgets it.
- **Storm detection**: a line that keeps firing `Stray` is masked and logged, as
  `hw.intr_storm_threshold` does.
- **Cascaded domains** (`sys/irq/src/cascade.rs`): a GPIO controller implements `Cascade` and holds a
  `CascadeDomain`. Each connected input gets a root id from a range no controller reports
  (`Config::cascade_ids`), and the driver's filter on its parent input runs pending handlers with
  `CascadeDomain::dispatch`. Masking, threads, sharing, storms and removal work as for controller
  inputs; dispatch nests four deep; lines take `vmstat -i` numbers from `MSI_FIRST`. Consumers see
  one of 64 static `IrqDomain` slots that forward to the driver while the domain lives. Both-edges
  inputs exist only for these domains.

Not built: raising a message again after a move through the ITS (it needs its `INT` command), so there a
function that forgets loses one; on RISC-V, waiting for a message an APLIC sent just before its source moved (`genmsi`);
driver-published domains for aggregate devices (a display's status register), wake
interrupts, and interrupt remapping.

### 8.4 DMA

DMA follows FreeBSD's busdma (constraint-inheriting tags with a pluggable backend), with ownership
explicit in the types.

`DmaConstraints` fields: `addr_bits`, `align`, `boundary`, `max_segment`, `max_segments`,
`coherency`. `AttachCx::dma_tag` intersects them with the node's (inherited from the parent bus).
`dma_tag_pass_through` asks for physical addresses (virtio without `ACCESS_PLATFORM`).

| Backend | When | Map cost |
|---|---|---|
| Direct | No IOMMU and the device reaches all memory | Address arithmetic |
| Bounce | The device cannot reach some memory | Copy, for out-of-range pages only |
| Iommu | A translating unit ([iommu.md](iommu.md)) | Page-table updates and strict IOTLB invalidation per unmap |

| Type | Use |
|---|---|
| `DmaCoherent<T: DeviceShared>` | Rings and descriptors shared for the binding's life. Accessed only by volatile reads and writes of whole fields. `DeviceShared` types (`regs::device_shared!`) are `#[repr(C)]` with no padding, made of integers and arrays, with no pointer, `bool` or `enum` |
| `tag.map::<Dir, B>(buf)` → `Mapped<B, Dir>` | One transfer. The buffer moves into the mapping (PRE sync), so the CPU has no reference while the device owns it; `unmap()` does the POST sync and returns it. A forgotten sync cannot compile. Coherent devices' syncs are no-ops |
| `DmaPool` | Fixed-size pre-mapped buffers (receive buffers, PRP lists), so steady-state I/O maps nothing |

A coherent, single-segment, unbounced mapping is just the buffer and one segment; bounce pages, extra
segments and non-coherent syncs go in a boxed record, to keep moves small.

**When memory may be used again.** Only once the device cannot reach it. Asking a device to stop is
not that. Memory allocated through a binding's tags goes back through the binding's
`vm::dma::DmaOwner`:

| The binding is | Memory given back |
|---|---|
| running | is free at once (the driver says the device is done) |
| attaching, or in `stop` | is held until the framework settles whether the device stopped |
| settled as stopped | is free, with what was held |
| settled as not stopped | is quarantined until reboot, counted (`vm::dma::quarantined_bytes`) and logged |

What settles it, after `stop` and after a failed attach:

1. An IOMMU, for memory it translates: a confirmed unmap frees it whatever the binding is doing;
   an unconfirmed one quarantines it.
2. The bus, through the node's quiesce hook (`set_quiesce_hook`, `bus::Quiesce`). PCI: bus mastering
   off, and read back. virtio: a reset that reads back as done (the transport keeps mastering). A
   PCI function answering all ones counts as stopped only if the nearest port that answers reports
   it cut off (data link down, or slot empty, as `pcib_hotplug_present` reads).
3. Where there is no hook (a SoC block), the driver is believed unless it says `still_running`.
   There is deliberately no hook for SoC blocks: holding one in reset or cutting its power in mid
   access can hang the interconnect, which is worse than losing memory until reboot.

Consequences for drivers:

- Memory a device may still use while the driver runs (a stream that did not stop) stays in the
  instance; the table above decides when the instance goes.
- A driver with a bus hook may leave `attach` with `?` anywhere after giving the device memory. One
  without must stop the device first, or say `still_running`.
- **Turn bus mastering on only after the device is reset.** The PCI hook proves the function cannot
  write now, not that its engines forgot old addresses. A graphics card whose reset is its
  firmware's is protected differently: `drmn` enables mastering once both translation hubs are set
  up; `vgapci` never does.
- A `Mapped` buffer belongs to someone else. In `stop`, ask `StopCx::has_stopped`; if not stopped,
  `Mapped::keep` the buffer (counted with the quarantine) and complete the request with an error.
  A `Mapped` dropped by a failed attach also keeps its buffer.
- A kept instance keeps what its bus lent it; the bus's detach logs the outstanding grants.
- Memory a child allocates through its parent's tag belongs to the parent's binding, so the child
  stops what it started before letting go (as `ahcich` does).
- A buffer mapped through an IOMMU for graphics is a `vm::dma::Lent`; unconfirmed unmaps keep its
  pages until reboot.

**Rules for DMA-visible memory:**

1. DMA-visible pages hold only device payload and `DeviceShared` structures: no kernel pointers,
   list links or class metadata.
2. With an IOMMU, a general-heap buffer is bounced unless it fills whole pages holding nothing
   else. Buffers from payload-only memory (buffer-cache pages, mbuf clusters) are mapped in place,
   sharing a page only with other payload (`DmaBuf::payload_only`). Bouncing every 2 KiB cluster
   would copy all network traffic.
3. Unmapping, with its IOTLB invalidation, completes before the CPU reuses a buffer: strict per
   unmap, batched only within one.
4. Interrupt remapping is enabled together with DMA remapping (not built).
5. A buffer that a non-coherent device writes is bounced if it starts or ends inside a cache line:
   the line's other bytes are someone else's, and writing them back would undo the device's.

Not built: DMA windows and offsets (`DmaConstraints::window`, for masters that see memory at an
offset, such as the Sky1 audio DMA); reserved-region grants and `DmaTag::from_reserved`; opaque
device-visible addresses and `IoPageTable<F>` for device-walked page tables. Graphics drivers use
their own address-space code ([graphics](../graphics/overview.md)).

**Untrusted device data.** Anything read from device-shared memory or a register is untrusted:
completion entries, indices, lengths, status words. Bounds-check before use; an out-of-range value
is a device error, never a panic. All-ones reads from surprise removal are a case of this.

### 8.5 Power resources and clocks

- **Power while bound.** Before `attach`, the framework brings up the device's power suppliers (ACPI
  `_PR0` resources and named power domains) and sets D0. No driver code runs against an unpowered
  device: on some SoCs one read of an unpowered block resets the machine.
- **Clocks and resets the driver sequences itself.** `cx.clock(name)`, `cx.reset(name)` and
  `cx.power_domain(name)` resolve the lines the bus gave the node (from the platform description or
  `_DSD`). Provider drivers publish implementations in `start` (`provide_clocks`, `provide_resets`,
  `provide_power_domains`); the framework counts holders and revokes them when the provider
  detaches. A shared reset line is asserted only when every holder asks, and `pulse` on it is refused
  unless the provider declares the group safe.
- **Firmware owns what it can** (power resources, `_PSx`, SCMI). Drivers program no clock tree that
  firmware owns. Where firmware does not, an OS provider implements the same traits.
- **Runtime power management** (`bus::powered`; `panthor` uses it): the driver moves its register
  windows into a type implementing `Runtime` (`resume`, `suspend`) and that into a `Powered<T>`.
  Registers are reached only through a hold:

  ```rust
  let sequence = cx.power_sequence()?;          // the platform's order, all still off
  let regs = Regs { gpu: cx.mmio_bytes(1)? };
  let power = cx.powered(regs, sequence);       // still off
  let regs = power.hold(s)?;                    // sleeps; switches on, calls `resume`
  let job = regs.keep(&power);                  // for work that outlives the scope
  let Some(regs) = power.try_hold() else { .. }; // in a filter: off means "not ours"
  cx.sleep_when_idle(&power, Micros(50_000))?;   // in `start`
  ```

  - A hold covers a busy period. The device goes off after the idle time with no hold: `suspend`
    first (mask interrupts, stop DMA, take back a program's register mapping, or answer `Stay`),
    then the supplies, backwards. `resume` and `suspend` must not take a hold.
  - A threaded handler of a serialized driver uses `try_hold`: `hold`'s lock is outside the
    serializer's.
  - A program's mapping of registers is covered by a `Kept` for as long as it exists, or taken back
    in `suspend`.
  - The order of supplies is data: `PowerStep`s in the platform description. A driver may append
    steps.
  - Phases: `Off`, `Rising`, `On`, `Falling`, `Faulted`, `Closed`. A supply that does not come up is
    unwound and another try may work. If unwinding fails too, or a step does not go down, the device
    is `Faulted` and refuses every hold until detach.
  - Count and phase are one word (`sys/bus/src/holds.rs`), model-checked by `tools/modelcheck`
    (`tests/holds.rs`).

Until a driver opts in, its device stays powered while bound.

Not built: `PerfDomain`, `Interconnect` and `Phy` lane-leasing providers, and power-managed class
queues.

### 8.6 Firmware images

Device images use FreeBSD's `firmware(9)` names. For graphics drivers `drm::read_firmware`
(`kernel/src/firmware_files.rs`) reads, after the root is mounted, for each name LinuxKPI's
`request_firmware` tries: the firmware module of that name on `kern.module_path`, then
`/boot/firmware/<name>`, then `/lib/firmware/<name>`. The files come from the
`gpu-firmware-*-kmod` packages. Small patches may be built into a driver, as `rge` embeds its
microcode. Images are untrusted input.

Not built: a framework-level store with `Need::Image` waits, preloaded images from the loader, and
board-specific names resolved from firmware identity.

### 8.7 Firmware calls

Drivers cannot issue SMC or HVC calls. The kernel grants each needed call as a narrow conduit with a
fixed argument shape (`kernel/src/firmware_call.rs`), checking that any memory named overlaps no
kernel-usable RAM. There are two:

- The Sky1 power-domain SCMI call (`sky1_pd`).
- Qualcomm's secure world (`qcom_scm`, `platform/qualcomm/scm`): whether the firmware has a call or can
  start a processor, and the start of a processor with a signed image. The start is one grant that makes
  its three calls in their order. An image is linked to addresses that may be ordinary RAM, so the firmware
  must hear where the image is before it takes that memory over; a driver cannot ask for the last step
  alone. The kernel copies the metadata to memory of its own, and takes only a load address that the
  firmware map reserves and the kernel does not map (a processor's memory must not be read even
  speculatively). Once the last call was made there is no second start until a reset. Stopping a processor is not offered: without a handshake it hangs the machine.

Not built: general `FirmwareCall` grants, and calls with more than four arguments.

## 9. Classes and publications

### 9.1 Classes

A class owns the protocol logic for a kind of device and its user interface.

| Class (crate) | Driver side | User-visible |
|---|---|---|
| storage (`sys/storage`) | `DiskQueues`: batches of bios to a hardware queue, completion by callback, ioctl, description, devstat type; `storage::publish`; `Bioq`, the queue that keeps waiting requests in the order a disk's head meets them (`bioq_disksort`: `da`, `ada` unless the disk does not rotate, `mmcsd`, `md`) | `nda*`, `ada*`, `da*`, `vtbd*`, partitions, GEOM |
| CAM view (`sys/cam`) | `cam::Sim` | `pass*`, `xpt0` (§11.5) |
| net (`sys/net`) | `net::link::Link` | ifnets ([networking](../net/networking.md)) |
| tty (`sys/tty`) | serial line hardware | `ttyu*`, `cuau*` |
| input (`sys/input`), sound (`sys/sound`), graphics (`sys/drm`, `DrmDriver`) | | `/dev/input/*`, audio devices, `/dev/dri/*` |
| watchdog (`sys/watchdog`), RTC (`sys/clock`) | `Watchdog`, `RealTimeClock` | `/dev/fido`, the clock |
| char | `StartCx::publish_dev` with a `CharDevice` | any `/dev` path |

A disk driver's `submit` starts what it can and says what becomes of the rest. Requests stopped by a full
queue wait for the driver's `Disk::resume`. Requests stopped by a lack of memory for bounce or IOMMU table pages
(`Rest::NoMemory`) are submitted again every 10 ms by the thread `disk retry`, as nothing may be in flight whose
completion would do it. (FreeBSD's `bus_dmamap_load` keeps such a request and calls back when pages are freed.) A
request that can never be mapped is completed with an error.

Class traits are batch-first and queue-shaped, matching NVMe, virtio and AHCI hardware.

**Requests complete exactly once.** A request (`Bio`) is an owned value; completing it consumes it.
Dropping one uncompleted is a bug: verifier mode panics, otherwise it completes with `EIO`.
Cancellation is the class's job.

### 9.2 Publications and gates

A publication is recorded by the binding, and the class holds a `Gate` to it
(`sys/bus/src/gate.rs`).

```rust
gate.enter() -> Result<GateGuard<'_>, Revoked>   // one call into the driver
gate.revoke(s)                                   // close, then wait until no call is inside
```

- `enter` adds to a per-CPU counter, executes a full barrier, then checks the revoked flag. `revoke`
  stores the flag, executes a full barrier, then sums the counters. With a barrier on both sides,
  either the entry sees the flag or the revoker sees the count.
- The counters are read one at a time, so a refused entry must subtract from the slot it added to;
  otherwise it could cancel a call still inside. `tools/modelcheck/tests/gate.rs` checks this code.
- There is no shared cache line on the I/O path. Gates hold a few kilobytes of counters, so build
  them with `Gate::boxed` or `shared`, not on the stack.
- Calls inside may sleep, and revocation waits for them (a 5 s stall is logged). A call into a
  device must therefore end by itself: waits on the device have time limits.
- After revocation, open files still work as objects (close, `fstat`); device operations fail with
  `ENXIO`.

### 9.3 Platform providers

Some drivers serve other drivers: interrupt, GPIO, I2C and mailbox controllers, clocks, resets,
power domains, register regions and IOMMUs. They publish providers keyed by firmware identity, and
consumers reach them through the graph, not by global name. A supplier cannot detach while it has
attached consumers, and the gate makes a mistake there fail safely.

| Trait | Operations | Consumer side |
|---|---|---|
| `Clock` | enable, disable, round and set rate | `cx.clock(name)` |
| `Reset` | assert, deassert, pulse (counted) | `cx.reset(name)` |
| `PowerDomain` | vote a performance level; votes combine by maximum | `cx.power_domain(name)` |
| `Gpio` | configure, get, set, release, the pins' interrupt domain. Pins are claimed exclusively unless every holder's descriptor says shared | `cx.gpio(i)`, `cx.gpio_interrupt(i)` (`_CRS` order), `cx.pin_interrupt(..)` for a pin held as I/O |
| `I2c` | FreeBSD `iic_msg` transfers (repeated START, one STOP), one at a time or under one hold; reset | `cx.i2c(i)` (`I2cSerialBusV2`) |
| `Mailbox` | message registers and channel doorbells | `cx.mailbox(..)` (`_DSD mboxes`) |
| `RegisterRegion` | lease a field subset of a shared block (§8.1) | `cx.region(name)` |
| `Iommu` | device contexts ([iommu.md](iommu.md) §4.4) | `cx.iommu_context()` |

Operations that reach firmware sleep, so they need a sleepable context. A GPIO controller with
`_AEI` adds a `gpio_aei` child whose lines run `_Exx`, `_Lxx` or `_EVT`.

**I2C buses.** A controller adds an `iicbus` child once its provider is published
(`StartCx::add_iicbus`). With an ACPI path it is FreeBSD's `acpi_iicbus`: it takes `acpi0`'s node for
each device whose first `I2cSerialBus` names the controller (`take_child`), deleting and re-adding it
under the bus. `acpi0` still enumerates every device first, so the dependency walk is one pass, and
the moved node keeps its bus data, lines and edges. It is matched again as `Ident::Iic` by drivers
declaring `Ids::IicAcpi`, so an I2C device's driver attaches only under its bus. `iic`
(`Ids::IicGeneric`) then makes `/dev/iicN`.

**Operation-region handlers.** AML reaches I2C devices and GPIO pins through `GenericSerialBus` and
`GeneralPurposeIo` regions, served as `acpi_iicbus` and `acpi_gpiobus` serve them:

- A bus installs a handler on its controller's namespace node (an ACPI-hinted `iicbus` last in
  `start`; a `gpiobus` before `gpio_aei`) and removes it in `stop`.
- `lib/firmware/aml` serves an access with the nearest handler at or above the region; with none it
  fails.
- Installing runs `_REG (space, 1)` in each device under the node that declares a served region;
  removing runs `_REG (space, 0)` first. Firmware waits for `_REG`, which is why region edges are
  optional.
- `iicbus::acpi_space` decodes the `Connection` (10-bit addresses refused), sizes buffers per access
  attribute as ACPICA does, and runs the attribute's messages, returning FreeBSD's status byte. It
  does FreeBSD's attributes and also `Quick`, `ProcessCall`, `BlockProcessCall`, `RawBytes`,
  `RawProcessBytes`. Block reads are limited to 32 bytes.
- `gpiobus::acpi_space` reads and drives the connection's pins past any claim; input-only
  connections are not driven, output-only not read, and directions never change.
- A region a method creates after the handler arrived gets no `_REG`.

Not built: `Spi`, `Pinctrl`, `DmaEngine` and `Phy` provider traits.

## 10. Lifecycle

### 10.1 State machine

```
 bus enumerates -> NotPresent  (no match: "?" event)
                     | match + unit
                     v
                  Waiting --suppliers attached--> Attaching (attach, start)
                                        Decline: re-match | error: Failed | ok: Attached ("+")
 Attached --detach/disable/set driver, parent, Gone, shutdown--> Detaching ("-")
                                        -> NotPresent (node kept) or deleted
```

Transitions run on manager workers, never in a driver callback or interrupt. A detach of an
`Attaching` node waits for the attach to finish: a node is never detached half-attached.

### 10.2 Detach protocol

The same sequence runs for every `DetachReason` (`Requested`, `Forced`, `Parent`, `Gone`,
`Shutdown`, `Reset`, `DriverChange`, `StartFailed`):

1. **Ask** (only `Requested`): `may_detach()` and the busy count; a refusal returns `EBUSY`.
2. **Detach children**, depth first, and dependency consumers first, with reason `Parent`. A child
   or consumer still attaching or detaching on another thread is waited for. A bus must never stop
   under a child halfway through (it left a child holding the bus's grants). A child added once its
   parent is detaching never attaches, and `shutdown` waits for attaches in progress before it
   orders devices.
3. **Revoke publications** in reverse order and wait for calls inside to drain.
4. **Stop the hardware.** A device that sleeps when idle is switched on first and stays on. Call
   `stop(why)` (for `Gone`, reads may return all ones). Then settle DMA memory (§8.4).
5. **Tear down async sources** in reverse order: interrupt handlers removed synchronously,
   children, sysctls. The binding's registry is complete, since drivers have no other way to create
   them.
6. **Drop the instance.** Grants unmap, DMA memory frees, IRQ grants return; a driver's `Drop` may
   still touch registers. If the device may still be running, the instance is **kept** with its
   grants and memory: the device cannot attach again until reboot and the driver's module stays
   loaded. A powered device's registers then go back: no new holds, the last waited for, supplies
   down.
7. **Check the ledger.** Every grant must have come back. A leak is reported with the driver name.
8. **Release**: the node goes to `NotPresent` or is deleted, and the `-` event is emitted.

### 10.3 Surprise removal

A hot-unplugged device is reported by its bus and detached with reason `Gone`. Until `stop`, the
driver may see all-ones reads, failed transfers or timeouts; it treats them as errors, and the class
fails outstanding requests. USB deletes the unplugged interface's node once its driver has detached
(`Manager::delete_child`).

Not every root complex returns all ones: on the SC8280XP a completer abort is a fatal SError. PCIe
hotplug, when built, must refuse hotplug, tunnels and reset below a complex where errors are not
contained.

### 10.4 Attach failure

An attach error drops everything claimed; DMA memory returns once the device is known to have
stopped. `Decline` tries the next-ranked driver; `Wait(need)` waits; anything else is `Failed`
(`hw.bus.disable_failed_devices` as in FreeBSD). A `start` failure runs the detach protocol from
step 3 (`StartFailed`).

## 11. Userland projections

Generated from manager state and checked against FreeBSD 15.2 by `abi-check` (layouts) and
differential tests (strings and behavior on the same VM configurations).

### 11.1 sysctl

| Node | Source |
|---|---|
| `hw.bus.info` | `u_businfo { ub_version: 2, ub_generation }`; the generation changes on every visible change |
| `hw.bus.devices.<n>` | One `u_device` per node in tree order |
| `hw.bus.rman.<generation>.<n>.<m>` | Resource managers and their resources (§8.1); `ENOENT` past the last, `EINVAL` for a stale generation |
| `dev.<class>.<unit>.%desc`, `%driver`, `%location`, `%pnpinfo`, `%parent`, `%iommu` | Node fields, present while a driver is chosen |
| `dev.<class>.%parent` | Parent bus class |
| `dev.<class>.<unit>.*` | Driver sysctls, removed at detach |
| `hw.bus.disable_failed_devices`, `hw.bus.devctl_queue`, `devctl_nomatch_enabled` | FreeBSD semantics |
| `kern.abyss.bus.workers`, `.generation` | Extensions |

### 11.2 pnpinfo and location strings

Byte for byte FreeBSD's, because `devd.conf` and `devmatch` match on them.

| Bus | pnpinfo | location |
|---|---|---|
| PCI | `vendor=0x%04x device=0x%04x subvendor=0x%04x subdevice=0x%04x class=0x%02x%02x%02x` | `slot=%d function=%d dbsf=pci%d:%d:%d:%d` |
| ACPI | `_HID=%s _UID=%lu _CID=%s` | `handle=%s` |
| virtio, USB | FreeBSD's formats | FreeBSD's formats |

### 11.3 `/dev/devctl` and devd

A single reader, newline-terminated records: `+<name> at <location> <pnpinfo> on <parent>`,
`-<name> at …`, `? at … on <parent>`, and `!system=… subsystem=… type=…` notifications. The queue
is bounded by `hw.bus.devctl_queue` (0 disables it), and quoting follows `devctl_safe_quote_sb()`.
Subsystems send the notifications `devd`'s stock rules expect (`ACPI`, `IFNET`, `GEOM`, `USB`,
`DEVFS`, ...).

### 11.4 `/dev/devctl2`

| Request | Behavior |
|---|---|
| `DEV_ATTACH`, `DEV_DETACH` (`DEVF_FORCE_DETACH`), `DEV_ENABLE`, `DEV_DISABLE` | Manager operations |
| `DEV_SET_DRIVER`, `DEV_CLEAR_DRIVER` | Driver pin (§7.2) |
| `DEV_RESCAN` | `Driver::rescan`: a PCI bus adds the functions it finds new, removes those that have gone and leaves the others alone (only their header is read). `ENODEV` from other drivers |
| `DEV_DELETE` | Detach and delete a node. Without force, only one its bus says has gone (`ChildOps::present`) |
| `DEV_FREEZE`, `DEV_THAW` | Hold and release new attaches |
| `DEV_GET_PATH` | Path by locator |
| `DEV_RESET` | §13.3 |
| `DEV_SUSPEND`, `DEV_RESUME` | §6.3. `EBUSY` for a device already suspended, or below one that is; `EINVAL` to resume one that is not |

Names resolve by nameunit, `pciD:B:S:F` or ACPI path. All changing requests need driver privilege.
`/dev/devctl` is mode 0600, `/dev/devctl2` 0644.

### 11.5 Other surfaces

- **`/dev/pci`** (`sys/pci/src/user.rs`, `kernel/src/pciio.rs`): every request of `pci_user.c`
  (`GETCONF`, `READ`, `WRITE`, `GETBAR`, `ATTACHED`, `LISTVPD`, `BARMMAP`, `BARIO`). The node is
  `root:wheel` 0644; opening for writing needs securelevel 0 or below, and a read-only descriptor
  may only list. FreeBSD's `pciconf` runs unmodified.
- **CAM** (`sys/cam`): disks keep FreeBSD's names (`da`, `ada`, `nda`) with no CAM layer in the I/O
  path; CAM is only what userland sees. Each SIM registers a bus (`cam::Bus::register`: `ahcich`,
  `nvme`, `umass-sim`, numbered `scbusN` in order, `xpt0` last), with FreeBSD's registration order
  (NVMe from a `config_intrhook_oneshot`, which holds the root mount). `/dev/xpt0` answers
  `XPT_DEV_MATCH`, `XPT_PATH_INQ`, scans and `CAMGETPASSTHRU`; each `/dev/passN` answers the
  information requests and passes I/O CCBs to the SIM's own submission path (`cam::Sim`). CCBs are
  marshalled at `lib/base/abi` offsets checked by `abi-check`. `camcontrol` runs unmodified. SIMs
  hold drivers weakly, so CAM never keeps a detached driver's grants.
- **NVMe control devices** (`drivers/block/nvme/src/user.rs`): `/dev/nvmeN`, `/dev/nvmeNnM`
  (alias `nvmeNnsM`), mode 0600, with the ioctls of `nvme_ctrlr.c` and `nvme_ns.c` except the
  Linux-compatible and `perftest` ones. `ndaN` takes `NVME_GET_NSID` and passthrough.
  `nvmecontrol` runs unmodified. The NVMe SIM is not a device of its own in the tree, as in 15.x.
- **devfs**: driver cdevs are gated, with FreeBSD names, modes and owners.
- **`kldstat`, `modfind`, `kldfind`**: built-in modules ([modules.md](modules.md) §8.1).

## 12. Performance

The framework stays off hot paths. The bound is per component
([Performance](../dev/performance.md)).

- Interrupt dispatch is one indirect call; a completion runs where it was observed.
- Submission is a gate entry (per CPU, like `si_threadcount`) and one dynamic call, batched.
- A direct DMA map is address arithmetic with no callbacks; syncs are no-ops when coherent.
- A serialized driver's mutex is the same lock FreeBSD drivers take, taken by the framework.

Rules for hot paths: no topology lock, no allocation (use pools), no shared atomics, no more than
one level of dynamic dispatch, no thread hops. MSI-X queues are per CPU so completions run where
submissions did.

## 13. Verification and robustness

### 13.1 Verifier mode

Boot flags:

- `abyss.verifier`: dropped uncompleted bios panic; stalled drains are reported.
- `abyss.verifier.faults=N`: one resource grant in N fails, so attach error paths run.

Always on: the binding ledger (every grant and async source; detach checks all came back) and the
witness, which covers binding serializers, the topology lock and node state.

Detach stress tests (`kernel/src/tests.rs`) repeat detach and attach of virtio-blk and NVMe under
I/O and check the ledger.

### 13.2 Host testing

`lib/firmware/devtree` holds matching, ranking, ambiguity checks, the graph, cycle breaking, unit
allocation and userland encodings, tested against the ACPI corpus (`tests/corpus/`) and recorded
FreeBSD outputs. Drivers keep protocol logic testable against a fake register block.

### 13.3 Device reset and rebind

A driver whose device can recover without losing state userland holds does so itself (a GPU hang is
reset with buffers and open files intact). A device that cannot be brought back is failed or
reported gone.

A device is also reset from outside its driver (`DEV_RESET`), by its bus (`ChildOps::reset`):

- **A PCI function** by its function level reset, or by a trip through power state D3 if that resets
  it. One with neither is refused (`EOPNOTSUPP`) before its driver is touched. A bridge's reset is
  one of all behind it.
- **The bus behind a PCI Express port** (`devctl reset pci1`) by taking the port's link down. Until the
  link is up again nothing below the port is touched (§10.3). A port that is known to stop answering
  when its link goes down (the CIX Sky1's) is refused (`EOPNOTSUPP`): only a restart brings it back.
- The drivers of the device and of all below it are suspended first and resumed after (§6.3), so a
  mounted disk goes on; one that does not suspend makes it `EOPNOTSUPP`.
- With `DEVF_RESET_DETACH` they detach instead, with reason `Reset`; one that refuses makes it
  `EBUSY`. The device cannot attach until the reset is over.
- The bus keeps the registers PCI defines, for every function reset, and puts them back
  (`sys/pci/src/power.rs`). The messages of interrupts are written again from the interrupt domain's
  own copy, as an interrupt may move meanwhile.
- One that does not answer within a second is reported (`ETIMEDOUT`). It stays without a driver if that
  was detached; a suspended driver is told, and fails what waits.

Not built: re-attaching so that published class objects stay.

## 14. Not built and open

- Suspend and resume of the whole machine, wake interrupts.
- Addresses for a PCI function the firmware gave none: a rescan logs and leaves out a function none
  of whose address registers has one.
- PCIe hotplug and USB4 tunnels: needs a port-service driver, `_OSC` negotiation, sub-allocated bus
  numbers and windows, and IOMMU-translated or bounced DMA below external ports (never direct).
- IOMMU groups and device passthrough; x86 IOMMUs ([iommu.md](iommu.md) §9).
- Low-rate drivers outside the kernel: possible through grant proxies, since drivers see hardware
  only through grants and classes only through traits. Never for storage or network.
- Whether ithreads of a serialized driver should hold the serializer (today they do). Revisit if a
  latency benchmark shows a cost.
- The unbuilt items noted in §5.2, §5.5, §8.3, §8.4, §8.5, §8.6, §8.7, §9.3 and §13.3.
