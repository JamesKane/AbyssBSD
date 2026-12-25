# Graphics

- Status: **Draft**. A forward design for M-G. Decisions here become an ADR at the start of M-G,
  together with ROADMAP open decisions 6 (graphics ABI) and 7 (drivers ported from Linux)
- Date: 2026-10-27
- Scope: the kernel side of graphics and display: buffer memory, synchronization, job submission,
  modesetting, and the user interface to them. Video codecs, NPUs, and audio are out of scope (§13)
- Inputs: [DRIVER-MODEL.md](DRIVER-MODEL.md) (§5.3, §8.4–§8.6, §9, §13.3, §17 question 6), the
  clean-room specifications in `~/Projects/OS/chinese-wall/specs/` (`panthor`, `linlon-dpu`,
  `sky1-dp-tx`, `adreno-a690`, `qcom-mdss-dpu`), and FreeBSD with `drm-kmod` as userland sees it

The short version: **the DRM user interface as FreeBSD's ports see it, implemented natively in Rust,
with no LinuxKPI.** Userland (libdrm, Mesa, Wayland compositors, Xorg) runs unmodified from FreeBSD
packages. Inside, buffers are VM objects with a device pager, device address spaces are owned by
the DMA layer, fences are a small crate whose signalling paths cannot block on memory, and display
hardware is an aggregate of drivers behind a KMS class.

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal | Why |
|---|---|---|
| G1 | **FreeBSD's graphics userland runs unmodified**: `pkg install mesa-dri mesa-libs libdrm wayland sway` works as on FreeBSD with `drm-kmod` | The ABI target is FreeBSD userland ([ADR-0004](adr/0004-abi-target.md)). Vulkan and GL drivers are far beyond what we can write; Mesa already has panvk, Turnip, RADV, and Venus |
| G2 | **Drivers are safe Rust** and follow the driver model: framework-owned lifecycle, gates, grants | [DRIVER-MODEL.md](DRIVER-MODEL.md) G2, G4 |
| G3 | **No fence deadlock by construction**: the paths that signal fences cannot wait on memory reclaim | The defining bug class of GPU drivers (panthor 08 §8.4.2) |
| G4 | **A device can go away**: unbind, reset, or hang recovery never leaves userland holding memory the device can still reach, and never crashes the kernel | DRIVER-MODEL.md G2, G7 |
| G5 | **Performance parity** with FreeBSD and `drm-kmod` on the same machine, where FreeBSD has the driver | [ADR-0011](adr/0011-performance-parity.md), [ADR-0014](adr/0014-performance-parity-per-component.md) |
| G6 | **Both ISAs from the first driver**: nothing assumes x86 PAT, snooping, or a discrete GPU | Sky1 and the Q8B are non-coherent integrated GPUs; the X870E's are discrete and integrated |

### 1.2 Non-goals

- **LinuxKPI and `drm-kmod`.** Open decision 7 leans against them. This design assumes that, and
  needs only the user interface `drm-kmod` defines, not its internals.
- **Linux interfaces outside DRM**: sysfs, udev, uevents, fdinfo, debugfs. Where Mesa or a
  compositor needs what they give on Linux, we provide FreeBSD's equivalent (sysctl, devd).
- **fbdev** (`/dev/fb*`) for userland. The kernel console keeps its own path (§7.6).
- **New userland graphics APIs.** M-D's compositor (Scoria's `scoriad`, on libdrm, GBM, and
  Vulkan) uses the same interfaces as everything else.

## 2. The ABI decision

**Proposal: DRM-compatible, as FreeBSD userland sees it.**

- Userland reaches GPUs through `/dev/dri/card<N>` (primary, modesetting) and
  `/dev/dri/renderD<128+N>` (render-only) device nodes, with the DRM ioctls, `read()` for events,
  `mmap()` at offsets the driver hands out, and `poll`/kqueue.
- **Request numbers are FreeBSD's.** libdrm on FreeBSD is built with `<sys/ioccom.h>`, whose
  direction bits and 13-bit size field differ from Linux's `_IOC`. The dispatcher decodes
  FreeBSD's encoding. It never assumes Linux numbering.
- **Structure rules are DRM's.** A caller may pass a structure shorter or longer than the
  kernel's. Shorter is zero-extended; longer must have zero tail bytes (panthor 10 §10.1.2).
  Object arrays carry a stride (panthor 10 §10.1.3).
- **Driver identity is Linux's driver name** in `DRM_IOCTL_VERSION` (`panthor`, `msm`, `amdgpu`,
  `virtio_gpu`), because Mesa's loader selects its driver by it. These names go in
  `compat-deviations.md` only where FreeBSD's `drm-kmod` would report something else.
- **Discovery is FreeBSD's.** How libdrm on FreeBSD finds devices and bus information (devfs names,
  `hw.dri.*` and `dev.drm.*` sysctls) is **to record** from FreeBSD 15.1 with `drm-kmod` on the
  build server, and reproduced byte for byte, as `devinfo` is.

**Why not a new interface.** It would mean new Vulkan and GL drivers, or a translation layer in
userland, for every GPU. That is several person-decades of Mesa. M-D's compositor runs on libdrm,
GBM, and Mesa's Vulkan drivers from ports ([DESKTOP.md](DESKTOP.md) §6) and gains nothing from a new kernel
interface that DRM/KMS lacks.

**Sources.** We may use DRM's user interface headers (`include/uapi/drm/*.h`, MIT), libdrm (MIT),
Mesa (MIT), and the clean-room specifications. Kernel sources are used only where the file is
under MIT or BSD terms, checked per file (amdgpu's are largely MIT; NVIDIA's open kernel modules
are dual MIT/GPL). GPL-only DRM core and driver files are never read
([ADR-0007](adr/0007-license-and-clean-implementation.md)).

## 3. Overview

```
 userland    Mesa (panvk, Turnip, RADV, Venus)   libdrm   compositor / Xorg   kmscube   igt
──────────────────────┬──────────────────────────────────────────┬───────────────────────────────
 files                │ /dev/dri/cardN  /dev/dri/renderD128+N    │ dma-buf fds, sync-file fds
                      │ (DRM file: handle tables, events, master)│ (file types: SCM_RIGHTS, kqueue)
──────────────────────┴──────────────────────────────────────────┴───────────────────────────────
 sys/drm      ioctl dispatch · GEM handles · PRIME · syncobj · KMS atomic core · vblank · leases
              render class (RenderDevice)             │ kms class (KmsDevice; CrtcHw, PlaneHw, …)
──────────────────────────────────────────────────────┴──────────────────────────────────────────
 (in sys/drm) Fence (syncobj.rs) · timeline syncobj · Reservation (resv.rs) · SyncFile · sw_sync; no separate crate
 sys/vm       BufferObject (VM object + device pager) · DmaBuf · reclaim hooks
 sys/vm::dma  IoAddressSpace · IoPageTable<F> · BusAddr · ReservedRegion       (+ sys/iommu, after v1.0)
──────────────────────────────────────────────────────────────────────────────────────────────────
 drivers      gop-kms   virtio-gpu   panthor   linlondp + sky1-dp + phy + panel   amdgpu   msm …
──────────────────────────────────────────────────────────────────────────────────────────────────
 libs         drivers/gpu/common/edid · DP AUX and link training (drivers/gpu/cix/sky1-dp-tx, not yet a shared lib) · drivers/gpu/common/drm-fourcc · drivers/gpu/common/kms-check (host-tested)
```

| Crate | Contents | `unsafe` |
|---|---|---|
| `sys/drm` | DRM files and ioctls, GEM handle tables, PRIME, syncobj, the KMS object model and atomic core, vblank, master and leases, the render and KMS class traits | none beyond the char class |
| (was `sys/fence`) | Fences, timeline objects, reservations, sync files live in `sys/drm` (`syncobj.rs`, `resv.rs`, `sync_file.rs`, `sw_sync.rs`); a separate crate was not needed | none |
| `sys/vm` (extended) | `BufferObject`, the device pager, `DmaBuf`, reclaim integration | yes (it is the VM) |
| `sys/vm::dma` (extended) | `IoAddressSpace`, `IoPageTable<F>`, `BusAddr` | yes |
| `drivers/gpu/common/edid`, `drivers/gpu/common/drm-fourcc`, `drivers/gpu/common/kms-check` | Pure logic: EDID and DisplayID, DP link training state machines, pixel formats and modifiers, atomic-state validation | forbidden |
| `drivers/gpu/` | GPU and display drivers | **forbidden** |

## 4. Memory

### 4.1 Buffer objects

A **`BufferObject`** is a VM object (FreeBSD's `vm_object_t` role) with a device pager. It is the
single type behind GEM handles, dma-bufs, scanout buffers, and GPU allocations.

| Backing | Used for | Pages |
|---|---|---|
| `System` | Most buffers on integrated GPUs (Sky1, Q8B, Radeon iGPU) | Ordinary pages, allocated at first fault or first pin, swappable while unpinned |
| `Contiguous` | Scanout without an IOMMU, firmware buffers | From a `ReservedRegion` or a contiguous allocator |
| `DeviceLocal` | VRAM on discrete GPUs | A range of a BAR, managed by the driver's allocator; evicted to `System` |
| `Imported` | A dma-buf from another device | The exporter's object, attached (§4.4) |

- **Unified and discrete memory.** The same buffer type serves both kinds of machine. On a
  system on a chip whose display and graphics engines share the processor's memory (Sky1, the Q8B,
  the Radeon iGPU), a buffer is `System` pages and moving it between devices is a matter of mapping
  the same pages, not copying. On a discrete card it may be `DeviceLocal`, and sharing it makes it
  `System`. Two more properties are chosen **per buffer by the driver**, not assumed from the
  architecture: the **cache mode** of its CPU mappings (write-back, write-combined, uncached) and
  whether devices see the processor's writes without cache maintenance (**coherent**). The Sky1 and
  Q8B display and graphics engines do not snoop, so their buffers are `System` and not coherent:
  the core calls the driver's `sync_for_device` before a commit shows one, and `sync_for_cpu`
  before the processor reads what a device wrote. A snooping device (any x86 machine's) is
  coherent and costs nothing. `Placement` (backing, cache mode, coherent) is data the driver gives
  when a buffer is made; only `System` pages, cached or write-combined (§16.15), are built so far, and the
  others refuse with `EOPNOTSUPP` until the virtual memory support they need exists.
- **Lifetime.** A buffer is counted, held by GEM handles, dma-buf files, CPU mappings, device
  mappings, and in-flight jobs. It is **not** binding memory: it may outlive the driver that made
  it (DRIVER-MODEL.md §4.1). After the binding goes, its device mappings are gone (§4.3) and CPU
  faults on `DeviceLocal` pages deliver `SIGBUS`, as FreeBSD does for a destroyed device's pager.
- **Pinning.** A buffer the device is using right now (scanout, an active job) is pinned. Unpinned
  buffers may be evicted. Pin counts belong to the binding's ledger.
- **Labels and accounting.** Per-file and per-device totals are exported through sysctl
  (`kern.abyss.drm.*`), in place of fdinfo.

### 4.2 CPU mappings

- `mmap` on a DRM file at an offset the driver returned (`*_MMAP_OFFSET`) resolves, through the
  file's offset table, to the buffer. This is FreeBSD's `d_mmap_single` returning a VM object, and
  [DRIVER-MODEL.md §9.1](DRIVER-MODEL.md#91-classes)'s `CdevOps::mmap` should be specified the
  same way when the char class is built.
- Each mapping has a **cache attribute** chosen by the driver per buffer: write-back, write-combined,
  or uncached. It is fixed for the buffer's life.
- **The type is the frame's, not the mapping's** (backlog X18; FreeBSD's `pmap_page_set_memattr`). Both
  architectures leave memory mapped with two cache types undefined, and the kernel's direct map is a
  mapping. So a write-combined buffer is made of write-combined *frames*:
  - `PageOps::alloc_combining` takes them from a pool (`vm::typed`, `kernel/src/mm/combining.rs`) of blocks,
    2 MiB where there is one: a whole leaf of the direct map. Adding a block rewrites its direct map
    entries, flushes every CPU's translations of it, and then writes its lines back out of the caches.
    FreeBSD does this for each page; a block at a time, a buffer costs no flush of its own.
  - Freed frames stay in the pool for the next buffer and count as free. Blocks with none in use are made
    write-back again and given back when the page daemon or an allocation is short of memory. A drop may
    happen where the other CPUs cannot be waited for, so it never changes a type.
  - The kernel reads and writes such a page through the direct map as programs do: reads are slow, and
    there is no cache maintenance around it.
  - `/dev/mem` maps a frame with the type it has when it is first touched; a mapping made before the type
    changed is not looked for. A page a child copied out of a buffer it inherited as a
    copy is an ordinary one, and the buffer's own pages never move into the child's object.
  - On Arm, a large leaf in use is split by way of an invalid entry, so for a moment the block is not
    mapped. The entry is written through another address, and an access from another CPU that faults is
    tried again (`mmu::retry_fault`, as FreeBSD's `pmap_klookup` check). Nothing that the exception
    entry touches before it has saved its state may be in the direct map: kernel stacks are not, and the
    CPUs' own blocks are in the image.
  - **Cost** (X870E, 2026-12-23, against the kernel before; `tests/perf/graphics/results/x18-*`): glmark2 at
    0.999 of the frame rate, geometric mean of 32 tests over three runs, the worst test 0.98. `drmbench`'s
    times at 1.002 (13 values, two boots a side): making a write-combined buffer takes 0.92 (1 MiB) and
    0.86 (4 KiB) of the time, an ordinary 1 MiB one 1.03. Compute submission was 5 to 10% slower on one of
    the two boots and level on the other; why is not known.
- **Population is at fault time**, under the object lock, never under a fence wait.
- **Revocation.** `BufferObject::revoke_cpu_mappings()` tears down every user mapping, for eviction,
  for a moving `DeviceLocal` buffer, and for power transitions. The next access faults it back in.
- **Explicit cache maintenance** for non-coherent devices: `sync_for_cpu(range)` and
  `sync_for_device(range)`, behind the driver's `BO_SYNC` and dma-buf's `DMA_BUF_IOCTL_SYNC`.
- **User-mapped device pages.** A read-only page of a granted register window (panthor's
  `LATEST_FLUSH_ID`) is a `UserMmioPage` grant served by the same pager. It is swapped for a page of
  RAM holding a fixed value while the device is powered down, and its mappings are revoked on every
  power transition.

### 4.3 Device address spaces

GPUs translate through their own page tables, or through a system IOMMU context the driver
switches. Both are owned by the DMA layer, not the driver.

```rust
/// An address space a device translates through: a GPU VM, an SMMU context bank, a firmware window.
pub struct IoAddressSpace<F: PteFormat> { /* tables, IOVA allocator, ASID */ }

/// A page-table format: levels, granule, block sizes, and how one entry encodes an address.
pub trait PteFormat {
    const LEVELS: u8;
    const GRANULE: PageSize;
    fn encode(addr: BusAddr, attrs: PteAttrs) -> u64;   // safe: BusAddr is opaque
}

impl<F: PteFormat> IoAddressSpace<F> {
    pub fn map(&self, va: IoVa, bo: &BufferObject, range: PageRange, prot: Prot) -> Result<(), DmaError>;
    pub fn unmap(&self, va: IoVa, len: ByteCount) -> Unmapped;      // the TLB flush is a fence-able token
    pub fn root(&self) -> DeviceTableRef;                           // opaque; written into a register or ring
}
```

- **`BusAddr`** is opaque. It comes only from a mapping, and can be written only into a `PteFormat`
  entry or a register field typed as an address. Drivers still never see a physical address
  (DRIVER-MODEL.md §8). A user-visible device address (the NPU returns one) requires an IOMMU
  behind the device.
- **Formats** are data the driver supplies: Mali's AArch64-style tables (panthor 04), Adreno
  through per-process SMMU TTBR switching (`CP_SMMU_TABLE_UPDATE`, adreno-a690 03 §4), AMD's GPUVM.
  The SMMUv3 stage-1 backend uses the same AArch64 format, so it is one implementation.
- **`VM_BIND`.** Binding and unbinding are asynchronous operations with in-fences and out-fences
  (panthor 10 §10.4.3, msm). Page-table memory for a bind is allocated **before** the operation
  enters the fence-signalling path (§5.3).
- **Fixed windows and holes** (the NPU's 4 GiB windows less their top GiB, the Q8B VPU's TZ-reserved
  low 600 MiB, the GMU's fixed IOVAs) are constraints on the address space's IOVA allocator.

### 4.4 Sharing: dma-buf

- A **dma-buf** is a file (`DTYPE_DMABUF`, an AbyssBSD addition; FreeBSD's `drm-kmod` implements it
  inside LinuxKPI), so it passes over `SCM_RIGHTS`, can be `mmap`ed, and works with kqueue.
- **PRIME** (`PRIME_HANDLE_TO_FD`, `PRIME_FD_TO_HANDLE`) exports a GEM handle as a dma-buf and
  imports one as a handle. Importing a buffer the file already has returns the same handle.
- **Attachments.** Each importing device attaches, and gets its own device mapping of the
  exporter's buffer. The exporter decides placement: a `DeviceLocal` buffer shared with another
  device migrates to `System` and is pinned while attached.
- **Coherency between devices.** The producer's fence is the hand-off point. If the consumer does
  not snoop (Sky1's and the Q8B's display controllers), the producer's completion includes the
  cache clean. This is a property of the attachment, not a driver decision.
- **Implicit sync.** Each buffer has a reservation (§5.2). Userland that does not use explicit
  sync gets correct ordering from it, as on Linux and FreeBSD.

### 4.5 Reclaim

- Evictable buffers register with the VM's pageout as a **reclaim source**: under pressure,
  idle unpinned buffers are evicted (VRAM) or their pages swapped out (`System`).
- Reclaim **may wait on fences**. So nothing that signals a fence may wait on reclaim. §5.3 makes
  that a type rule.

## 5. Synchronization

### 5.1 Objects

| Object | What it is | User-visible as |
|---|---|---|
| `Fence` | One-shot completion with an error, a timeline, and a sequence number. Callbacks run in the signaller's context | Inside syncobjs, sync files, and reservations |
| `Timeline` | Ordered sequence of fences from one ring, group, or context | — |
| `SyncObj` | A container for one fence (binary) or a timeline of points | A per-file handle: the DRM syncobj ioctls, including `TIMELINE_WAIT`, `TRANSFER`, `QUERY` |
| `SyncFile` | A file holding one fence (possibly merged) | An fd: `poll`/kqueue `EVFILT_READ` signal on completion, `SYNC_IOC_MERGE`, `SYNC_IOC_FILE_INFO` |
| `Reservation` | Per-buffer list of fences by usage (kernel, write, read, bookkeeping) | Implicit sync; `DMA_BUF_IOCTL_EXPORT_SYNC_FILE` and `IMPORT_SYNC_FILE` |

- Waits take absolute `CLOCK_MONOTONIC` deadlines, as the DRM ioctls do.
- **Deadline hints** from a waiter (a compositor waiting for the next vblank) propagate to the
  fence's driver, which may raise its frequency (`PerfDomain`, DRIVER-MODEL.md §9.3).
- A syncobj can be waited on through an eventfd (FreeBSD has eventfd), for compositors' event loops.

### 5.2 Locking several buffers

A submission locks the reservations of every buffer it uses. That needs a **wound-wait mutex**
with an acquire context: when two submitters lock overlapping sets in different orders, the
younger backs off, drops what it holds, and retries. `sys/sched` gains a `WwMutex` with an
`AcquireCx`, checked by the witness. FreeBSD has no counterpart outside LinuxKPI.

### 5.3 The signalling rule, and who may finish a fence

Between the point a fence is published (another thread can wait on it) and the point it signals,
the code must not:

- allocate memory with a call that may sleep for reclaim;
- take a lock that is ever held while allocating that way;
- wait on another fence that could depend on this one.

These are kept by each driver's signalling path and checked by review.

**Finishing is a type** (`drm::fence`, 2026-12-23). `completion()` gives a fence and its `Completer`, the
right to finish it:

- `complete` and `fail` use the right up, so a fence finishes once.
- Dropping it fails the fence with `ECANCELED`: an early return, or a queue torn down with the job in it,
  leaves no one waiting.
- A right kept for ever is covered by neither, so whoever holds one for a device keeps a **deadline**.
- How a fence ended is `Fence::outcome`; a sync file's status is the negative error.

`tools/modelcheck` checks the hand-over between finishing and asking to be told (`tests/fence.rs`).

| Fence | How it finishes | If the device never answers |
|---|---|---|
| `virtio-gpu`, a fenced command | A `Completer` held with the command; an error answer fails it | Fails with `ETIMEDOUT` after 120 s in which the device answered nothing; what the command holds stays the device's. A thread looks for those who only wait to be told. `stop` resets the device, then drops the rest |
| `/dev/sw_sync` | A `Completer` on its timeline | Closing the timeline drops them |
| Radeon, a job | The ring's number in memory, looked at | No progress for 2 s: the ring is reset, its jobs count as finished |
| Mali (`panthor`), a job | The queue's number in memory, looked at | The firmware's progress timeout fails the group. Firmware that stops, or does not answer, is taken for dead: the GPU is reset, then the jobs of the groups on it finish with an error (§17 step 7) |

The two that look at a number have no right to hand out: the number is the device's to write, and one store
finishes many jobs. They report no failures through `outcome` yet; a program learns of a lost job from the
driver's own requests.

**Not built:** a context token (`FenceSignalCx`) that would make the first two of these rules a type too, by not
giving a `Sleepable` between arming a job and its end, with the witness treating "finishing a fence" as a lock
class.

## 6. Job submission

GPUs differ in who schedules: the kernel feeds rings (virtio-gpu, older AMD), or firmware
schedules groups the kernel binds to slots (panthor's CSF, Adreno's ringbuffers with GMU
assistance, AMD's MES, NVIDIA's GSP). `sys/drm` provides the common part once:

- **An entity per queue** (a panthor group queue, a ring), with priority from the DRM rules
  (`PANTHOR_GROUP_PRIORITY_*`, `capable` checks mapped to FreeBSD privileges).
- **Dependency resolution.** A job is held until its in-fences signal. Waiting is a fence
  callback, not a sleeping thread.
- **Run.** When ready, the job is handed to the driver's `RenderDevice::run(job, &mut
  FenceSignalCx) -> Fence`. For firmware schedulers, `run` writes to the ring and rings the doorbell.
- **Timeouts.** Each job has a deadline (panthor's default is in 07 §7.11). A timeout calls the
  driver's `timed_out`, which recovers in place (reset the engine, reload firmware, re-bind slots,
  DRIVER-MODEL.md §13.3) and reports which context was guilty. Guilty contexts are banned and
  their later submissions fail with `ECANCELED`, as on Linux.
- **No thread hop on the submit path.** Submission runs in the ioctl's thread up to the doorbell,
  unless a dependency is pending. Completion runs in the interrupt's filter or ithread
  (DRIVER-MODEL.md §6.5).
- Render drivers are `Concurrency::Concurrent`. Under `Serialized`, every ioctl would serialize
  with the interrupt threads.

## 7. Display (KMS)

### 7.1 Object model

The atomic KMS model: **CRTCs**, **planes** (primary, overlay, cursor), **encoders**,
**connectors**, **bridges** and **panels**, each with typed properties. Userland sees DRM's object
IDs, property IDs, and blobs. Legacy (non-atomic) ioctls are implemented on top of atomic commits,
as on Linux.

### 7.2 Hardware traits and aggregates

Display hardware is usually several devices (DRIVER-MODEL.md §5.3): on Sky1, the DPU (`CIXH5010`),
the DP transmitter (`CIXH502F`), the USB-DP combo PHY, an eDP panel (`CIXH5040`), and a backlight
(`CIXH5041`). Each member is a driver that publishes a narrow trait:

| Trait | Implemented by | Main operations |
|---|---|---|
| `CrtcHw` | DPU pipelines | `check(&CrtcState)`, `commit(&CrtcState, &mut CommitCx)`, vblank enable, scanout position |
| `PlaneHw` | DPU layers | formats and modifiers, `check`, `commit` |
| `EncoderHw` | DP-TX, HDMI, DSI | `mode_valid`, `enable(mode)`, `disable`, link training (with `lib/dp`) |
| `ConnectorHw` | DP-TX, panels | `detect`, EDID read, hot-plug interrupts, HPD-IRQ |
| `PanelHw`, `BacklightHw` | panel and backlight drivers | power sequencing, brightness |

A **synthetic aggregate node** (DRIVER-MODEL.md §5.5) attaches when its members have. It owns the
KMS publication, builds the object graph from firmware (`_DSD` graph endpoints, or the platform
description), and runs commits. A member that detaches takes the aggregate down first (graph
order), and the KMS device is revoked through its gate.

### 7.3 Atomic commits

- `check` is pure: `drivers/gpu/common/kms-check` validates the generic rules (plane-CRTC compatibility, format
  and modifier support, scaling limits, bandwidth when the driver gives a model) on the host. The
  driver's `check` adds hardware limits.
- Commits may be **nonblocking**. They wait on their buffers' fences (`IN_FENCE_FD`), program the
  hardware at the next vblank, and signal `OUT_FENCE_PTR` and page-flip events. The wait is not the
  caller's: a thread per controller has it (`sys/drm/src/later.rs`), the new state counts at once, and
  another commit to the controller gets `EBUSY` until the frame shows. While the caller waited itself,
  a program could not begin its next frame before the last was drawn, and the engine of the UHD 630
  stood idle 6% of the time.
- **Events** (vblank, flip complete, `CRTC_SEQUENCE`) are read from the DRM file, as on Linux.
- **The commit sleeps.** The hardware is programmed on the committing thread, or on the one that
  waited for the drawing, under a sleeping lock
  (`drm commit`, level 240), so a controller or an encoder may ask firmware for clocks and resets:
  `EncoderHw::enable` and `disable` take the thread's `Sleepable`, and `CrtcUpdate` carries it.
  No spin lock is held over either. The vertical blanking handler never takes the commit lock.

### 7.4 Connectors, hotplug, and EDID

- Hot-plug interrupts and DP HPD-IRQs are handled in the connector driver's thread handler. They
  produce a devd notification (the exact `system`/`subsystem`/`type` strings are **to record**
  from FreeBSD's `drm-kmod`) and the DRM hotplug event that compositors listen for.
- EDID and DisplayID are parsed by `drivers/gpu/common/edid`, which is host-tested and fuzzed. Monitor data is
  untrusted input.
- DP over USB-C needs the Type-C event provider and PHY lane leasing (DRIVER-MODEL.md §9.3).

### 7.5 Firmware handover

UEFI leaves a display running (GOP). The design keeps it lit:

1. Boot: the kernel console draws on the GOP framebuffer (`fb-console`, as today).
2. **`gop-kms`**, a minimal KMS driver over the GOP framebuffer (one CRTC, one plane, one
   connector, no modes but the current one), is the first KMS device. It gives compositors a
   `/dev/dri/card0` on any UEFI machine and in QEMU, like Linux's simpledrm.
3. When a native display driver attaches for the same output, it **adopts** the running state
   (attach input `FirmwareState::LeftRunning`: no reset, read the current mode and scanout
   address), and `gop-kms` detaches. On the Q8B the SMMU's boot identity mapping for the display,
   and on Sky1 the IORT reserved-memory region for the GOP splash, stay until the first native
   modeset (DRIVER-MODEL.md §8.4).
4. The console moves with it (§7.6).

### 7.6 Kernel console

FreeBSD's `vt` picks among framebuffer back ends by priority (`vt_allocate`/`vt_deallocate` in
`sys/dev/vt/vt_core.c`): `vt_efifb` at boot, then `vt_fb` when a DRM driver registers a
framebuffer. AbyssBSD's `sys/vt` does the same: a KMS device publishes a console framebuffer, `vt`
switches to it, and switches back to the GOP buffer if the device detaches. When a DRM master holds
the display, `vt` stops drawing (`KDSETMODE` `KD_GRAPHICS`) as on FreeBSD, and panics take the
display back.

### 7.7 Backlight

Backlights are FreeBSD's `backlight(9)` devices (`/dev/backlight/backlight<N>`,
`<sys/backlight.h>`), so `backlight(8)` works. The DRM connector also exposes them as a property.

## 8. Device files and policy

- **Primary nodes** (`card<N>`) allow modesetting by the **DRM master** only. The first opener
  becomes master. `SET_MASTER`/`DROP_MASTER` need the same privilege checks as FreeBSD's
  `drm-kmod` (to record). Leases (`MODE_CREATE_LEASE`) let a compositor give a VR headset or
  another client its own CRTCs.
- **Render nodes** (`renderD<128+N>`) never modeset and never authenticate. Any process with access
  may submit work.
- **Permissions** come from devfs (`devfs.rules`; the `video` group, as FreeBSD's ports expect).
- **Capsicum.** An open render node, dma-buf, and sync file work in capability mode, so a sandboxed
  client can render. That needs `cap_rights` for their ioctls.
- **Jails.** Device nodes are hidden from jails unless devfs rules expose them, as on FreeBSD.

## 9. Drivers and order

| Order | Driver | Hardware | Why here |
|---|---|---|---|
| 1 | `gop-kms` | Any UEFI machine, QEMU, bhyve | Exercises the DRM file, GEM, KMS core, events, and console handover with no GPU |
| 2 | `virtio-gpu` 2D, then 3D (Venus, virgl) | QEMU | The test vehicle for fences, syncobj, dma-buf, and submission. Venus needs host-visible blob memory |
| 3 | Sky1 display: `linlondp` + DP-TX + combo PHY + eDP panel + backlight | Orange Pi 6 Plus | Specifications exist; the Tier 1 arm64 board's only display path |
| 4 | `panthor` (Immortalis-G720) | Orange Pi 6 Plus | Specifications exist; the hardest test of firmware loading, device MMUs, and the scheduler |
| 5 | amd64 native: RDNA2 (Radeon 610M iGPU, Navi 22) | X870E, Z690-A | §13 question 1; the desktop's metal target (DESKTOP.md §13) |
| Tier 2 | `msm` (Adreno 690 + DPU1) | Radxa Dragon Q8B | Specifications exist; depends on the PEP providers and the SMMUv2 backend |

The ROADMAP's M-G entry names RDNA2 as the first native GPU. The X870E has no Intel GPU: its boot
GPU is an NVIDIA RTX 4070, and its CPU has an RDNA2 iGPU.

## 10. Prerequisites from earlier phases

| Need | Where |
|---|---|
| Firmware store (GPU firmware by GPU ID) | DRIVER-MODEL.md §8.6 (P8) |
| Clock, reset, power, and SCMI providers; the platform description | DRIVER-MODEL.md §5.5, §8.5, §9.3 (P8) |
| Runtime PM with driver-held `PowerRef` | DRIVER-MODEL.md §8.5 (after v1.0) |
| `PerfDomain` (GPU DVFS) and thermal capping | DRIVER-MODEL.md §9.3 (after v1.0) |
| IOMMU backends (SMMUv3, SMMUv2) and device address spaces | DRIVER-MODEL.md §8.4 (SMMUv2: after v1.0) |
| `SCM_RIGHTS`, kqueue, eventfd, shared memory | P6 |
| evdev (compositors read input from `/dev/input/event*`) | `sys/evdev` (USB track) |
| VM objects with pagers, swap | P5, P11 |

## 11. Testing

- **Host**: `drivers/gpu/common/edid` and `drivers/gpu/cix/sky1-dp-tx` (its link-training simulator) against captured EDIDs and DP traces (fuzzed); `drivers/gpu/common/kms-check`
  against recorded atomic states; finishing a fence is model-checked with the in-house checker
  (`tools/modelcheck`); timelines and the wound-wait lock are not yet.
- **Differential**: the DRM ioctl results from libdrm's test programs (`modetest`, `drmdevice`) and
  `kmscube` on AbyssBSD and on FreeBSD with `drm-kmod`, on the same VM or machine.
- **Conformance**: igt-gpu-tools (MIT) for the DRM core and KMS, Vulkan CTS and dEQP for Mesa
  drivers, run the way kyua is: per test case against FreeBSD's result, or Linux's where FreeBSD
  has no driver, with known failures listed.
- **Detach stress**: unbinding a GPU under load leaves no mapping the device can reach, and userland
  sees `ENODEV` and `SIGBUS`, never a kernel fault (G4).

## 12. Performance

Components (ADR-0014), each against FreeBSD with `drm-kmod` on the same machine:

- `drm.submit`: submission rate and latency of empty and small jobs (virtio-gpu, amdgpu);
- `drm.bo`: buffer create, map, fault, and free;
- `drm.prime`: export and import, and cross-device scanout of a rendered buffer;
- `drm.flip`: page-flip latency to the vblank, and compositor frame time under `sway`;
- `drm.fence`: wait latency for an already-signalled and a just-signalled fence;
- application benchmarks (`vkmark`, `glmark2`, including the jellyfish scene of the acceptance
  capture, §14) as diagnostics.

Where FreeBSD has no driver (panthor on Sky1, msm on the Q8B), there is no baseline, and
[PERFORMANCE.md](PERFORMANCE.md) has no rule for that case yet (§13 question 7). Until it does,
those results are recorded and do not gate.

## 13. Open questions

1. **The amd64 native GPU.** Decided in [ADR-0018](adr/0018-desktop-architecture.md), which
   [ADR-0026](adr/0026-desktop-scoria.md) keeps: RDNA2 (amdgpu sources largely MIT, FreeBSD has
   `drm-kmod` amdgpu for a baseline). The Z690-A has a Navi 22 card, and the X870E and B650E have
   RDNA2 iGPUs. The
   RTX 4070 (NVIDIA's open kernel modules are dual MIT/GPL, GSP firmware does most of the work,
   and FreeBSD's baseline is NVIDIA's own driver) comes later.

   **2026-11-24:** both X870E GPUs were brought up far enough to read them, and the owner has chosen to
   carry the **Radeon first, on the iGPU**, to completion (§16), matching the ADRs. The RTX 4070
   (`drivers/gpu/nvidia/drmn`, `drivers/gpu/nvidia/nvgpu`, the clean-room `nvidia-nova` specification) stays where it
   stopped: identified, its Video BIOS and firmware files read, and the firmware security microcode's FRTS
   command run once on request (§9 of HARDWARE.md); the GSP boot waits.
   On FreeBSD a native GPU driver is a child of the PCI function's `vgapci` (`drmn0` under `vgapci0`
   in the QEMU corpus); the native drivers attach the same way.

2. **FreeBSD's discovery and policy details** (§2, §7.4, §8): sysctl names, devd strings, master
   privileges, device node modes. Record them from FreeBSD 15.1 with `drm-kmod` before writing
   `sys/drm`.
3. **Video codecs and NPUs.** The Linlon VPU and Iris speak V4L2 memory-to-memory; FreeBSD has no
   V4L2 in the kernel. The Zhouyi NPU has its own character device. They share §4 and §5 but need
   their own user-interface decision. A separate media document.
4. **`DTYPE_DMABUF` and `DTYPE_SYNCFILE`** are AbyssBSD additions. Does any FreeBSD tool (`fstat`,
   `procstat -f`) need to show them a particular way?
5. **Display Stream Compression, MST, VRR, HDR, and color management.** Not needed for the first
   drivers; the property model leaves room.
6. **Scheduler priority and privilege.** Which FreeBSD privilege stands for Linux's
   `CAP_SYS_NICE` in high-priority GPU contexts.
7. **Parity without a FreeBSD baseline.** ADR-0014 assumes FreeBSD runs the component. For drivers
   FreeBSD lacks, either the component does not gate, or it gates against another FreeBSD
   measurement of the same work (software rendering, or the same Mesa workload on a GPU FreeBSD
   does drive). Decided with the M-G ADR.

## 14. Phasing within M-G

M-G is accepted on **stock Wayland and Sway**: FreeBSD 15.1 packages (`pkg install sway foot
fastfetch glmark2 grim`), unmodified, with no AbyssBSD patches or settings beyond the renderer
choice in `WLR_RENDERER`. Scoria's `scoriad` is M-D's acceptance, not M-G's (DESKTOP.md §15).

Each step that puts a display up exits with the same **acceptance capture**: a `grim` screenshot of
a Sway session, taken on the machine under test and kept with the run's results, showing two
windows in their Sway frames:

1. a `foot` terminal running `fastfetch`, which names the OS (as FreeBSD 15.1-RELEASE: the compatibility contract keeps `uname -s` and `os-release` FreeBSD, docs/compat-deviations.md), the CPU, and the GPU;
2. glmark2's 3D jellyfish scene (`glmark2-es2-wayland -b jellyfish:show-fps=true --run-forever`),
   with its frame rate on screen.

The run's log records glmark2's `GL_RENDERER` and Sway's renderer, so the capture says what drew
it. Frame rates are diagnostics (§12), not gates.

| Step | Work |
|---|---|
| **M-G.0** | This document finalized, the ADR for open decisions 6 and 7, and FreeBSD `drm-kmod` behavior recorded (§13 question 2) |
| **M-G.1** | `sys/drm` core (files, GEM, KMS atomic core, events), `gop-kms`, `vt` handover. Exit: the acceptance capture on `gop-kms` in QEMU and on both reference machines, with software rendering (Sway on `pixman`, jellyfish on llvmpipe) |
| **M-G.2** | fences (in `sys/drm`), syncobj, sync files, dma-buf, `BufferObject` and its pager, `virtio-gpu` 2D. Exit: igt's core tests pass in QEMU, and the acceptance capture on `virtio-gpu` 2D with software rendering |
| **M-G.3** | `virtio-gpu` 3D (Venus), with dma-buf import and export through DRM format modifiers. Exit: `vkcube` and Vulkan CTS subsets in QEMU, and the acceptance capture accelerated: Sway on wlroots' Vulkan renderer over Venus (`WLR_RENDERER=vulkan`, with explicit sync), jellyfish on Zink over Venus |
| **M-G.4** | Sky1 display aggregate. Exit: native modesetting on the Orange Pi 6 Plus, hotplug, backlight, and the acceptance capture on the Sky1 display with software rendering |
| **M-G.5** | `panthor`. Exit: panvk runs `vkcube` and the CTS subset on the Orange Pi 6 Plus, and the acceptance capture there accelerated: Sway on Vulkan over panvk, jellyfish on panfrost |
| **M-G.6** | amd64 native GPU (RDNA2). Exit: parity with FreeBSD `drm-kmod` on the X870E and the Z690-A, and the acceptance capture on each accelerated: Sway on Vulkan over RADV, jellyfish on radeonsi. The desktop running accelerated is M-D.4, which follows |

## 15. Sky1 display: state and what the board must answer

`drivers/gpu/arm/linlondp` (the Linlon-D6 display processor) is built and host tested against a simulated
device written from the same clean-room specification, so the tests show the driver agrees with the
specification and with itself, not that the silicon does. Built: register model, block discovery,
mode to timing registers (modes that overflow a field are refused, not truncated), one display's data
path with the two-phase stop, interrupt decode, and the card (one display controller per pipeline, one
plane per layer, linear buffers one to one, non-coherent dumb buffers). Not built: the kernel glue
(registration as an ACPI driver for `CIXH5010`, clocks, interrupt, memory mapping through the SMMU),
the firmware-adoption path, scalers, rotation, compressed buffers, colour management, write-back,
side-by-side composition, and every encoder (DP-TX, combo PHY, eDP panel, backlight).

From the board's ACPI dump (`tests/corpus/opi6p/freebsd/acpidump-dt.txt`): pipeline clocks are named
`pipeline@0` and `pipeline@1` in `CLKT`, the main clock `aclk` is pinned at 800 MHz
(`aclk_freq_fixed`), `enabled_by_gop` is 0, `_CCA` is 0 (not coherent), and power is an ACPI power
resource that the ACPI bus switches on before attach. The firmware leaves DPU 4 running 1920x1080
(DisplayPort 4), so adoption matters on this board.

Open questions for the board session (the specification leaves them open):

1. Whether a second config-valid write before the first latches is safe (03 §3.4); the card avoids it.
2. Whether the config-valid readback (1 until latched) holds on the D6 as the vendor notes say; the
   two-phase stop and the first enable poll it.
3. Where `BS_PROG_LINE` counts from, and whether the programmed-line interrupt falls after the latch
   (the card completes commits on it).
4. Whether the display takes the 5 DPU stream IDs with one translation (08 §8.2.1) and how a buffer's
   pages are mapped for it (the card asks the platform for a device address per buffer).
5. The driver name Mesa pairs with: `komeda` is the FreeBSD port's and the specification's; not yet
   checked against the Mesa in the 15.1 packages (the freedesktop host refuses automated fetches).
6. A buffer's pages must stay resident while mapped; the core has no pin yet.

### 15.1 DisplayPort transmitter (`drivers/gpu/cix/sky1-dp-tx`)

Built and host tested against a simulated core and sink (same caveat as above): register model, the
AUX channel (chunking, defer and timeout retries, I2C over AUX, EDID), sink capability parsing, rate,
lane and colour-depth selection, link training (clock recovery, equalisation with TPS2/3/4, rate
fallback, a clean end), the video stream registers, and bring-up and teardown of one SST link. The PHY
is a trait (`link::Phy`) for the combo-PHY (USB-C) and eDP-PHY drivers, which are not written.

Not built: the kernel glue (ACPI `CIXH502F`, clocks, reset, interrupt thread, HPD work), the `Phy`
implementations and Type-C lane muxing, the RCSU video adapter, `EncoderHw`/`ConnectorHw` over it,
firmware adoption, the eDP panel and backlight, multi-stream, audio, secondary data packets, panel
self refresh, variable refresh, HDCP, fast retraining, YCbCr output.

Questions for the board: whether the sync inversion (`Config::invert_sync`, specification 02 §2.6.1)
is right for a sink that honours the polarity bits; the DATA_CONTROL and TU_CONFIG field meanings;
whether the interrupt cause is clear on read; whether the PHY wants lane 0's drive for every lane; the
exact `CIXH502F` `_DSD`, `CLKT` and `RSTL` names (needs the DSDT; the corpus has them).

### 15.2 USB-C/DisplayPort combo PHY (`drivers/gpu/cix/sky1-usbdp-phy`)

Built and host tested (simulated registers and interface window): the initialisation tables for DP only,
USB plus DP in both orientations, and USB only; powering the shared core in the specified order with
orientation first and the clock retried; the controller-side interface (prepare, init, power-state
handshakes); the rate change (PLL1 bracket, per-rate values, lane selection by mode and orientation);
drive levels with the table's filler cells; and `sky1_dp_tx::link::Phy` over it.

Powering the core sleeps (clocks and resets go to firmware), so it has its own sleeping lock
(`sky1 phy power`, level 245). A link training's first rate change powers the core:
`link::Phy` passes the caller's context through (`Phy::Cx`, here the thread's `Sleepable`), so
`sky1-dp-tx` does not depend on the scheduler. The transfers to the sink that come before it work
with the core down. Powering the core just before them instead failed the first transfer of every
one of 21 enables on the Orange Pi 6 Plus.

The DisplayPort driver holds one sleeping lock (`sky1 dp channel`, level 242) over each use of the
sink: a commit bringing a link up or taking it down, the hot-plug thread and the first read of a
sink. The sideband (AUX) channel is one register set, so two users at once take each other's
replies. A connector query comes without a thread's token: it only tries the lock, and while another
holds it answers from the hot-plug line.

Not built: the USB 3 side's use of the same core (shared-user accounting), the Type-C controller that
supplies mode and orientation (`rts5453` exists for the PD side), the S5 orientation write and reset and
clock handles (a `Platform` trait stands for them), the eDP PHY of unit 2, and the firmware-handover byte.

Board questions: the 8.1 Gb/s `SS_CTRL3`/`SS_CTRL4` writes (taken as `0x0062` to control 3 and `0x0004`
to control 4; the vendor's text writes control 3 twice); whether PLL1's lock bit (`0xE001` bit 7) is
valid (recorded, not required); the PMA lane map encoding on a flipped cable in DP-only mode; whether
the orientation reaches the S5 bit after a hot plug under ACPI; whether lane 0's drive suits all lanes.
The board's boot display (DP 4) is PHY 3 in DP-only mode.

### 15.3 Kernel glue: state and what the firmware tables showed

Built: `linlondp::komeda`, the ACPI driver for `CIXH5010`, registered in the arm64 driver table. It pins
`aclk` from the firmware property, takes the pipeline clocks by their `CLKT` names, maps the registers
and interrupt, takes a DMA tag (non-coherent, 40 bits), discovers and initialises the blocks, and builds
the card. Scanout memory maps through the unit's translation domain, or as one contiguous run if the
stream bypasses translation (`Gem::frames`). A unit the firmware left scanning out is declined, so the
boot console stays (adoption is not built). The card is not registered until an output joins it. A
corpus test checks all five units' registers, clocks and resets against the board's firmware.

From the DSDT (`tests/corpus/opi6p/freebsd/acpidump-dt.txt`), for the next drivers:

- `CIXH502F` (DP 4): memory 0 `dp` `0x14224000`, 1 `dsc`, 2 `dp_phy` `0x1422FF00` (256 B), 3 `dp_rcsu`
  `0x14210000` (`0x304` B); clocks `vid_clk0`, `vid_clk1`, `apb_clk` (SCMI 57, 58, 63); reset
  `dp_reset` (index 28); `_DSD` `dp_phy` references `\_SB.UCP3.UDPP`, and graph ports 0 and 1 lead to
  `DPU4` `pipeline@0` and `pipeline@1`. The graph builder already makes `dp_phy` a required edge.
- `CIXH2033` (PHY 3): `_DSD` `id` 3, `default_conf` 2 (DP only), **`cix,usbphy_syscon` references
  `CRU0`** (the specification says ACPI has no syscon reference: it does), `phy-status` `"usb"`;
  clock `pclk` (119); resets `preset` (index 54) and `reset` (58); children `USBP` and `UDPP`.

Not built, in the order they are needed: a lease on the system controller's orientation register
(`sky1-syscon` has none yet); the PHY and DP-TX ACPI drivers and the hand-over of the PHY object between
them (a registry keyed by unit stands in until the M-G PHY provider is designed); the RCSU video
adapter; encoder and connector objects over the transmitter; the hot-plug interrupt thread; the
aggregate that registers the card when its output attaches; and adoption of the firmware's running
display, which the boot display (DP 4) needs before any of it can drive that connector.

### 15.4 The transmitter's driver and the chain to a card

Built (host tested; not run on hardware): `drivers/gpu/common/edid` (base block: detailed timings, name, size, depth;
malformed data is an error, not a panic); `drivers/gpu/cix/sky1-dp`, the ACPI driver for `CIXH502F`, with the
hot-plug interrupt thread, an encoder (link up, video clock, video adapter, stream on) and a connector
(detect, modes from the monitor or the standard fallback list, EDID), published by unit number; and the
display driver (`komeda`) now waits for the transmitter of its number, builds the card with that output
and registers it. A mode is offered to userland already adjusted for the core (back porch of 12 pixels
at least) and, as the vendor does, with its sync polarities inverted (`Config::invert_sync`), so the
display processor and the transmitter are given the same timing without a fix-up hook in the core.

Declined or waiting by design: a unit the firmware left running (display or link), so the boot display
(unit 4) keeps its console; unit 2 (eDP: its PHY and its panel `CIXH5040` have no driver; the driver
table's ledger test records the wait).

Not built, in order: adoption of the running display (what unit 4 needs); the hot-plug uevent to
compositors; retraining on a sink's attention pulse; the second pipeline's stream and YCbCr output;
bandwidth checks beyond the mode list's; the eDP PHY, panel and backlight; the Type-C controller feeding
the PHY's mode and orientation; then the board session, which answers the open questions in §15 to
§15.3 (two needing a sink: the sync inversion and the interrupt cause's clear-on-read).

### 15.5 Adoption of the firmware's display

Built (host tested against the simulators): a display unit or transmitter link that firmware left running
is taken over instead of declined.

- **Display processor.** A pipeline whose timing generator runs is marked running and not reset; its pixel
  clock is joined unchanged. The first mode set keeps the display (no stop, no clock change) if the mode
  asked for has exactly the timing the pipeline runs and a pixel clock within 1 % of firmware's; the
  layers it does not use are then hidden in the same latch. Any other mode takes it down by the ordinary
  two-phase stop and starts again. Later mode sets are ordinary.
- **Transmitter.** A running stream is adopted without a reset, PHY preparation or training; only the
  interrupt mask is written. The first encoder enable keeps the stream if the registers hold exactly what
  the mode would write (timing, polarities, colour depth), and otherwise resets the block and the PHY and
  trains afresh.
- **If nothing could be shown** (no layer's buffer could be mapped), the firmware's picture is left as it
  is rather than replaced by a blank one.

**The memory path.** Firmware's scanout streams bypass the SMMU (IORT reserved-memory nodes), so the unit
gets one translated context for all five of its streams, and the reserved range (`0x84800000`, 8 MiB) is
mapped to itself in that domain *before* any stream leaves bypass (docs/IOMMU.md §4.9): a display scanning
the firmware framebuffer keeps scanning, and buffers mapped for client use are scattered pages through the
domain, never on the reserved addresses. Built: `Domain::identity_map`; `Iommu::group_context`; the
SMMU's group context (one domain and ASID for many streams, released once); the broker's named-component
path; the reserved ranges a named component may remap (`SmmuNode::identity_for`). Tested on the host
against the SMMU model (two streams starting in bypass, five ending translated, the framebuffer reading as
itself on each, release) and on the corpus (each display unit gets the 8 MiB range, the other named
components none); the kernel's SMMU boot cases still pass. Not exercised by any test: the broker's
named-component branch itself (QEMU has no named component behind an SMMU); the board is its first run.

Also unconfirmed until the board: that the firmware's sync polarities and porches are the ones the offered
modes carry (a mismatch only costs a visible blank, by the fallback above), and that the pixel clock reads
back as the SCMI rate it was set to.

### 15.6 What the Orange Pi 6 Plus showed

Sway 1.12 runs stably on the display processor's card at 1920x1080, 60 Hz, on the HDMI output (unit 4) and
on a DisplayPort monitor at up to 3840x2160 (`Hbr2 x4`); the atomic test commit and the real commit both
succeed. The hardware facts the driver now follows, each learned on the board:

1. **Resets.** Firmware releases only the unit it uses for the boot display. The driver releases
   `rcsu_reset`, then `ip_reset`, before the first register access (sky1-soc 02 §2.2, §2.4); otherwise the
   interconnect's monitor reports a non-secure access error for each unit.
2. **`MAX_LINE_SIZE`.** Reading a block's own `MAX_LINE_SIZE` (offset 8 of the first block) is refused on
   this part. The walk uses the global line size for every block and never reads it.
3. **SMMU.** A bypassed stream is switched to a translated one with one 64-bit store of word 0 after the other
   words are written, with no invalid window (an invalid entry faults the display, `C_BAD_STE`).
4. **Shared register windows.** The USB-C PHY's control window (`UCRU`) lies inside the FCH reset controller's
   window, and the audio one (`ACRU`) is shared with three audio devices. Both are declared, as the S5 one is.
5. **One card.** The native driver retires the firmware framebuffer card (`drm::retire_firmware_cards`) once
   its connector sees a monitor, so only `card1` remains; the console keeps drawing on the framebuffer memory
   the display scans.
6. **Link shutdown.** The bring-up after a link shutdown re-initialises the host side with a reset first
   (sky1-dp-tx 02 §2.11.2); a flag set at shutdown makes the next enable do it. Without it a mode switch
   leaves the link dead.
7. **The channel's reply codes.** The sink answers an I2C-over-AUX read with the channel's own reply field
   DEFER (`AUX_REPLY_CODE` = 2) while the I2C field reads ACK. The native field applies first
   (sky1-dp-tx 01 §1.4.3), and a DEFER is retried (32 tries for an I2C request). Short I2C replies are continued.
8. **EDID.** A sink that NACKs the E-DDC segment pointer (address `0x30`) ends the read, and what was read
   stands (the base block carries the modes). A failed I2C-over-AUX transaction is closed with a bare address
   packet, as the standard's helpers do; a transaction left open stops the sink answering. A failed link
   bring-up (`Aux(Nack)` right after a shutdown) is retried after a pause, then once from a full re-initialisation.
9. **Buffer release.** A flip can take effect a frame after its event is sent, so a buffer is released once
   three newer commits have replaced it (`retire` in `drivers/gpu/arm/linlondp/src/card.rs`); earlier releases showed
   as `F_TRANSLATION` faults from the unit's stream. If the latch can be later than one frame, release should
   follow the interrupt that confirms the latch (not seen).
10. **Detach.** The transmitter's register windows are revocable (`Window` in `drivers/gpu/cix/sky1-dp/src/lib.rs`):
    the driver gives them back at stop whichever of encoder and display unit detaches first; later reads give
    0 and writes do nothing.
11. **Mode list.** `drivers/gpu/common/edid` reads CTA-861 extension blocks (`drivers/gpu/common/edid/src/cta.rs`): the video data block's
    standard video codes, looked up in a table of the progressive 480p to 2160p timings (each entry carries the
    rate it is meant to give and a test checks it to 0.1 %), and the detailed timings after the data blocks.
    A size at a rate already given is not added twice; only the base block's first timing is preferred; a
    malformed extension gives no modes. The 4K monitor's connector offers 15 modes (2160p at 60, 50, 30, 25, 24
    Hz; 1080p at 120, 60, 50, 30, 24 Hz; 720p60/50; 576p, 480p, 640x480).
12. **A lit unit keeps its clock.** `aclk` also runs the unit's translation (TBU) in front of the SMMU. Gated
    while the unit scans out, it never answers an invalidation, and every `CMD_SYNC` on `smmu1` times out, for
    the other units too, until the clock runs again. The driver did this at each boot: it switched the clock on,
    found the transmitter not attached yet, and backed out. In 1 of 12 boots another unit made its context just
    then (`smmu1: Failed to sync`, `komeda1` not attached). Since 2026-12-24 it asks for the transmitter before
    it touches the hardware, and an attach that fails later leaves the clock on unless the unit is dark. Measured:
    the queue stood still for 54 s before the fix; after it, 13 million mappings made and removed (two syncs
    each) had none late, while two dark units had their clock switched 43,752 times and their reset 29,924 times.

Verified on hardware: EDID read on three monitors; the first mode firmware never ran (1680x1050, an older
Acer) is stable; the 4K monitor steps through 2160p60 (`Hbr2 x4`), 1080p60 (`Rbr x4`), 1080p120 (`Hbr x4`),
720p60 (`Rbr x2`) and back with every link bring-up taking and no `F_TRANSLATION` faults; a Sway restart takes
the link down and up again cleanly.

Open: the sync polarities (a monitor that locks regardless of polarity shows the same picture); DisplayID
extensions, YCbCr 4:2:0-only modes, interlaced modes and the audio blocks are not read; the connector's
readout does not say the link rate and lanes.

## 16. Radeon on the X870E (Raphael, then Navi 22)

Specification: `~/Projects/OS/chinese-wall/specs/amd-rdna2` (sections 01 to 12; every source MIT).
Code: `drivers/gpu/amd/amdgpu` (MIT, with AMD's notices), `drivers/gpu/amd/drmn` (the module `amdgpu`; "drmn" is the AbyssBSD kernel's
display and render driver name), `drivers/gpu/amd/kms` (the display card), `vgapci`.

Status: the Radeon 610M (Raphael, 1002:164e) drives the display, takes modes from the monitor's EDID, runs
Mesa's `radeonsi` on a render node, and runs Sway with hardware rendering. The Navi 22 (Z690-A) is not started.

### 16.1 Hardware facts

- **Attach.** `vgapci` maps the register window (BAR5, `Bar5` in the code), the doorbell aperture (BAR2) and the
  video memory window (BAR0), and adds `drmn`, which reads VRAM size (512 MiB) and the security processor's
  ready bit and declines a device that answers all ones. Nothing is written at attach.
- **IP blocks** (the discovery table in the last 64 KiB of video memory, read through the index registers):
  GC 10.3.6, SDMA 5.2.6, DMU (display) 3.1.5, PSP/SMU 13.0.5, interrupt handler 5.2.1, host data path 5.2.0,
  bus interface 7.3.0; 30 blocks, identical to Fedora's.
- **Video memory is carved from system memory.** `DCN_VM_FB_OFFSET` is `0x1840`, so video memory is system
  physical `0x1840000000` (ACPI-reserved), GPU address `0xF400000000`. BAR0 is a write-combining window onto the
  first 256 MiB of it. The loader's GOP framebuffer is the first 8,294,400 bytes of it, which is the test for
  "this GOP picture is this device's": compare the loader's base with BAR0's.
- **What firmware owns at handover:** video memory from 0 to the end of the GOP surface (9 MiB used) and the
  top 2 MiB (`0x1fe00000` on; the discovery table and the platform display firmware's windows). Everything
  else is the driver's.
- **The firmware's display:** pipe 0 only (plane, blend, output processor, timing generator and encoder 0),
  1920x1080 in a 2200x1125 total, linear 32-bit ARGB, pitch 7,680 bytes, no compression, at the first byte of
  video memory; the plane's system aperture covers all of video memory, so a surface anywhere in it scans out
  with no page tables. The encoder is in DVI mode. The display microcontroller (DMCUB) runs the platform's
  firmware (`SCRATCH0` `0x42`).
- **Page tables are off at handover.** Both hubs' contexts read `ENABLE_CONTEXT` clear; the display, the
  security processor and the interrupt handler use the system aperture alone. The capture is
  `tests/corpus/x870e/abyssbsd/raphael-drmn1-memory.txt`.

**Video memory layout** (BAR0 offsets; the host test `layout` in `gcring.rs` checks that nothing overlaps):

| At | What |
|---|---|
| 0 | the firmware's surface (the console's) |
| 9 MiB to 128 MiB | scan-out surfaces (the card's two), mode-set scratch |
| 128 MiB | interrupt handler ring (64 KiB) and its write-back slot |
| 144 MiB | GART table (2 MiB, physical `0x1849000000`) |
| 160 / 161 MiB | the security processor's ring, command and fence buffers / its staging buffer |
| 161 to 165 MiB | display firmware image and windows (the staging buffer's space, used one after the other) |
| 170 MiB | graphics ring, report words, clear-state buffer |
| 171 MiB | kernel interface queue |
| 172, 173 MiB | test page tables |
| 174 MiB | DMA ring |
| 175 MiB | eight compute rings (128 KiB each) |
| 176 MiB | page-table pools |
| 192 MiB | per-file fence-packet pages (1 MiB a file) |
| 200 MiB | metrics table (`smu_metrics`) |
| `0x1e000000` | the security processor's trusted memory zone (10 MiB) |
| `0x1fe00000` | firmware's (top 2 MiB) |

### 16.2 Display scan-out and the KMS card

- **Adoption.** The card (`drivers/gpu/amd/kms`, over `drivers/gpu/amd/amdgpu/src/rdna2/flip.rs`) registers only if the firmware's
  display is running (timing generator on, surface at the start of video memory) and the console's framebuffer
  is the start of this device's BAR0; with another GPU as the boot display it does nothing. `hw.drmn.kms` is on
  unless set to 0. The device registers as `dri/card1` and retires the firmware framebuffer card.
- **CPU path.** BAR0, granted through `AttachCx::mmio_bytes_console`: a prefetchable resource the console's
  framebuffer lies wholly inside, with no other sensitive range overlapping, mapped write-combining. Writes
  need the host-data-path flush before the display reads them.
- **A flip** writes the surface address (high half, then the low half that latches it,
  `HUBPREQ0_DCSURF_PRIMARY_SURFACE_ADDRESS_HIGH` `0xeb2c` and `_ADDRESS` `0xeb28`) with the flip-type bit, and
  polls the flip-pending bit; it takes 3 to 10 ms and never blanks the panel. A commit **copies** the client's
  pixels (forced opaque) into the back one of two video-memory surfaces and flips to it, **unless the buffer
  is laid out as the mode reads it** (the plane at the corner, pitch the mode's width, offset 0): then it is
  shown in place (§16.14). A plane smaller than the screen is refused.
- **Frames complete on a thread.** `Kms::vblank` takes the thread's `Sleepable`: sending a
  flip-complete event locks the kqueues watching the file, which an interrupt filter may not. A
  driver with a frame interrupt calls it from the interrupt thread, as FreeBSD's LinuxKPI runs
  these handlers (`lkpi_request_irq`). The Linlon driver has a thread handler alone; the AMD filter
  drains the interrupt ring, counts frame starts and leaves their completion to the thread.
- **Vertical blanking** comes from the display's frame-start interrupt (§16.3); the core's timer is the fallback
  while the interrupts are off. Measured 59.998 Hz against the mode's 60.000 Hz.
- **The console comes back.** Turning the controller off, or the last client on the card's own node closing
  (`DrmDriver::last_close`; render-node files do not count), scans the console's surface again. `stop` does so
  for every detach reason except `Shutdown` and `Reset`, across which the last frame stays.
- **The panic path.** `DrmDriver::panic_restore` (default: nothing) runs for every registered card from
  `drm::panic_restore()`, which the panic handler and fatal-trap report call after the other processors are
  stopped and before anything is printed. The Radeon's takes no lock and waits for nothing: two register writes
  pointing the display at the firmware's surface. Host and QEMU tests cover it; on the board
  `dev.drmn.1.panic_restore` showed the console after a client held the screen.
- **Modes and the monitor.** The connector reads the monitor's EDID over the DDC engine at attach
  (`Amd::read_sink`, `sink.rs`) and offers those modes of its table of seven CTA-861 modes (codes 16, 31, 4, 19,
  3, 18, 1: 1080p60/50, 720p60/50, 480p, 576p, 640x480) that the EDID lists, the native one preferred when the
  card can set it, else 1080p60; no usable EDID gives the whole table. The matching includes the pixel clock
  (1080p25 has the totals of 1080p50). `dev.drmn.<unit>.sink` shows the result. The plane takes a size equal to one of the
  modes' at the corner and copies exactly that size into the surface, at the mode's width; a mode-set
  commit calls `Display::set_mode` and turning the controller off sets the firmware's mode again.
- **Hot-plug** (`drivers/gpu/amd/drmn/src/amd/rdna2/hotplug.rs`, `drivers/gpu/amd/amdgpu/src/rdna2/hpd.rs`; 08 section 4.3). A kernel thread
  (`amd-hpd`) reads the line's sense (`HPD0_DC_HPD_INT_STATUS` `0x14f50` bit 1; `0x12` with the Dell connected)
  every 250 ms and needs four agreeing reads (one second) to call a change. **Unplugged:** the EDID is
  forgotten and `Connector::detect` says disconnected (`Display::connected`). **Plugged in:** the EDID is read
  again, so the offered modes follow the new monitor (the connector and the controller's check ask the display
  for the current list each time), and **the link is trained again**: `Amd::relink_now` runs the way off and on of
  a clock change (transmitter off, pixel clock, stream setup, front end reconnected, transmitter on) at the
  mode running (`current_vic`), loading the display firmware first if it is not up. Without that, a replugged
  monitor shows the right text through green noise, as photographed on the X870E. A line that reads
  disconnected when the watcher starts (not wired) is left alone and the connector stays connected. User space
  is told with the notification drm-kmod sends (`drm_sysfs_connector_hotplug_event` in `AbyssBSD/kmod/drm`):
  `!system=DRM subsystem=CONNECTOR type=HOTPLUG cdev=dri/card<N> connector=<connector id>`, sent after the link
  is trained again. libudev-devd turns it into a "change" event, which wlroots takes as a hot-plug (FreeBSD's
  linuxkpi makes `kobject_uevent_env` do nothing, so this is the only path). The line's interrupt (IH client 4, source 9, the line in
  the entry's first data word; `INT_CONTROL` at `0x14f54`, enable bit 16, acknowledge bit 0, polarity bit 8)
  wakes the watcher at once: the handler acknowledges and flips the polarity to the opposite of the filtered
  sense (`INT_STATUS` bit 4), the interrupt being level-type, and re-arms after a chip reset (`Irq::restart`).
  The watcher also looks every second, so a lost interrupt costs a second; a changed sense must hold for half a
  second. The other four lines are read once a second and a change is logged (no other connector is wired on
  the boards we have).
  Verified on the X870E: unplug and replug of the HDMI cable (disconnect and connect logged, EDID read, link
  retrained, the console normal afterwards), and with Sway 1.12 (gles2, render node) running: wlroots logs both
  "udev event for card1 (change)" and its hot-plug scans, turns the output off on unplug, sets a mode on replug,
  and Sway's picture comes back normal.
- **Verified:** `tests/graphics/kmsflip.c` (raw ioctls) sets each mode and flips between two patterns; Sway 1.12
  with the pixman renderer, `foot` and glmark2 run on it (`tests/graphics/accept-x86_64-amd-display.png`); a
  ten-minute Sway soak ran 42,048 frames with no overflow.

### 16.3 Interrupts, translation hubs, doorbells

- **Interrupts.** `vgapci` enables one MSI message (`hw.vgapci.msi`, on by default) and
  calls the sink the GPU driver registers (`vgapci::InterruptSink`). The interrupt handler's ring (64 KiB,
  2,048 entries, write-back slot after it) is in video memory at BAR0 offset 128 MiB, addressed by its GPU
  address and not snooped; this works with both hubs' contexts off. `drivers/gpu/amd/amdgpu/src/rdna2/ih.rs` has the bring-up,
  the entry decoder and the drain (host tested: wraps, overflow restarts at the oldest entry, hostile pointers
  handle nothing). Entries: client 4 source `0x3c` is the display's frame start (`OTG0_OTG_GLOBAL_SYNC_STATUS`
  bit 0 enables, bit 4 clears); client `0x14` source 181 is the graphics fence; client 8 source 224 is the DMA
  trap. `dev.drmn.<unit>.irq` counts them. The read pointer is published through its doorbell (BAR2 byte
  `0xbc0`, `IH_DOORBELL_RPTR`).
- **Translation hubs** (`drivers/gpu/amd/amdgpu/src/rdna2/gmc.rs`; 05 section 5.1 order): both hubs get the GART's flat table,
  AGP off, a dummy page, the L1 buffer and a read-modify-write of the L2 so the firmware's ECO bits survive,
  context 0 on (`0x007ffe01`, L2 `0x00080e01`, L1 `0x00001d59`), the fifteen user contexts and the invalidation
  engines. The graphics hub (GFXHUB) is set up before the memory hub (MMHUB), which the display shares, and
  each step is checked by the frame counter still counting. The GART table is 2 MiB (1 GiB of GPU address
  space), every entry invalid, plus one dummy system page from a 44-bit DMA tag. Invalidation goes through
  engine 17 with the memory hub's semaphore taken around it.
- **Doorbells** (`drivers/gpu/amd/amdgpu/src/rdna2/doorbell.rs`): `RCC_DOORBELL_APER_EN`, the interrupt handler's range (dword
  `0x2f0`, two dwords) and the DMA engine's (RSMU range `0x500ef0`) programmed behind the NBIF index/data pair
  (`RSMU_INDEX` `0x50`, `RSMU_DATA` `0x54`, the index put back as found).
- **Differences from Linux's settings** that are left as the firmware set them: L1 TLB control `0x501`, fault
  control 2 (`0x20000`, `0xa0000`) and the AGP window registers.

### 16.4 The security processor and the engines' firmware

- **PSP** (`drivers/gpu/amd/amdgpu/src/rdna2/psp.rs`, `drivers/gpu/amd/drmn/src/amd/rdna2/psp.rs`): the secure OS is already running at handover
  (`C2PMSG_81` nonzero; version register `0x420016`). The driver creates the ring (MP0 `C2PMSG_64`, `_67`
  write pointer, `_69` to `_71` address and size; 64-byte frames), loads the table of contents
  (`psp_13_0_5_toc.bin` from offset `0x100`, 1,536 bytes, command `0x20`) and sets up the trusted memory zone
  (`0x05`, flags 2): `0xa00000` bytes at `0xf41e000000` (physical `0x185e000000`). Every buffer is in video
  memory. Firmware images are read by `kernel/src/firmware_files.rs` on a kernel thread, because a sysctl
  writer cannot sleep. Since 2026-12-21 they are found as FreeBSD finds them: for each name LinuxKPI's
  `request_firmware` tries (`amdgpu/psp_13_0_5_toc.bin`, ..., `amdgpu_psp_13_0_5_toc_bin`), the module
  `<name>.ko` on the module path, the image read from its `_binary_<name>_start` to `_end`
  (`sys/tools/fw_stub.awk`), then the file `/boot/firmware/<name>`. The modules are FreeBSD's
  `gpu-firmware-amd-kmod-*` packages, which the medium carries and the installer adds as `fwget(8)` names
  them (owner's decision, 2026-12-21). `/lib/firmware/<name>`, where the images were first placed by hand
  (decompressed from linux-firmware 20261019, checked against 02 section 11), is still read last. **Teardown** (03 section 9) destroys the zone (command `0x07`) then the ring
  (`DESTROY_RINGS` `0x00030000`); a chip reset needs it because the security processor survives a mode-2 reset.
- **Engines' firmware** (`drivers/gpu/amd/amdgpu/src/rdna2/gcfw.rs`, `drivers/gpu/amd/drmn/src/amd/rdna2/gcload.rs`): the vendor containers give
  twelve images in the security processor's order (SDMA0, CE, PFP, ME, MEC1, MEC2, the restore lists CNTL, GPM,
  SRM, IRAM, DRAM, RLC_G), each loaded through the staging buffer, then the start-autoload command. Size
  vectors (SDMA 33,792; CE 263,040; PFP and ME 263,168; MEC 267,440; RLC_G 25,088) are checked on the vendor's
  files (`AMDGPU_FIRMWARE_DIR`). The autoload finishes with `RLC_RLCS_BOOTLOAD_STATUS` `0xc0000001` and
  `CP_STAT` 0; the command processors stay halted until released. At handover the graphics engines are not
  started (`RLC_GPM_STAT` `0x00f40016`, `RLC_CNTL` 0, all processors halted).
- **Power firmware (SMU)** (`drivers/gpu/amd/amdgpu/src/rdna2/smu.rs`): mailbox through `PCIE_INDEX2`/`DATA2` (BAR5 `0x38`/`0x3c`),
  byte addresses flags `0x3b10024` (bit 0: running), message `0x3b10508`, response `0x3b10984`, argument
  `0x3b10988`; messages used: 2 version, 25 driver interface (5), 10 graphics device reset, 15 graphics clock,
  16 enabled features, 11/12/13 driver table address and transfer (the metrics table, id 7). No message is
  needed for graphics to run at the firmware's clocks (600 MHz idle, 2200 MHz loaded); GFXOFF is never allowed.

### 16.5 The display firmware, HDMI and mode setting

**The firmware's mode is read, not assumed** (2026-12-21). After its boot menu (F12) the X870E's firmware keeps the
monitor at 1080p60 and scales a 1024x768 picture up to it: the generator's timing is that of a native 1080p boot, and
of the captured display registers only the viewport and the pitch differ (`DSCL_MODE` is 1; the ratio registers read
1.0). A mode set therefore writes the viewport, makes the pitch the mode's width and, if the pipe was scaling, turns
the scaler's own ratios off and bypasses it (`amdgpu::rdna2::modeset::scaled`). The card's two surfaces hold its
biggest mode. "The firmware's mode" (turning the controller off, `mode` 0) puts back what was found, the scaler too.
Seen on the X870E after F12: the installer at 1080p, scanned out in place. A commit flips to the new picture before
it sets the mode, so for a moment the new picture is read at the old width: a brief garbled frame, not yet hidden.

- **Display microcontroller** (`drivers/gpu/amd/amdgpu/src/rdna2/dmcub.rs`, `drivers/gpu/amd/drmn/src/amd/rdna2/dmcub.rs`; 08 section 3.2): the
  platform's firmware is asked to stop, the unit is held in reset, the security processor loads the driver's image
  (type 51, 239,392 bytes), windows 2 to 6 (region 5), mailboxes and boot options are programmed, the unit
  released; `DMCUB_SCRATCH0` goes `0x42` to `0x43` (display firmware, mailbox ready). The picture never blanks
  through it. The security processor writes windows 0 and 1 itself at the platform layout's `0x0n00_0000` bases
  (not the `0x6000_0000` ones 08 section 3.2 lists). Commands go through inbox 1 (64-byte slots, the read
  pointer waited for); version `0x5003700`.
- **HDMI** (`drivers/gpu/amd/amdgpu/src/rdna2/hdmi.rs`): the audio encoder setup, endpoint configuration bracketed by the clock
  gating disable, the audio clock, the encoder's HDMI mode, the AVI info frame (`hdmi::avi_for`, checksums
  checked against the specification), packet controls, enable and unmute. The endpoint is written from the
  EDID's short audio descriptors, speaker allocation and basic-audio flag. **Sound works on the X870E** (a
  1 kHz tone through the Dell ST2421L's audio-out, heard clean; the monitor has no speakers of its own, its
  audio-out is a line-out): `drivers/sound/hda/driver` runs an output stream on the Radeon's controller (`hdac1`, 1002:1640)
  into its codec (`hdacc1`, ATI `0xaa01`; `hdaa1`: pins 3, 5, 7, 9 and 11, all digital outputs, each
  converter behind one pin; pin 3 and converter 2 are endpoint 0 and DIG0) as `dev.hdaa.1.tone` (§16.11). The
  order that works after a boot: `hdmi_audio`, `edid`, `hdmi` (display side), then the tone. Until `hdmi`, the pin
  senses no display; after it, pin 3 reads presence and a valid ELD. **Measured, closing two open questions of
  the specification:** the audio infoframe the codec writes through the pin's data island packet verbs lands in
  `AFMT_AUDIO_INFO0` (`0x170`: checksum `0x70`, channel count minus one in bit 8), so the display driver does
  not write it; and with the stream running `AFMT_STATUS` reads `0x40000010` (bit 4, audio enabled),
  `AFMT_AUDIO_PACKET_CONTROL` bit 0 (sample send) set, `HDMI_INFOFRAME_CONTROL0` bit 4 set and
  `AFMT_INFOFRAME_CONTROL0` 0. Which of the three clock-regeneration pairs the hardware picks for a 48 kHz
  stream is still not established (all three are programmed; 48 kHz works). **Audio follows the pixel
  clock:** a mode set redoes the audio clock module (the pixel clock in 100 Hz units) and the three clock
  regeneration pairs (`hdmi::acr_values`: the HDMI table's N and CTS for 25.175, 25.2, 27, 27.027, 74.25 and
  148.5 MHz, the formula N 4096/6272/6144 with CTS = clock x N / (128 x rate) for any other) when the audio
  side is set up; tones were heard clean at 1080p60, 720p60 and 640x480 on the X870E.
- **EDID over DDC** (`drivers/gpu/amd/amdgpu/src/rdna2/ddc.rs`): the display core's hardware I2C engine (08 section 4.7):
  arbitration, pin hand-over (all restored on every path), up to four transactions per run (segment pointer,
  offset write, read). `MICROSECOND_TIME_BASE_DIV` reads `0x00120218` rather than the `0x00120264` the
  specification's prescale of 500 expects; the driver tries 500, then the platform's value, and 500 works. The
  real EDID of the X870E's Dell ST2421L (`tests/corpus/x870e/abyssbsd/edid-hdmi-a-1.txt`) is the test vector in
  `drivers/gpu/common/edid`. The clock actually produced, the engine with the display firmware running, and SCDC are not measured.
- **Mode setting** (`drivers/gpu/amd/amdgpu/src/rdna2/timing.rs`, `modeset.rs`; sequence in `Amd::set_mode`): the timing
  generator's eight registers from 08 section 2.2 (they reproduce the GOP's 1080p60 exactly); `preflight`
  (live registers must be as 08 section 3.7 says), `plan`/`plan_retimed`, `stop`, `apply`, `start`;
  `snapshot`/`plan_restore` put the firmware's own values back exactly. With no pixel-clock change (1080p50,
  576p) only timing registers and the request fields change. With a clock change the sequence is the reference's:
  packets stopped, plane blanked, generator stopped, transmitter off (firmware command; over HDMI the generator counts with
  the transmitter's clock, so it stops first, as in AMD's driver), new pixel clock
  (`dmcub::set_pixel_clock`, header `0x10000280`, window 3 holding the video BIOS copy), timing and request
  registers, generator started with the plane still blanked, encoder in HDMI mode, encoder stream setup, stream
  controls, AVI frame, packet controls, transmitter on, **the encoder's front end reconnected after the
  transmitter-on command**, unblank. Findings the specification lacked: both transmitter commands clear the
  encoder's front-end connection (`DIG_FE_CNTL` to 0 and `DIG_BE_CNTL` bit 8), without the reconnect the monitor
  shows no signal while every other register looks right, and a `DIG_FE_CNTL` write reads back 0 until the
  generator runs. A pixel-clock change without the transmitter pair loses the signal and only a reboot (the
  platform firmware retrains the link) recovers it.
- **Verified on the X870E** (Dell ST2421L, user-observed): 1080p60, 1080p50 (50.332 Hz), 720p60 and 720p50
  (74.25 MHz), 480p (27 MHz), 576p50, 640x480 (25.175 MHz), each stable, each returning to 1080p60. Not done:
  modes above 148.5 MHz (§16.14) or interlaced (§16.14); a different active size beyond the plane's top-left crop; in-driver
  recovery of a lost signal; hot-plug.
- **A process rule from this work:** a display-changing command runs only after the user has agreed to it, one
  command at a time; never bundle one with its harmless pre-check.

### 16.6 The graphics, DMA and compute engines

- **Graphics block** (`drivers/gpu/amd/amdgpu/src/rdna2/gc.rs`, `pm4.rs`, `mqd.rs`, `kiq.rs`; 06): golden settings of GC 10.3.6
  (22 entries), per-VMID shader memory configuration, the clear-state buffer (949 dwords), the command processors
  released (a released processor is busy running its firmware; `CP_STAT` is not waited to idle). **The graphics
  ring runs only through the kernel interface queue (KIQ):** the KIQ is programmed directly on MEC2 pipe 1, then
  `SET_RESOURCES` and `MAP_QUEUES` map the graphics queue with its queue descriptor; with only the ring registers
  programmed the firmware reads a zero descriptor address and faults at address 0. Doorbell writes are 64-bit.
  The ring's write pointer is a **count that never wraps** (doorbell and poll word get the 64-bit count; the ring
  offset is the count modulo the size); a wrapped pointer stalls the ring at its first wrap.
- **User address spaces** (`drivers/gpu/amd/amdgpu/src/rdna2/vm.rs`: four-level tables in video memory): the ring switches a VMID's
  page table and flushes through packets (`gmc::ring_vm_flush`: root written low then high, request, wait on
  the acknowledgement, `PFP_SYNC_ME`). A page an indirect buffer is fetched from must be mapped **executable**
  (a fault leaves the fetcher stuck until reboot). Addresses with the top bit set stay sign-extended in packets
  and are masked for the page tables.
- **The job** is the reference's frame (06 section 10.4): pipeline sync, address-space flush, state loads
  (`CONTEXT_CONTROL`), frame control, indirect buffers, fences (`RELEASE_MEM` with the interrupt select),
  `SWITCH_BUFFER`, padded to 256 dwords. A client's own fence word is written by a small indirect buffer run in
  the job's address space (a ring-level write runs in VMID 0 and faults); kernel-reserved address space is the
  top 4 MiB, and the fence packets live at its top 1 MiB.
- **DMA engine 0** (`drivers/gpu/amd/amdgpu/src/rdna2/sdma.rs`, 07): reset pulse, ring registers (64-bit byte-offset pointers),
  doorbell range, translation settings, a self-test at start. Its job: previous fence, address-space switch (two
  register writes and an invalidation poll on engine 13), buffers each ending on an 8-dword boundary, fence and
  trap.
- **Compute:** eight kernel queues on the first micro engine (pipe `n mod 4`, queue `n div 4`, doorbell dword
  `6 + 2n`) mapped in one KIQ submission (`SET_RESOURCES` mask `0x03030303`); each answers a test write at start.
  The interface offers four slots (09 section 3.2); slot `s` is queue `s`, so a context's fence values keep the
  order of one ring. Queues 4 to 7, each the second on a pipe, are mapped but given to no client: a job on
  queue 4 did not finish while queue 0 was busy too (its ring read to the end, its fence never written), so two
  GPU clients hung each other and under Sway the GPU stopped taking work. The cause is not known.
  A compute job's handle carries its queue in the high half. The job is the graphics frame without the
  parser-only items, with the address-space switch on the ring's own invalidation engine (`4 + n`).
- **Fence interrupts:** `CP_INT_CNTL_RING0` time-stamp enable (bit 26) is set when the ring starts; the handler
  wakes a wait queue; `WAIT_CS`, `GEM_WAIT_IDLE` and the syncobj wait sleep on it with a 50 ms (render) or 20 ms
  (syncobj) timeout as fallback, so a lost interrupt costs latency, not a hang.

### 16.7 The render node and Mesa

The card has a render node (`dri/renderD<128+N>`, device `drm/<128+N>`; `drivers/gpu/amd/drmn/src/amd/rdna2/render.rs`) that takes
rendering requests only: amdgpu interface 3.64 with `INFO`, `GEM_CREATE/MMAP/VA/OP/METADATA/WAIT_IDLE`, contexts,
buffer lists, `CS` (IB, fence and syncobj-out chunks), `WAIT_CS`, and synchronisation objects in `sys/drm`
(create, destroy, wait, reset, signal, the timeline requests, descriptors, `SYNCOBJ_EVENTFD`, and sync file export and import: §16.12 and §16.13). Mesa's `radeonsi` (ACO) initialises
through it and `glmark2-es2-gbm --off-screen` completes the whole suite on the Radeon 610M (score about 11,900
at the first run, terrain about 430 FPS); Sway's `gles2` renderer and its clients (jellyfish about 7,400 FPS)
draw on it, with the compositor importing every client's shared buffer
(`tests/graphics/accept-x86_64-amd-radeonsi-sway.png`; `tests/graphics/run-sway-gles.sh`).

Details a client depends on: libdrm on FreeBSD finds the device by `devname` (nodes `drm/<minor>` with
`dri/card<N>` and `dri/renderD<M>` as links, plus `hw.dri.<N>.busid` `pci:0000:7a:00.0` and `.modesetting`);
the context answer's id is its first dword; context query is operation 4; sharing is by PRIME (see §16.8).
Mesa does not use the compute and DMA rings by default; the interface offers them to what asks
(`tests/graphics/amdrender.c` runs a command buffer on graphics, DMA write and copy, and compute rings 0 and 3).

### 16.8 Reset, preemption and buffer sharing

- **Ring reset** (10 sections 1 and 4). A job with no progress for two seconds (noticed by whoever waits for
  it, or by a submission that finds its ring full) gets its ring reset and its jobs completed by writing the
  ring's fence word. Graphics: `CP_VMID_RESET` (descriptor inactive, request done, new descriptor, remap, the
  ring's start sequence). Compute: `UNMAP_QUEUES` with the reset action (queue seen inactive, remap). DMA: the
  engine's own reset (ring stopped, translation cache off, soft reset pulse, restart; the freeze step is left
  out because its registers are not in the specification). The context that made the last job reads as
  guilty; every context reads that a reset happened (`QUERY2` flags bit 0 and bit 2, hangs 1).
  `tests/graphics/amdhang.c` hangs each engine and checks the wait returns after 2.0 s, the state says so, and
  the engine runs a job afterwards.
- **Full chip reset** (`chip_reset`, `drivers/gpu/amd/drmn/src/amd/rdna2/reset.rs`; 10 sections 3, 5 and 8): the flag is
  `BIOS_SCRATCH_3` (BAR5 byte `0x13c`) bit 29; the security processor's zone and ring are destroyed; PCI
  configuration is saved (`PciChild::save_state`) and bus mastering cleared; SMU message 10 with argument 2
  (mode 2) is sent; configuration is restored; `RCC_CONFIG_MEMSIZE` (dword `0xde3`) is polled; the **AtomBIOS
  ASIC-init table** is run by the interpreter (`drivers/gpu/amd/amdgpu/src/atom.rs`; the video BIOS image comes from the
  ACPI VFCT table, `drivers/gpu/amd/amdgpu/src/vbios.rs`, `Manager::acpi_table`; command table 0 with the boot engine and
  memory clocks from firmware-info data table 4, done when scratch 7 bit 9 is set); then interrupts, hubs,
  security processor, firmware, graphics, compute, DMA and the render fences are re-established (display
  last). The display keeps scanning out through it. The vendor video BIOS is never committed
  (`tests/corpus/x870e/vbios.bin` is git-ignored).
  Verified: six runs on the X870E, `amdrender` and glmark2 pass afterwards. **Open: the graphics runs at
  half speed after a reset** (terrain 202 FPS against 430). The processor is unaffected (`cpuspin.c`); the
  firmware reports the same clocks (2200 MHz graphics, 3300 MHz memory) and 100 % activity, but graphics power
  is 6.5 W against 64 W. It is not the video BIOS initialisation (`chip_reset_no_init` is the same), not GFXOFF
  (`smu_gfxoff_disallow`), and the graphics register dump matches a clean boot. Suspect a configuration the
  firmware sets only at power-on (shader array or work-group-processor enables).
- **Preemption.** The DMA engine's works (`sdma_preempt`). `UNMAP_QUEUES` is built for all four actions, but
  the firmware did not write the fence of "preempt without unmapping" on an idle compute queue with a video
  memory fence; the specification (10 section 4.3) says the reference uses that action only on the graphics ring,
  with preemptible buffers and a GART-mapped fence. Compute and graphics preemption are unverified and nothing
  preempts a job.
- **Buffer sharing.** A buffer made on the render node is exported as a descriptor and imported in a second
  file (same pages, writes cross both ways, a second import gives the same handle, the GPU writes through the
  importer's address space, the card's own node makes a framebuffer of it, the buffer outlives the exporter's
  handle): `tests/graphics/amdprime.c`.
- **User-mode queues** need a firmware scheduler this hardware does not have (09 section 1: user-queue mask 0);
  their requests (`0x16` to `0x18`) are refused as not supported.

### 16.9 Debug triggers

One-shot sysctls in `drivers/gpu/amd/drmn/src/amd/rdna2/debug.rs` (`dev.drmn.<unit>.<name>`, written with 1; all left out by
`hw.drmn.debug=0`, on by default): reads (`discover`, `display`, `memory`, `vram`, `gc_probe`, `smu_probe`, `smu_metrics`, `fence_words`, `afmt_probe`, `ddc_probe`,
`mode_probe`, `vbios_dump`; and `sink` and `irq`, which are always present); bring-up pieces (`psp`, `gmc`,
`gmc_mm`, `interrupts`, `doorbells`, `dmcub`, `gc_fw`, `gc_ring`, `gc_vm`, `asic_init`); display (`flip`,
`mode=<code>`, `hdmi`, `hdmi_off`, `hdmi_audio`, `edid`, `link_reconnect`, `refresh`, `panic_restore`); and tests
that disturb the engines (`gc_hang`, `gc_fault`, `gc_preempt`, `sdma_preempt`, `chip_reset`,
`chip_reset_no_init`, `smu_gfxoff_allow`, `smu_gfxoff_disallow`). Anything that can hang the machine is run only after the user agrees; a hang is cleared by a
reboot (always set `BootNext` first so the board does not boot Fedora).

### 16.10 Not built

- Interlaced modes and pixel clocks above 148.5 MHz (§16.14); a clock action for deadline hints.
- Hot-plug events for connectors other than HDMI-A-1 (no other is wired on the X870E; their lines' senses are
  logged).
- Compute and graphics preemption verification; the wave-kill soft recovery; the DMA reset's freeze step.
- Scan-out in place for buffers that are not exactly the firmware's surface (other sizes, pitches, modes
  other than 1080p60); they are copied.
- Sound over HDMI through the sound engine (`/dev/dsp`, docs/AUDIO.md); the Navi 22 (Z690-A) bring-up; the half-speed-after-reset cause (§16.8).
- The compute rings' dependency wait through system memory, and buffers made whole at creation so a mapping does
  not fault page by page (both §16.15); the pool of video memory is 32 MiB.

### 16.11 HDMI audio: the stream half

`drivers/sound/hda/driver` plays through any HD Audio codec: `drivers/sound/hda/hw/src/stream.rs` has the stream descriptor registers, the
buffer descriptor list entry, the stream format word (`format(48_000, 16, 2)` is `0x0011`), the verbs that point a
converter at a stream (format, stream and channel, digital converter enable) and set a pin (output enable,
connection select, amplifiers, EAPD, the HDMI channel slots and the data island packet writes for the audio
infoframe), the infoframe's bytes and the tone. `drivers/sound/hda/driver/src/controller.rs` runs output stream 0 (descriptor
index = the input streams + 0, stream number 1) over a two-entry buffer descriptor list, polled with no
interrupt (`INTCTL` stays 0): `Controller::play` returns a `Playback` whose drop stops the stream.
`drivers/sound/hda/driver/src/tone.rs` chooses the output pin (a present digital pin first, with its capabilities and sense
asked again at that moment, since the display driver enables the endpoint after attach), follows the first
connection of each node to the converter, powers the path and opens its amplifiers, starts the stream, sets
the converter and (for HDMI) the pin, and logs a ladder: the codec's readbacks, the link position (19,200 bytes
in 100 ms is right at 48 kHz stereo), the wraps of the 30,720-byte looped buffer, the pin sense. Behavior
reference: FreeBSD 15.1 `hdac.c` (`hdac_stream_start`) and `hdaa.c` (`hdaa_audio_setup`).

`dev.hdaa.<unit>.tone` (write seconds, 1 to 20) runs it on a kernel thread. The kernel's audio test
(`hda_controller_codec_and_function_group`) plays it on QEMU's `hda-duplex` on both architectures and asserts
the position moves and the buffer wraps. `dev.drmn.<unit>.afmt_probe` logs the display's audio registers (reads
only) to run during a tone. This is the driver a `PcmHw` will wrap (docs/AUDIO.md §7.2, row 4); the sound
engine, `/dev/dsp` and mixer are not built.

### 16.12 Sync files

A **sync file** is a descriptor that holds fences and becomes readable once every one has finished
(`sys/drm/src/sync_file.rs`; `FileKind::SyncFile` in the kernel, `DTYPE` 18, `KF_TYPE_SYNCFILE`). It answers
`poll` (`POLLIN`) and `kqueue` (`EVFILT_READ`, data 1 when finished), has no `read` or `write`, and takes the
two `linux/sync_file.h` requests: `SYNC_IOC_MERGE` (a third descriptor for the fences of two, a fence held by
both counted once) and `SYNC_IOC_FILE_INFO` (the name, the status, the number of fences, and, on a second call
with room, one 72-byte record each). `SYNCOBJ_HANDLE_TO_FD` with `EXPORT_SYNC_FILE` gives one for the fence in a
syncobj (an empty one is `EINVAL`); `FD_TO_HANDLE` with `IMPORT_SYNC_FILE` puts a sync file's fence in the
named syncobj, or a new one for handle 0.

The wake-up is a new `Fence::register(&Arc<dyn Wake>)`: a fence that can say when it may have finished takes the
waker and wakes it from thread context; the sync file looks again and either tells its pollers and knotes or
asks again. The Radeon's `JobFence` hands the waker to the `Render`, whose thread `amd-fence` (started on the
first one, gone after a second idle) sleeps until the fence interrupt bumps a counter, with a 50 ms timeout as
the fallback, wakes the wakers, and looks for a hung ring (`hang_check`) on every engine, so a job that never
finishes is reset even when only a sync file waits for it. Tests: `sys/drm` host tests (five: poll and wake,
merge, export and import, merge and info requests), and `tests/graphics/amdsync.c` on the X870E: a 3,000-packet
job's sync file is pending at once and readable within 2 s, kqueue reports it, two merge into one with two
fences that becomes readable and describes itself with status 1, an import is waited for as a syncobj, and
the refusals (a plain syncobj descriptor, an empty syncobj, a bad descriptor) are the errors above.

### 16.13 Timeline objects, object descriptors, eventfds and dma-buf fences

- **Timeline objects** (`sys/drm/src/syncobj.rs`). A syncobj is binary (one fence, point 0) until a point above 0
  is put in: then it is a timeline, a map from 64-bit point to fence whose points only grow (`EINVAL` for one that
  does not). A point is finished when its fence and every earlier one is, as a fence chain is. Requests:
  `TIMELINE_SIGNAL` (0xcd), `TIMELINE_WAIT` (0xca, with `WAIT_ALL`, `WAIT_FOR_SUBMIT`, `WAIT_AVAILABLE`), `QUERY`
  (0xcb: the last finished point, or with `LAST_SUBMITTED` the last put in; a binary object is at 0), `TRANSFER`
  (0xcc: the fence at a source point to a destination point, waiting up to 10 s for a submission with
  `WAIT_FOR_SUBMIT`), and `HANDLE_TO_FD`/`FD_TO_HANDLE` with `TIMELINE` for a sync file at a point. The
  capability `DRM_CAP_SYNCOBJ_TIMELINE` is 1. A point past the last waits for submission only with the flag.
- **A descriptor for the object itself** (`FileKind::SyncObj`, `DTYPE` 19, `KF_TYPE_SYNCOBJ`): `HANDLE_TO_FD`
  without flags exports the object, and `FD_TO_HANDLE` in another file (or another process) names the same one,
  so a signal through either handle is seen through the other. It has no `read`, `write` or `poll`.
- **`SYNCOBJ_EVENTFD`** (0xcf, allowed on the render node): when the fence at a point has finished (or is
  there, with `WAIT_AVAILABLE`, even on an object that has none yet) one is added to the eventfd. It rides on
  `Fence::register` for the fence and on a list of waiters for the next fence put in the object
  (`drm::Signal`, which the kernel's `Eventfd` implements).
- **dma-buf fences.** Every buffer has a `Reservation` (`sys/drm/src/resv.rs`): fences by use (write or read) and
  whether they came from outside. `DMA_BUF_IOCTL_EXPORT_SYNC_FILE` (`_IOWR('b', 2)`) gives a sync file of the
  fences someone who will read (the writers') or write (all) has to wait for; `IMPORT_SYNC_FILE` (`_IOW('b', 3)`)
  adds a sync file's fence as a reader's or a writer's, marked external. The Radeon's `CS` keeps the buffer
  handles of each buffer list (`BO_LIST` create and update read them), puts the job's fence on every buffer of its
  list as a write fence, and before it runs waits for the fences of the objects it names and for the external
  fences on its buffers.
- **Command submission chunks:** `SYNCOBJ_IN` (4) and `SYNCOBJ_TIMELINE_WAIT` (8) are waited for before the job
  runs (an object or point with no fence is `EINVAL`, as for the reference); `SYNCOBJ_OUT` (5) and
  `SYNCOBJ_TIMELINE_SIGNAL` (9) take the job's fence, and a point that does not follow the last is refused
  before the job runs.
- **The fence notifier** looks for a hung ring only on engines that a registered fence is on, so an idle
  engine's last job is never taken for a hang (the first version looked at all and reset idle rings).
- **Tested:** 11 `sys/drm` host tests for these (timeline signal, wait, query, transfer, point export and import,
  object descriptors, the eventfd's three paths, the dma-buf requests), and `tests/graphics/amdsync.c` on the
  X870E, which adds to §16.12's checks: an object descriptor (a signal seen through the other handle), a
  timeline job (a point signalled by a job, waited for, queried, a point that does not grow refused,
  transferred to a binary object), an eventfd signalled when a job finishes and when a fence arrives, and a
  dma-buf whose job fence is exported as a sync file, imported back and exported again; three runs in a row
  with `amdrender`, glmark2 (terrain 425 FPS) and `amdhang` unchanged.

### 16.14 Scan-out in place, ordering, deadlines, modes and link health

- **Scan-out in place** (`drivers/gpu/amd/amdgpu/src/rdna2/scanout.rs`, `drivers/gpu/amd/drmn/src/amd/rdna2/kms.rs`, `drivers/gpu/amd/kms`; 08 section
  2.3.1). The display hub's context 0 is programmed as a copy of the GART (`DCN_VM_CONTEXT0_CNTL` `0xe864` 0,
  start 0, end `0x3ffff`, base `0xe868`/`0xe86c` the table's physical address with VALID, the low half last and
  polled; `HUBPREQ0_DCN_VM_MX_L1_TLB_CNTL` `0xec0c` = `0x19`), once, after the hubs are set up. A buffer that is
  exactly the firmware's surface (`in_place_fits`) has its pages mapped into one of two 16 MiB slots of the GART
  (at `0x2000_0000` and `0x2100_0000`; entries valid, system, readable, writeable, executable, **uncached and
  not snooped**), written back from the processor's caches (`DmaMemory::clean`, which is now `clflush` on x86),
  the hubs' VMID 0 invalidated, and the surface address flipped to the slot's GART address. The slot not on
  show is the one written. The `Gem` is held (its pages with it) until the display has moved off it; the console
  restore and the panic path write the firmware's surface address as before, and the copy path takes every
  buffer that does not fit. Verified on the X870E: a gradient from 8 MiB of system memory
  (`dev.drmn.1.scanout_test`, no hub fault, 180 frames in 3 s), then Sway 1.12 with the glmark2 jellyfish
  (13,661 pictures shown in place by `dev.drmn.1.scanout`), drawn correctly, console back on exit. Open: the
  specification's start of the display's rIOMMU and the programming of context 15 are not needed on this board;
  buffers of other sizes or pitches, and modes other than 1080p60, are still copied.
- **Cross-ring ordering.** A reservation entry carries the ring that owns the fence (or `EXTERNAL`); a job waits
  for the unfinished fences on its buffers except those of its own ring (which orders its own jobs). The buffers
  come from the `BO_LIST` entries or, as Mesa sends them, the inline `BO_HANDLES` chunk (`render` sysctl: 1,722
  of 1,811 submissions in a glmark2 run). `tests/graphics/amdsync.c`: a long graphics job and then a compute job
  on the same buffer, 20 of 20 times the first job is finished when the second submission returns (0 of 20 with
  no list).
- **Deadline hints.** `WAIT_DEADLINE` (flag 8, the `deadline_nsec` after the padding of both wait layouts;
  other flags are `EINVAL`) tells each unfinished fence the deadline once (`Fence::set_deadline`). The Radeon
  counts them (`render` sysctl) and has no clock to raise: the power firmware runs the engine at its top clock
  (2,200 MHz) under load.
- **Hot-plug** is by interrupt (§16.2), and the watcher also keeps a link's health.
- **Lost-link recovery.** Once a second, if the link was healthy since the last mode set, the encoder's FIFO
  (`DIG_FIFO_STATUS` `0x15544`: bit 29 calibrated, bit 0 level error; `0x22099000` healthy) is read; three bad
  looks in a row train the link again (`relink_now`), up to three times, then it is left alone and logged.
  `dev.drmn.<unit>.link_break` (the transmitter off through the display firmware) makes the test: the driver
  found the link down within 3 s and brought the picture back. The recovery uses the working link's saved front
  end connection (a link already taken down has none; the first version restored an empty one and stayed blank).
- **Interlaced modes: not supported.** DCN 3.1.5 has no progressive-to-interlace converter and the HUBP no field
  fetch (08 section 3.7.9, which also records that the reference never drives interlace and leaves the field
  line values, the second field's half line and the per-field fetch open); the panel's 1080i, 480i and 576i
  modes would need the surface address switched every field by software with the field timing of an unverified
  register path. The card does not offer them.
- **Pixel clocks above 148.5 MHz: not built, unverified.** The sink on the X870E (a Dell ST2421L) takes at most
  1080p60, and no other display is available; a 4K mode would also need larger surfaces than the card makes
  and, above 340 MHz, the SCDC scrambling handshake (08 section 3.7.8). Nothing was run for it.

### 16.15 Performance against FreeBSD `drm-kmod` (the X870E, Radeon 610M)

Measured on the same board against stock FreeBSD 15.1 with `drm-612-kmod` 6.12 and Mesa 26.2.2 (`radeonsi`,
glmark2 2023.01), the same glmark2 and `tests/perf/graphics/drmbench.c` binaries on both
(`tests/perf/graphics/README.md` says how; the raw runs are in `results/`: `abyss-start-*` before, `abyss-gl-*`
after the changes below but the write-combined buffers, `abyss-wc-*` after them, the table's "now"). `drm-kmod` is the baseline of G5
and of M-G.6.

| | start | now | FreeBSD |
|---|---|---|---|
| glmark2 score, three full runs | 9,913 / 9,934 / 9,931 | 11,879 / 11,872 / 11,873 | 10,796 / 10,729 / 10,938 |
| geometric mean of the 32 tests' frames per second against FreeBSD | 0.928 | **1.082** | 1 |
| `drm.submit.gfx`, submit and wait (ns) | 13,077 | 7,580 | 7,570 |
| `drm.submit.gfx.batch`, per job of 1,000 queued (ns) | 7,900 | 3,430 | 7,700 |
| `drm.submit.compute` (ns) | 50,029,499 | 8,096 | 7,575 |
| `drm.submit.compute.batch` (ns) | 50,070 | 33,240 | 7,570 |
| `drm.fence.signalled`, a wait on a finished job (ns) | 888 | 119 | 139 |
| `drm.bo.create4k` / `create1m` (ns) | 1,341 / 81,115 | 1,256 / 82,555 | 2,196 / 37,147 |

What the gap was, and what closed it. The cost of reading across the bus into video memory (about 0.7 us for
one word, more when the engine is busy) was behind most of it:

- **The compute rings had no fence interrupt.** Only graphics ring 0's end-of-pipe interrupt was enabled; the
  four pipes of the first micro engine (`CP_ME1_PIPE0_INT_CNTL` at `0xc214`, bit 26, from the vendor's MIT
  register header) were not, so a compute job's waiter was woken by the 50 ms poll: 50 ms per compute job.
- **The fence words are in system memory** (`drivers/gpu/amd/drmn/src/amd/rdna2/gart.rs`, `Fences` in `gcring.rs`): one page,
  entered in the GART at `0x3000_0000` (snooped), each word 64 bytes apart. A wait read the word four or five
  times, each a read of video memory. (The spacing matters: a hung graphics job's fence packet, run when its
  queue is reset, writes its value 16 bytes past its address; with the words 4 bytes apart that landed in a
  compute ring's word, which then looked finished. `amdhang` followed by `amdrender` found it.)
- **The interrupt handler's ring and its write-back word are in system memory** (GART `0x3100_0000`): the
  handler read the write pointer and eight dwords of the entry from video memory, about 6 us per fence
  interrupt before the waiter woke.
- **A submission** no longer reads and flushes video memory more than it must: one flush for the packets and the
  poll word instead of two, the read pointer looked at only when the cached bound (`Room`) says the ring may be
  full, the user fence's read back dropped (the ring's flush completes it), a full ring polled every 20 us
  rather than every millisecond, and a compute job's wait for the previous job's fence left out when the
  processor already sees that job finished.

- **Write-combined buffers, read without snooping.** Mesa asks for `AMDGPU_GEM_CREATE_CPU_GTT_USWC` on most
  buffers (346 of 479 requests in a glmark2 run, 794 MiB): the processor only writes them. Such a buffer's
  pages are now mapped write-combined for the processor (`Placement` write-combine; `Object::set_write_combining`;
  since X18 the frames themselves are write-combined, direct map included, section 4.2) and read by the engines with the PTE's snoop bit clear, as `drm-kmod` does. `bump
  high-poly` went from 6,904 to 9,080 frames per second (FreeBSD 8,717). A first attempt that cleared the
  snoop bit of every large buffer with the processor's mappings still write-back made the engines read stale
  command buffers: the two sides have to change together.
- **A pool of video memory for buffers** (`drivers/gpu/amd/drmn/src/amd/rdna2/vram.rs`: 32 MiB, from 224 to 256 MiB of the 512,
  first fit; `Object::device_at`, `Gem::new_device`): a buffer asked for in video memory *and* marked local
  (`AMDGPU_GEM_CREATE_VM_ALWAYS_VALID`, not shared) lives there, mapped write-combined for the processor,
  cleared when made, addressed by the engines as video memory, not exportable (`EOPNOTSUPP`) and not scanned
  out. `tests/graphics/amdvram.c` checks it on the board. Mesa 26 on this card sends the local flag for 2
  requests of 479, so a glmark2 run uses the pool for nothing; 241 requests ask for video memory unmarked.
  Creating one costs 453 us (the clearing, a word at a time across the bus).

- **Address-space switch and translation flush only when needed.** Every job wrote its address space's page-table
  base and flushed every translation cache level (`0xf << 19 | 1 << 23`) before it ran; the job after it then walked
  the page tables again. A job now does neither when the engine's last job was in the same address space and no
  mapping was changed, removed or reset since (`Render::vm_check`; the `render` sysctl counts both: 34 switches
  and 357,264 skipped jobs in a run). This was the largest single gap: `shadow` 8,114 to 8,942 fps, `desktop
  shadow` 5,980 to 6,962, the glmark2 mean 10,971 to 11,852. The lead came from the specification's account of
  when the reference flushes (05 section 5.4: a new or reassigned address space, a mapping removed or moved, a
  reset; a new mapping into unused space needs none). Measured by comparing against the FreeBSD run, with the
  clocks, memory placement and page-table setup ruled out first.

- **The flush is asked for by the engine that waits for it (2026-12-22, the X870E hang under Sway).** On the
  graphics ring the three register writes of a switch (base low, base high, the invalidation request) went to the
  micro engine, and the wait for the acknowledgement ran on the prefetch parser, which runs ahead of it: the wait
  could pass on the acknowledgement the last flush left, and the job's first commands ran with the flush not yet
  made. The reference driver's graphics ring makes these writes on the prefetch parser (`WRITE_DATA` engine select
  1, `gfx_v10_0_ring_emit_wreg`), and so does `gmc::ring_vm_flush` now; a compute ring has only the micro engine
  and is unchanged. Sway with glmark2's jellyfish, six starts a boot: 1 hung boot in 18 at first, which was luck: booted in turn, that
  build and the one before it both hung in about 4 boots of 10 (see the clock below for why). The reference driver on stock FreeBSD 15.1 on the same
  machine, with the same Mesa, Sway and glmark2: 1 in 21, and it recovers with a whole-chip reset. So does ours
  now: a ring reset that fails starts `Amd::chip_reset` (`Render::recover`), which had only a trigger. The reset
  clears what the system firmware told the graphics hub about memory (`gmc::MEMORY_LAYOUT`: the top of system
  memory and where video memory is), and the engines then ran at a third of the speed (jellyfish 3,100 fps against
  9,200); the reset now reads those registers before and writes them back after. A hang costs the two-second
  wait and about a second of reset; the display stays up and the next Sway start runs at full speed.
- **What the hang was (2026-12-22).** Two things. (1) The job watchdog counted idle time against the next job
  (`Render::hang_check`): after two seconds or more of idleness the first waiter reset a ring that had just
  started (7 Sway starts in 7 after 20 s idle; 0 in 4 fixed). (2) The real hang came only with the first heavy
  drawing after power-on (the 4th job of jellyfish alone, off screen; Sway alone never), in 21 boots of 49, and
  one clean heavy run protected the rest of the boot. Ruled out by ten-boot runs: waiting, a second client,
  Mesa's shader cache, which physical pages the buffers get, page-table fragments, the power brake, the
  "may not power off" message, the reference's two clock limits (minimum 400, maximum 2200 MHz: 1 in 10). What
  stopped it is the graphics clock held at its maximum through that first run: 0 boots in 28 against 7 in 28
  alternately. The power firmware moves the clock from 600 to 2200 MHz with the load, and on the first run it
  goes up, back and up again. So `Amd::smu_hold_graphics_clock` reads the clocks table when the engines start
  (and after a chip reset) and sets the hard minimum and soft maximum to its `MaxGfxClk`: 0 hung boots in 24.
  Idle power reads the same held or not (19.5 to 19.7 W on the rail). Why a clock change under the first load
  hangs a shader core is not known; the reference does not hold the clock and hung once in 21 boots here.
  Ruled out on the way, by changing the reference driver: clock and power gating of the graphics engine (off: 0 in
  6), video memory limited to 64 MiB (0 in 6); by changing ours: the reference's answers to `AMDGPU_INFO`, page
  table entries written with one store and flushed through the host data path (kept, as corrections), the power
  brake. At a hang one or both compute units stop answering (thread state reads zeros, texture units busy) and the
  other's threads wait at their pixel export; killing the threads (`SQ_CMD`) and the ring reset do nothing.

- **Large pages for the translation cache.** A buffer's pages were scattered single frames (268 of 37,251 mapped
  pages happened to be aligned runs), each page table entry its own cache entry. A buffer's pages are now made, when
  the client maps it, as the largest aligned runs of consecutive frames up to 2 MiB (`Object::populate_runs`,
  `PageOps::alloc_block`, `PhysAllocator::alloc_block_as_pages`, each page still freed alone), and the page-table
  builder gives each run that is aligned in the address space and in memory the entry field `FRAGMENT` = log2 of
  its pages (`Space::map`; the specification, 05 section 3.3: the cache holds the run as one entry and assumes the
  frames consecutive, so only a physically contiguous, aligned run may have it). 37,222 of 37,251 pages are in
  fragments in a glmark2 run. `refract` 882 to 943 fps, `shadow` 8,942 to 9,074 (FreeBSD 947, 9,186), the glmark2
  mean 11,852 to 11,875. (The 2 MiB entry that needs no page table, `PDE_IS_PTE`, is not used.) Tried and dropped:
  not waiting for the previous job before the next on the graphics ring (no change); the specification says the
  reference does not, and relies on the end-of-job cache write-back and the client's own packets.

Where AbyssBSD is still behind (ratio of frames per second): `buffer` (map update) 0.97 and `shadow` 0.99; every
other test is at or above FreeBSD. Open, in this order:

1. **Render targets in video memory: tried, no effect (and not needed).** The pool (`vram.rs`) is 32 MiB, not the 248 first
   thought: the processor's window onto video memory (BAR 0) is 256 MiB, the driver's own structures take the
   first 224, and a buffer past the window cannot be mapped (the first build placed buffers up to 472 MiB and
   `refract` failed at once; a placement outside the window now falls back to system memory). With every
   request for video memory the pool could serve placed there (42 buffers in a `shadow`/`refract`/`desktop
   shadow` run, exportable, scanned out in place from video memory) `shadow` stayed at 8,114 frames per second
   (FreeBSD 9,186), `refract` at 876 (947) and `desktop shadow` at 5,980 (6,346). Placement is not the gap; that
   variant was dropped (the pool takes only buffers marked local, as before). The power firmware shows the
   graphics clock at 2,200 MHz and the memory clock at 3,300 MHz under `refract`, and FreeBSD's read the same
   (2,200 / 3,300 MHz, 1,425 mV graphics, 1,290 mV SoC, 99% load). The gap was the translation caches, not
   placement or clocks (the two items above: the per-job flush and the pages' runs).
2. `drm.bo.create1m` is 2.2 times slower: a mapping's pages are made one write fault at a time (FreeBSD makes the
   buffer whole at creation and maps neighbors).
3. `drm.submit.compute.batch`: 1,000 jobs queued behind each other wait for the previous fence, which the engine
   polls in system memory (33 us a job against 8 us when the word was in video memory); a job queue that is
   shallow is unaffected. A compute job could wait on a copy of the word in video memory.
4. **Sway with the `gles2` renderer did not start**, and now does: wlroots commits with an explicit-sync fence now
   that the render node advertises native fence sync (§16.12), and the planes had no `IN_FENCE_FD` property
   (`Plane 2 is missing the IN_FENCE_FD property`, then `Backend commit failed`). Each plane now has it
   (`sys/drm/src/atomic.rs`: a signed range, the atomic call turns the descriptor into the sync file's fence and
   waits for it, up to 10 s, before the commit; it is never held in the state and reads back -1). Verified on the
   X870E: Sway 1.12 with `gles2` and the glmark2 jellyfish, drawn correctly (watched), 1,759 frames scanned out
   in place in 30 s. Not built: `OUT_FENCE_PTR` on the display controller (wlroots goes without).

The regression programs (`amdrender`, `amdsync`, `amdprime`, `amdhang`) pass on the final build, and the host
tests, `cargo xtask check` and the x86_64 and aarch64 boot cases do. The hot-plug interrupt, whose ring is now in
system memory too, was not exercised again (frame-start and fence entries do come through it).


## 17. Panthor on the Sky1 (M-G.5)

The Immortalis-G720 (`CIXH5000`), written from the clean-room specification in
`~/Projects/OS/chinese-wall/specs/panthor` (section 11 for the Sky1). Nothing permissive covers it:
FreeBSD's base has no Mali driver, and the board's FreeBSD runs the drm-kmod port, which is not
read.

**What the board's FreeBSD showed** (`tests/corpus/opi6p/freebsd/dmesg.boot.txt`, 2026-11-09), which
settles three of the specification's open questions:

- `GPU_ID` = `0xC8700008`: architecture 12.8, revision 7, product major 0, version 0.0, status 8
  (11 §11.1 left the revision fields open);
- `L2_FEATURES` `0x8130306`, `TILER_FEATURES` `0x809`, `MEM_FEATURES` `0x301`, `MMU_FEATURES`
  `0x2830` (48-bit GPU addresses, 40-bit physical), `AS_PRESENT` `0xff` (eight address spaces);
- `shader_present` `0x550555` (all ten cores, no harvesting), one L2 slice, one tiler (11 §11.9);
- the `arch12.8` firmware reports **interface 3.13.0** (11 §11.3): below 4.0, so the board uses the
  older endpoint-request and halt layouts. The driver still keys them on the version it reads;
- the core clock at 900 MHz.

**Platform facts from the DSDT and IORT** (`tests/corpus/opi6p/freebsd/acpidump-dt.txt`): the GPU has
no IORT entry, so it is not behind the SMMU (its own MMU walks physical addresses, up to 40 bits);
`_CCA` is 1, which specification 11 §11.7 says is wrong for sharing with the display, so CPU-side
memory is treated as non-coherent. Its `power-supply`, `GPUP` (`CIXH5001`), is a device holding
one power resource whose `_ON` sets RCSU `PGCTRL` bits 2 to 12 and runs the SRAM memory repair
(`DMRP`, through the RCSU window's start); the power domain (SCMI domain 21 on Trusted Firmware's SMC
agent, shared memory at `0x84380000`, in reserved memory) has no AML at all (Sky1 SoC specification
01 §1.3). Clocks
`gpu_clk_core` (31), `gpu_clk_stacks` (32), `gpu_clk_200M` (272), `gpu_clk_400M` (30); resets
`gpu_reset` (9) and `gpu_rcsu_reset` (119). The `pbha` data extension's `int_id_override` pairs pack
into the specification's `SYSC_ALLOC` words.

**Steps.** Each ends on the board, with the boot that first powers the GPU announced beforehand (a
hang costs a power cycle):

1. `drivers/gpu/arm/panthor/hw`: the register map, identification, soft reset, L2 power, cache flushes, interrupt
   blocks, and the Sky1's harvesting and system-cache values, host-tested against a model. **Built.**
2. `drivers/gpu/arm/panthor/driver`: the ACPI glue. Exit: `panthor0` attaches with FreeBSD's description and
   reports the identification above. **Met (2026-11-25):** the boot log's identification lines are
   FreeBSD's word for word (`Mali-G720-Immortalis id 0xc870 major 0x0 minor 0x0 status 0x8`, the
   feature words, `shader_present=0x550555`), with the core clock at 900 MHz, and the soft reset
   completes. What it took:
   - `sky1_pd0`, the SMC agent's power domains: the platform description names the agent and the
     GPU's line to it, `acpi0` adds it, and the kernel grants its one SiP call. On the board it
     reports 22 domains, the running display's DPU4 on and the others off, and the GPU's domain
     already on at boot;
   - `sky1_gpupwr0` for `GPUP`, so the GPU's power edge to it is served (the framework brings it
     to D0; its `_STA` already said on, so its `_ON` did not run until step 6). The GPU's kbase-only
     references (`protected-memory-allocator`, `physical-memory-group-manager`, `tzgt`) became
     optional edges: nothing serves the two managers;
   - the order: domain, clocks, `gpu_reset` pulsed 20 µs, `PGCTRL` bit 0 (`0x3e77000` to
     `0x3e77001`), then the GPU. The RCSU is mapped shared with firmware (`GPUP`'s AML uses it).
     Step 6 puts `GPUP` between the clocks and the reset.
   Interrupts are not claimed yet; nothing has unmasked them.
3. Address space 0, the firmware image (`arm/mali/arch12.8/mali_csffw.bin`, installed on the
   board, never committed), and the MCU boot. Exit: interface 3.13.0 read back. **Met
   (2026-11-25), on the first try:** `panthor0: CSF FW using interface v3.13.0, Features 0x10
   Instrumentation features 0x71`, FreeBSD's line, and the firmware takes the global configuration
   and answers a ping. Eight command-stream groups of eight streams, 128 work registers. What runs:
   - `drivers/gpu/arm/panthor/hw`: the image parser (05 §5.2; on Arm's file, 8 sections and 1 protected one
     skipped, git sha `95a25d71…` as FreeBSD logs it), the page tables and attribute words (04,
     the non-coherent values), and the interface discovery, global configuration and ping (05 §5.4
     to §5.6). 34 host tests; the real image is checked when `PANTHOR_FIRMWARE` names it;
   - `drivers/gpu/arm/panthor/driver`: the system-cache words and the coherency protocol (ACE-Lite; the GPU does
     not report the shareable-cache bit, so `0x0`), the L2 up, the sections in non-coherent DMA
     memory within the GPU's 40-bit reach (the root table landed at `0x80_6c69_5000`), slot 0,
     `MCU_CONTROL` auto, and the boot signal polled in the JOB block's raw status (no interrupt
     handler yet);
   - the boot runs on the driver's thread when `dev.panthor.0.mcu_boot` is set to 1, never at
     attach, as `drmn`'s stages do; `dev.panthor.0.mcu` reports the state. The image is read from
     `/boot/firmware/arm/mali/arch12.8/` (FreeBSD's place for it), through the kernel's firmware
     reader. To install it on the board's AbyssBSD root: copy it from the board's FreeBSD (same
     path) — it is Arm's, redistributable, and not in this repository.
   The interrupts and the ping came with step 4, halt and suspend with step 6.
   Detach (and shutdown) stops a running MCU before its memory goes: the JOB block masked, the
   firmware asked to halt, `MCU_CONTROL` 0 and seen 0, the caches flushed and slot 0 unbound, the
   L2 down; then a soft reset in any case, and if that fails the memory is kept rather than freed
   under it (step 6). A failed boot after slot 0 is bound does the same.

   Open:
   - **A crash leaves the MCU running.** A panic or a watchdog reset skips detach, so slot 0
     stays bound across a warm reset into the next system (FreeBSD by default). Whether FreeBSD's
     driver then initialises the GPU has not been tried.
   - **Memory attributes for user address spaces.** Slot 0 uses specification 04's generic
     non-coherent `AS_MEMATTR`; 11 §11.7's vendor rule maps GPU memory non-cacheable. Fine for the
     firmware's own sections; to decide before user memory is mapped.
4. The global, group and stream interfaces; the scheduler; tiler heaps; buffer objects. Exit: a
   job runs and its fence signals, and a faulting job is contained. **Met (2026-11-25)** with
   `tests/graphics/panthor/pt_job.c`, a client with raw ioctls and no Mesa. It sets up a VM, two
   buffers, and a group of one queue. A three-instruction stream adds 5 to a word in a buffer,
   and a syncobj is signalled and waited on. Then, with `fault`, a stream at an unmapped address
   runs. Over three rounds: each job signals and its word reads 5; each fault is caught (`MMU
   fault on address space 1`, stream fatal `0x10148`), and the group reports state 2 with fatal
   queue 1. The fault's job still signals its fence, and the next group runs on the same address
   space. What runs:
   - `drivers/gpu/arm/panthor/hw`: the ring's instructions (07 §7.4.5) and the 16-instruction kernel job around
     a user stream (07 §7.4.3); the group and stream interface blocks, the request and
     acknowledge words, and a group's start and stop (06, 07); page-table unmapping.
   - `drivers/gpu/arm/panthor/driver`:
     - the JOB, MMU and GPU interrupts, as a filter that masks and a thread that handles;
     - the firmware's watchdog ping every 12 s;
     - per-file VMs with their own address-space slots and kernel ranges, binds through the 04
       §4.4 lock, flush, unlock sequence;
     - groups made resident on a free group slot when they first have work (since then: a group
       with nothing in flight gives its slot up to one that needs it);
     - each queue's sync object as the job's fence;
     - tiler heaps and their out-of-memory growth (08);
     - files' cleanup deferred to the driver's thread.

   The MCU boots on the render node's first request, not at attach.

   What the board taught:
   - **A fault is stopped before the core lock is taken.** The first fault test wedged the board.
     The MMU interrupt thread waited for the core lock, which a request held while it waited for
     the firmware, which the fault had stopped. The thread now disables the faulting slot first
     (04 §4.9.1). The bookkeeping follows under the lock: the VM is marked faulted and enabled
     again before its next use, and every queue of its groups is marked fatal.
   - **A failed job still completes.** A queue made fatal has its sync object written to its
     last job's number with an error status, as group destruction does. A waiter on a dead
     context returns instead of waiting forever.
   - **Memory is never freed while still mapped for the GPU.** These are retired with their VM
     instead:
     - a mapping only partly replaced by a bind;
     - a destroyed VM's heaps;
     - buffers already made when a group or heap creation fails.

     `mem::update` unlocks even when the flush fails. A cache-flush completion already latched
     (a stream's own `FLUSH_CACHE2` raises it too) is cleared rather than refused.
5. The render node's ioctls, then Mesa from the 15.1 packages. **Met for panfrost (GLES) through a
   test harness; not met on stock packages, and not met for panvk:**
   - **The ioctls.** All of panthor's 1.6 interface (`uapi.rs`, from Collabora's MIT header): device
     queries, VMs and binds, buffers and their mmap offsets, groups, submits with sync operations,
     group state, tiler heaps, and the flush-ID page at the user-MMIO offset. The flush-ID page
     comes through `sys/drm`'s `mmap_special` hook.
   - **panvk is not in the packages.** Mesa 26.2.2 on the board has `panthor_dri.so`,
     `panfrost_dri.so` and `komeda_dri.so`, but no panvk Vulkan driver (only lavapipe and radv).
     The planned exit, panvk's vkcube and Sway on Vulkan, is out of reach without building Mesa.
     The sibling project reached the same conclusion (`docs/boards/orangepi-6-plus/gpu.md`).
   - **Stock libdrm cannot find a GPU that is not on PCI.** FreeBSD's libdrm 2.4.134 parses only a
     `pci:` bus ID (`get_sysctl_pci_bus_info`). For any other device, `drmGetDevice2` fails, Mesa's
     loader prints `failed to retrieve device information`, and EGL does not initialise on the
     render node. Through komeda's card, Mesa falls back to llvmpipe. The kernel now publishes the
     sysctls FreeBSD's drm-kmod does, and they are not enough for stock libdrm:
     - `hw.dri.<unit>.busid` (`platform:panthor`, `platform:komeda`) and
       `hw.dri.<unit>.modesetting`;
     - per node, `dev.drm.<minor>.busid`.

     So with stock packages, stock FreeBSD would not get hardware GL here either.
   - **The harness.** `tests/graphics/panthor/libdrm-platform/build.sh` builds libdrm 2.4.134 into
     `/root/harness/libdrm` on the board. It applies the platform-device patch from the user's
     libdrm branch `freebsd-missing-node` (MIT, as libdrm is). The patch reads
     `dev.drm.<minor>.busid`, treats `platform:` as a platform device, and pairs nodes by bus ID.
     Programs get it only through `LD_LIBRARY_PATH`; the system's libdrm is untouched. With it:
     - **GL works.** `gles_probe` on the render node and through komeda's card (Mesa's kmsro):
       `GL_RENDERER Mali-G720 MC10 (Panfrost)`, OpenGL ES 3.1, Mesa 26.2.2. The clear and a
       triangle read back right.
     - **The Sway capture works.** `run-sway-panthor.sh` produced
       `tests/graphics/accept-aarch64-panthor-sway.png`:
       - Sway 1.12, wlroots' `Creating GLES2 renderer` with `GL renderer: Mali-G720 MC10
         (Panfrost)`;
       - komeda's card scanning out LINEAR buffers;
       - fastfetch naming the GPU;
       - glmark2's jellyfish reporting the same renderer, at about 4,100 frames a second.

     That is evidence for the kernel, not the stock-package acceptance. The decision (user,
     2026-11-25): the patched libdrm is what development and testing use. The patch goes upstream
     later; until libdrm describes platform devices, AbyssBSD will likely carry its own libdrm,
     as a recorded deviation from the stock-package rule. Until then the stock exit stays
     recorded as not met.
   - **Offsets are global across cards.** The first Sway run drew the background right and every
     window as garbage, on screen and in the capture. kmsro imports komeda's scanout buffers into
     panthor's file, and a PRIME import keeps the exporter's mmap offset. With one offset space
     per card, an imported buffer's range overlapped panthor's own buffers. `by_offset` then found
     the wrong one: `mmap` failed with `EINVAL` or mapped another buffer. `sys/drm` now hands out
     offsets from one space for all cards (test `a_buffer_imported_from_another_card_maps_as_itself`).

   - **Finished timeline points are dropped at once.** The first Sway runs started at 95 frames
     a second and decayed to none. `tests/graphics/panthor/gl_frames.c` (frames with no display)
     showed each frame 0.2 ms slower per 100 frames. The cause was `sys/drm`'s timeline syncobjs:
     - they kept finished points until 4,096 had piled up;
     - a wait's fence was every point up to the one waited for;
     - so each submit's wait and each frame's fence wait checked, and registered a waker on,
       every earlier frame's fence.

     A timeline now drops its leading finished points at every new point, and a wait covers only
     the points not yet finished (test `a_timeline_waits_only_for_what_has_not_finished`).
     `gl_frames` is now flat over 3,000 frames: 0.067 ms each, and 0.23 ms with a texture
     uploaded each frame. Under Sway, the jellyfish holds 4,030 to 4,160 frames a second
     (0.24 ms) over 90 s, as the capture shows. The sibling project's port of Linux's driver
     reached about 711 (2,600 pinned to the big cores).
   - **Against FreeBSD on the same board (2026-11-26).** `tests/graphics/panthor/compare.sh` ran
     the same measurement on each system, as root with nothing else on the display:
     - `gl_frames`;
     - Sway with two windows and glmark2's jellyfish at 800x600 for 30 s, unpinned and then on
       the big cores.

     The two setups:
     - **AbyssBSD:** the kernel of `92397f5`, through the harness libdrm.
     - **FreeBSD:** the board's FreeBSD 16-CURRENT running the sibling project's port of Linux 7.0's
       panthor (`panthor.ko`, with its frequency scaling), komeda and drm-kmod, and that project's
       patched libdrm 2.4.134.

     Both use Mesa 26.2.2.

     | | AbyssBSD | FreeBSD | ratio |
     |---|---|---|---|
     | jellyfish, unpinned | 5,155 frames/s (0.194 ms) | 2,544 (0.393 ms) | 0.49 |
     | jellyfish, big cores | 5,144 (0.194 ms) | 2,363 (0.423 ms) | 0.46 |
     | `gl_frames`, ms a frame | 0.070 | 0.284 | 0.25 |
     | `gl_frames` with an upload | 0.233 | 0.682 | 0.34 |

     The ratio is AbyssBSD's time over FreeBSD's, so lower is faster. AbyssBSD's GPU stays at the
     firmware's 900 MHz. FreeBSD's frequency scaling takes the GPU to 1,000 MHz under glmark2, but
     holds it at 72 to 216 MHz on work as light as `gl_frames`, so that row says less about the
     kernel. One run each; neither side was tuned.

   Open:
   - **Scheduling.** A group that finds no free slot takes that of one with nothing in flight.
     Time-slicing between groups that all have work, and priorities (07), are owed.
   - **Not done:** the protected-mode paths. And a time limit for a job (07 §7.10.3): a stream
     that branches to itself was still running after 10 s, as the firmware's progress timeout
     does not end it. It holds up its own client only, and ends with it.
6. The GPU's power, off when it is idle (`bus::powered`, DRIVER-MODEL.md §8.5). **Met
   (2026-12-23).** After 50 ms with no job the driver suspends the groups, halts and stops the
   firmware, and the framework takes the supplies down; the next request that needs the GPU brings
   them up, resets the GPU and loads the firmware again. `dev.panthor.0.power` says whether it is
   on and how often it was switched off.
   - **The order**, data in the Sky1 description: the SCMI power domain, the four clocks, `GPUP`'s
     power resource, `gpu_reset` for 20 µs. Off is the reverse. VectraOS, on this same board, had
     cycled everything but the domain; the domain going off was tried here first, after a run
     without that step.
   - **`GPUP`'s `_STA` is not to be believed.** The firmware leaves it reading on with `_ON` never
     run: `PGCTRL` read `0x3e77000` at our first access, and `0x3e77ffc` once `_ON` has run. So the
     sequence runs `_ON` whatever `_STA` says, and checks `_STA` after.
   - **`gpu_rcsu_reset` is never pulsed.** It clears what `_ON` set, and the GPU's next access
     ends in an SError (VectraOS's finding, not repeated here).
   - **What was run**, each with the domain cycling and without: `pt_job N idle MS`, one group
     whose later jobs use registers the first one loaded, 70 power cuts, every sum right; 12
     concurrent `gl_frames`; faulting streams; Sway with glmark2's jellyfish.

     | A job after | took (mean of 49) | at most |
     |---|---|---|
     | 0 ms idle | 20 µs | 24 µs |
     | 20 ms idle | 23 µs | 27 µs |
     | 150 ms idle: the GPU was off | 1,300 µs | 1,462 µs |

     Frames under load are as before: `gl_frames` 0.068 ms (0.067), jellyfish 5,093 and 5,297
     frames a second in one run each (5,056 and 5,226).
   - **Detach**, with the GPU asleep and a file of the render node open, and under a rendering
     client: both returned with no grant left, and the driver attached again and ran its jobs.
   - **Open: what it saves is not known.** No power sensor of the board is known to us, and the
     temperatures do not show a difference: the mean of the 13 zones, four minutes each, was
     46.0 °C kept on, 46.3 asleep, 46.3 kept on, 46.2 asleep. (The job that kept the GPU on ended
     some 15 s before each reading did.) The firmware reports both supplies off, but `PGCTRL`
     comes back with bit 0 set, which only the driver sets: that register, at least, keeps its
     value. Whether the GPU's own power is cut needs a meter at the board's supply, or a GPU
     register looked at after a cycle without the `gpu_reset` pulse, which clears it either way.
7. Recovery when the firmware dies (X20). **Met (2026-12-23).**
   - **What tells of it:** the microcontroller's status changing with nobody having stopped it (an
     interrupt), a group request or an address-space command not answered, a stream's
     unrecoverable error, and the ping every 12 s.
   - **What is done**, on the driver's thread: the GPU is reset first, as until then it may still
     write what a job was to write. Then the groups that were on the firmware are lost: their jobs
     finish with an error, and their state reads timed out and innocent. The firmware is loaded
     again. Groups suspended in memory go on. A submission meanwhile waits.
   - **A GPU that does not reset** keeps its power, every job fails, and nothing it was given is
     freed while the driver is attached. Detaching tries again, and if the GPU still does not stop,
     the framework keeps the instance (DRIVER-MODEL.md §8.4). The real GPU has always reset; a
     kernel test runs the path with registers that are RAM (`a_gpu_that_does_not_stop_is_kept`).
   - **Stopping always ends in a reset**, at detach and before the supplies go. The microcontroller
     being off and its address space unbound does not end what the shader cores do for a group
     still on the firmware, through that group's own address space.
   - A group whose start was not answered keeps its slot until the reset. Before, it was forgotten,
     and destroying it freed memory the firmware might have been using.
   - **What was run** on the board, with `dev.panthor.0.test_hang`, which stops the
     microcontroller behind the driver's back (`pt_job N hang KIND`): 31 times seen by the
     interrupt, the job released after 10.9 ms; 3 times left to the ping, 11.6 s; each time a
     suspended group went on with its registers and a new one worked. Four more under 12
     `gl_frames`, which all finished. A detach with the firmware stopped and a job in flight.
     After it all glmark2's jellyfish ran at 5,209 and 5,199 frames a second.
   - **Why it dies by itself** was found by VectraOS on this board: now and then when the firmware's
     timer powers the shader cores off, 10 ms after the last work (6 times in 112 passes of its
     tests, never in 219 with half an hour). We had the 10 ms too; it is half an hour now, and the
     GPU as a whole goes off after 50 ms (step 6). We have not seen such a death ourselves.

## 18. Southern Islands on the Mac Pro 2013 (two FirePro D700)

The track is [MACPRO.md](MACPRO.md); this is its graphics half. The GPUs are Tahiti XT (Graphics Core Next 1.0,
`1002:6798`) at `2:0:0` (subsystem `106b:0128`, no outputs) and `6:0:0` (`106b:0127`, the monitor).
Code: `drivers/gpu/amd/amdgpu/src/si` (MIT, with AMD's notices); the kernel half goes in `drivers/gpu/amd/drmn`.

### 18.1 Reference and licence

The reference is AMD's driver as the `https://github.com/JamesKane/AbyssBSD` fork runs it: the author's `drm-kmod` fork (local mirror `~/Projects/OS/forks/drm-kmod.git`) at
`e90c912900` (branch `sysfbdrm`), under `drivers/gpu/drm/amd`. That is stock `drm-kmod` plus the
fork's four changes for this machine. It is read **directly** (owner, 2026-11-29): its files are
MIT. The Southern Islands plan in `~/Projects/OS/chinese-wall/specs/amd-southern-islands` still says
the dirty room reads them; the owner's decision replaces that for this track. Its list of sections,
and the Mac Pro thermal specification (sections 03 and 05 to 07), remain the best map. `drm/radeon`
is not the reference.

The licence of each file is still checked before it is read. A header probe of all of `amd/` on
2026-11-29 found 2,364 files of 2,375 MIT (by SPDX tag or the MIT permission text). The rest:

- `GPL-2.0 OR MIT`, used as MIT: `amdgpu_preempt_mgr.c`, `amdgpu_res_cursor.h`,
  `amdgpu_vm_pt.c`, `amdgpu_vm_tlb_fence.c`, `amdkfd/kfd_svm.h`.
- **Not read:** `amdgpu_vkms.h` (GPL-2.0+), and, with no licence in their headers,
  `amdgpu_vkms.c`, `amdgpu_freebsd.c`, `amdgpu_trace_freebsd.h`,
  `display/amdgpu_dm/amdgpu_dm_trace_freebsd.h`, `include/asic_reg/dcn/dcn_4_1_0_sh_mask.h`.

None of those is on the Southern Islands path. The probe covers only `amd/`: a file of the DRM core
or of the buffer manager (`ttm`) is checked on its own before it is opened. A file of ours derived from AMD's carries AMD's
copyright first, then the AbyssBSD Project's.

### 18.2 What differs from the RDNA2 driver (§16)

| | Raphael (§16) | Tahiti |
|---|---|---|
| Register window | BAR 5 | **BAR 2** (256 KiB); video memory in BAR 0 (256 MiB window) |
| Block discovery | IP discovery table | none: the PCI ID names the chip |
| Firmware loading | security processor | by the driver, block by block |
| Video BIOS | `atomfirmware` tables | legacy ATOM tables; one interpreter runs both |
| Display | DCN 3.1 and its microcontroller | DCE 6.0 |
| Power management | firmware's | the driver builds the GPU system management controller's state tables (`si_dpm`) |
| DMA | SDMA 5 | the two older DMA engines |

So Southern Islands is its own modules. The RDNA2 paths stay as they are.

### 18.3 What the fork changed, as requirements

| Fork commit (`kmod/drm`) | Requirement here | Where |
|---|---|---|
| `3aadfdfe05` (a) | Virtual voltage IDs are replaced only after every table that holds them is parsed | **S0, done:** only `PowerPlay::resolve` yields millivolts |
| `3aadfdfe05` (b) | No display-clock voltage floor | **S2b, done** (`si::policy`) |
| `6730343fad` | While the machine's power limit is on, each GPU holds its lowest state (the D700's BIOS has no thermal state: that is the 300 MHz battery state) | S2b, the decision, done; S2d feeds it from `asmc`'s `on_platform_limit` |
| `e90c912900` | A limit already on when power management starts is applied | S2b takes the limit as a state, not an edge; S2d: `on_platform_limit` reports it at registration |
| `b85c6d4327` | A video-decoder firmware that fails validation (the display GPU's does, every boot) leaves the device up without the decoder | S5 |

### 18.4 Stages

QEMU has no Tahiti, and AbyssBSD does not run on the Mac Pro yet ([MACPRO.md](MACPRO.md)), so
**each stage exits on host tests**: against register models and the machine's captures. What only the
machine can show is listed for its bring-up. Power management comes before any stage whose test on
the machine would load the GPUs: both share the CPU's one fan.

| Stage | Work | Exit (host) |
|---|---|---|
| **S0** | Identification; each GPU's own video BIOS from `VFCT`; leakage voltages through the BIOS's `SetVoltage` table; the `PowerPlay` states and clock-to-voltage tables | Both D700 ROMs parse to the measured levels and voltages |
| **S1** | The rest of the power data: voltage regulator objects, limits, leakage and phase-shedding rows, the fan table; firmware files (`tahiti_*`) and their headers; attach under `vgapci` with registers in BAR 2, writing nothing | The ROMs and the firmware files decode; a register model accepts the attach |
| **S2a** | Power management's transport: the GPU's system management controller: its memory, start and stop, firmware load, messages, firmware header | A model controller loaded with the real firmware |
| **S2b** | Its decisions: which power state, the adjustment rules, the §18.3 behaviours | The D700 ROMs plan what the machine's fixed kernel logged |
| **S2c** (done) | The tables the controller runs from: voltage, initial, ACPI and driver states, engine clock, memory registers and timings, power containment | The tables built for each D700, field by field against the reference's layouts and the fork's logs |
| **S2d** | The enable, switch and disable sequences; heat polling; `asmc`'s limit; the first machine run behind a trigger | Each sequence as an ordered trace against the model |
| **S3** | Display (display engine DCE 6.0): the firmware's picture adopted, then mode setting through AtomBIOS; the kernel mode setting card | A register model of the display controller and link sequences; the machine's connector table decoded |
| **S4** (S4a done, before S3: 18.29) | Memory controller and its address remapping table, interrupt ring, graphics, compute and DMA rings, the render node for `radeonsi` | Register and ring models |
| **S5** | The video decoder (`UVD` 3.1) and encoder, if wanted | §18.3's last row |

### 18.5 S0 (2026-11-29)

- **`vfct_image` takes the bus.** It used to take the first block with the right IDs, device and
  function, whatever its bus. Both D700s are function `0:0` of device `6798`, so both would have
  had the first GPU's BIOS. Now a block on the function's own bus wins, and the first other one is
  the fallback. FreeBSD's `drm-kmod` requires the exact bus.
- **`si::voltage`.** `SetVoltage` (command table 67, content revision 3) is run for IDs `0xff01` to
  `0xff04`. The interpreter of §16 runs it unchanged. It reads one register (dword `0x5d`) to
  choose the die's bin.
- **`si::powerplay`.** Table format 6: states, levels, and the core and memory-interface
  clock-to-voltage tables, then `resolve`. Unlike the reference, an ID with no voltage refuses the
  table (the GPU then keeps its boot clocks) rather than staying in it as a voltage.
- **The real ROMs.** `AMDGPU_SI_VBIOS_DIR=<dir> cargo test -p amdgpu` runs
  `si::rom_tests` on `vbios-gpu0.rom` and `vbios-gpu1.rom` (the fork project's dumps in
  `../abyss-swift-vm`; not committed). macOS's own copies (`ATY,bin_image`, 2026-11-29) are
  byte-identical, GPU 0's at bus 2 and GPU 1's at bus 6. Each performance state reads 300/150 MHz,
  450/1370, then 650 and 850 at the virtual IDs. With a leakage register value of `0x29xx` they
  resolve to 893/1062 mV on GPU 0, and with `0x2cxx` to 881/1043 mV on GPU 1: the voltages the
  fork measured. (The machine's own values, read later, are in §18.10.) Those register values were first found by trying values. S1's leakage cross-check
  (below) shows the lookup agrees with the ROM's own tables; the register values themselves are
  still not read from the machine.
- The `ASIC_Init` table (command table 0) does not end with every register reading zero: it polls.
  It is only needed for a GPU the firmware did not post.

**Where the machine's BIOSes come from.** The Mac Pro has a `VFCT` table (`acpidump.dsl`: 131,232
bytes, room for two 64 KiB images), and the fork's logs show `drm-kmod`, which requires the exact
bus, fetching both GPUs' BIOSes from it. The corpus has not the table itself, and macOS 12.7.6
does not publish its ACPI tables.

### 18.6 S1 (2026-11-29)

- **Power data.** `si::powerplay` now also reads the limits (129 W, containment from 87 W, 20 %
  overdrive), the four leakage voltage rows, the one phase-shedding limit, the fan table and the
  platform's voltage timings. `resolve` also gives the boot state the clocks and voltages of
  `FirmwareInfo` (`si::firmware_info`: 450 and 150 MHz, 881 mV), which S0 had missed. A table that
  asks for what the D700 has not (voltages found at run time, battery clock limits) is refused.
  The extended header names only the video encoder's table (S5).
- **Voltage control** (`si::voltage_objects`): the core, memory and memory-interface voltages are
  all set through pins; the core's table has 16 steps from 800 to 1156 mV. No phase-shedding pin
  table, no serial regulator interface.
- **Leakage cross-check.** The ROM's leakage objects (modes `0x10` and `0x11`) list five bins, a
  voltage and the highest leakage value of each. With the register's bits 4 to 13 set to either
  end of each bin, the `SetVoltage` table answers that bin's voltage: `0xff01` from mode `0x11`
  (918 down to 862 mV), `0xff02` from mode `0x10` (1100 down to 1025 mV). So GPU 0's leakage value
  is in 650 to 696 and GPU 1's in 697 to 736, if the fork's voltages are right.
- **Firmware** (`si::firmware`): the files `drm-kmod` loaded on the machine are
  `tahiti_{pfp,me,ce,rlc,mc,smc}.bin` (and `uvd`, S5). The memory controller's has 36 register
  settings before its image; the management controller's image loads at `0x10000` and is checked to
  end inside its 128 KiB. `AMDGPU_SI_FIRMWARE_DIR=<dir>` tests the real files (the fork's
  `firmware/amdgpukmsfw-files`). The containers' CRC field is not a CRC-32 of the image, and the
  reference does not check it.
- **Attach.** `vgapci` maps a Southern Islands GPU's BAR 2 and nothing else: no video memory, DMA,
  interrupt or bus mastering. `drmn` takes it before the RDNA2 path, reads the memory size (all
  ones: no answer; zero: not initialised by firmware) and the leakage register, and decodes its
  BIOS from `VFCT` without running a table. It writes no register of the GPU, but turns bus mastering off
  in its PCI command register, which Apple's firmware leaves on (both GPUs, found 2026-12-24). `gop-kms`
  keeps the display. The console's picture was there and normal after it (owner, 2026-12-24; looked at afterwards, not
  at that moment).
  The first boot on the machine will therefore log each GPU's leakage value. Tested by a register
  model (`amdgpu::si`); the `vgapci` and `drmn` glue has no model and has not run on the GPUs.

### 18.7 What macOS shows (2026-11-29)

`tests/corpus/macpro61/macos/gpu-tree.txt`:

- **Bus 2** (`106b:0128`, `ATY,Ikura`) has one framebuffer, port 0, connector type `0x800`, no
  display.
- **Bus 6** (`106b:0127`, `ATY,IkuraS`) has six, ports 0 to 5, connector type `0x400`. The boot
  display is port 5, which the firmware calls `DP6`, at a 241.5 MHz pixel clock.
- Reading `0x400` as DisplayPort and `0x800` as HDMI (macOS's connector type codes; to be checked
  against the ROM's connector table in S3), the HDMI port is wired to the GPU at bus 2, which the
  FreeBSD capture saw with nothing connected, and the six Thunderbolt ports to the one at bus 6.

macOS also gives the memory: vendor ID 6, revision 6 (as its driver numbers them), 150 MHz at
boot and 1370 MHz at most; the engine 450 MHz at boot and 850 MHz at most; a 27 MHz reference
clock. The values are kept with the captured ROMs, outside the repository
(`../AbyssBSD-Rust-notes/macpro-capture-2026-11-29/`).

**For the machine's bring-up:** the first AbyssBSD (or FreeBSD) boot: each GPU's leakage value from
`drmn`'s log, and `VFCT` itself, to check each block equals its ROM.

### 18.8 S2a and S2b (2026-11-29)

**S2a, `si::smc`.** The controller's memory is reached through an index and data register pair,
which only `Controller` touches (what changes it takes `&mut self`, in place of the reference's
lock). It has bounded word access and copies (big-endian, a partial last word keeping what
follows), reset, clock, the jump at address 0, firmware load, messages with a 100 ms wait, halt
(which says whether the controller stopped, and is no error if not),
resume, the level forcing messages, and the firmware header at `0x10000`. The header is inside the
loaded image, so the model, loaded with the real `tahiti_smc.bin`, gives the real table
addresses (the state table at `0x1ecf8`, and so on; a test pins all nine). Differences from the
reference: an access must lie wholly in the controller's 128 KiB, and the header's addresses are
checked. The type does not yet make one GPU have one `Controller` (it borrows the register
window): S2d gives each GPU's one owner a sleepable lock, since a message can spin for 100 ms.

**S2b, `si::policy`.** `plan(table, voltage steps, displays, heat)` is a pure function. Cool, it
runs the performance state; hot (the machine's limit, or the GPU's own temperature) it asks for the
thermal state, which on the D700 falls through to the 300 MHz battery state, lowest level only.
Then the reference's adjustment rules, **without the display-clock voltage floor**. On both real
ROMs, with no display, it gives exactly the levels the fork's fixed kernel logged on the machine
(`amdgpu-nodisp.log`): 825, 881, 893 (GPU 1: 881) and 1062 (1043) mV. Other differences: no
battery-power rules, no video clocks, and displays whose state is unknown keep the memory clock
fixed.

**What S2b does not yet decide from.** The displays' state. `Unknown` costs heat on the GPU with
the monitor: its memory stays at 1370 MHz, and its lowest level rises to 342.5 MHz at 880 mV,
where the fork's machine idled at 300 MHz and 825 mV. So S2d probes which display controllers are
scanning out and their vertical blank, reads only, rather than waiting for S3; `Off` is only for a
GPU known to have no display. And the GPU's temperature must be polled: the reference takes an
interrupt, and `vgapci` gives these GPUs none (S4).

**For S2c.** Run on both ROMs, the clock tables `ComputeMemoryEnginePLL` (60) and
`ComputeMemoryClockParam` (70) only calculate (no register is read or written). Given what the
reference gives it (the engine clock with flag 2, then the memory clock),
`DynamicMemorySettings` (63) reads `BIOS_SCRATCH_4` and reads and writes the memory arbiter's
registers `0x9dd`, `0x9de` and `0xa02`. The interpreter runs all three unchanged. S2c also needs
what the reference reads from the running GPU and nobody has captured: the clock registers' boot
values, the PCI Express link speed, the memory controller's timing registers and the memory module
index (`BIOS_SCRATCH_4`). `drmn`'s read-only attach should log them on the first boot.

### 18.9 S2c, first two parts (2026-11-29)

**`si::tables`.** The layouts are `sislands_smc.h`'s, packed and big-endian; the offsets are the C
compiler's, printed from that header (a level is 148 bytes, the state table 3012). To print them
again: a C file that defines `u8` and `u32` (from `stdint.h`), includes `stdbool.h` and then
`sislands_smc.h`, and prints `sizeof` and `offsetof` of its structures, compiled with
`gcc -w -I <kmod/drm>/drivers/gpu/drm/amd/pm/legacy-dpm`.

- **Voltages.** All three are set through pins. A level's voltage is written as the first step at
  or above it; the state table holds the three tables' pin values row by row, their masks, and the
  step of the highest core voltage in the video BIOS. The memory's voltage is its low step up to a
  300 MHz memory clock.
- **Standard voltages.** What the controller's power estimate assumes: the leakage table's row that
  goes with the core-voltage table's row of the same voltage (the platform bit says so). A voltage
  with no row of its own takes the next row up, which is why 825 mV reads 881 and, on GPU 0, 881 mV
  reads 863 (its row says 880). Kept as the reference has it: the fork's measurements are of this.
- **Power limits:** 129,000, 87,000 and (80 % of near) 69,000 mW. Raising the limit (overdrive) is
  left out, as are phase shedding, serial regulators and the platform power manager.
- **Containment:** each level's most clock pulses skipped and its power ratio to the level below.

**Checked against the machine.** From each real ROM through `policy::plan` to these, the results
are the fork's log of its fixed kernel: the 16 core steps with their pins and mask `0x4020b881`,
the standard voltages 881, 863, 863 and 1025 mV, most skips 0, 85, 80 and 62, ratios 992, 1034 and
1458, and the three limits.

**Left in S2c:** the engine clock (its dividers, the 256-entry table), the memory clock, the memory
timings and register table, the initial and ACPI states, the system flags, the leakage, thermal
estimation and ramping tables, and the assembly of the state table. The first four need the
running GPU's registers (§18.8).

The remaining tables have no line in the machine's log, so tests of them written from this
project's own reading of the reference would only repeat that reading. Two better oracles: a
trace from the machine (the fork's module printing every copy to the controller and every message,
which gives every table byte for byte and S2d's order; it needs a boot of the fork's FreeBSD), or
the reference's pure functions compiled on the host against given inputs.

### 18.10 The machine's trace (2026-11-29)

The fork's session booted the Mac Pro from a FreeBSD stick and loaded its `amdgpu`
(`e90c912900`) with a logging patch of this project's: every register access of `si_dpm.c` and
`si_smc.c` for both GPUs, with a read-only snapshot before power management started (22,769
lines, none missing), and the machine's ACPI tables with `VFCT`. It is kept outside the
repository (`../AbyssBSD-Rust-notes/macpro-capture-2026-11-29/`), since its bytes come from the
video BIOSes; `si::capture_tests` reads it when `AMDGPU_SI_CAPTURE_DIR` names its `freebsd/`
directory. Only those two files are traced: what AtomBIOS tables write themselves is not in it,
nor anything of the power limit, thermal or disable paths. No load was run.

**It confirms:**

- `VFCT` gives each bus the same bytes as that GPU's ROM dump.
- **The leakage registers** read `0x2ad2` (value 685, bus 2) and `0x2d12` (721, bus 6). They give
  893/1062 and 881/1043 mV: the voltages the fork measured, now from the machine's own value.
  The ROM tests use these; the earlier values found by trial are gone.
- Both GPUs read 6144 MiB (initialised by firmware), and memory module index 2.
- **The state table** at the address the firmware names: the pin rows (the first
  `0x312000`), masks, highest-voltage step (11 and 10) and the three power limits are byte for
  byte what `si::tables` writes.
- **The first state switch** on both GPUs: the level count, each level's clocks, four voltages and
  containment bytes are byte for byte what `si::policy` and `si::tables` give. On bus 6 that is
  with its monitor taken into account: its sixth display controller was on, 2720 by 1481 with 41
  blank lines, 461 µs at macOS's 241.5 MHz, so the memory clock could change. With the displays
  unknown the test would not pass. **S2d's probe of the displays needs the pixel clock** as well
  as the controllers' totals.
- A halt stops the controller's executing at once, all ten times.

**It adds, for S2c and S2d:**

- State table bytes 0 to 3 are `00 55 0b 02` (`0a` on bus 6): internal thermal protection; system
  flags `0x55` (battery-power pin, `GDDR5`, regulator-hot, regulator-hot on a configurable pin);
  the highest-voltage step; extra flags `0x02`.
- The regulator-hot pin is 6, from the `PowerPlay` field that otherwise is a back-bias time.
- The ultra-low-voltage state is a copy of the initial state, not zeros. The ACPI state's level has
  800 mV and no clocks.
- The enable halts, uploads and resumes once more and sends `StartFanControl` before it ends:
  probably the fan table, which this project has not planned. To settle in S2d.
- The display messages are `NoDisplay` on bus 2 and `HasDisplay` on bus 6, repeated.
- Bus 2 was also switched to a three-level 650 MHz state and back, probably for its video decoder
  (bus 6's failed to start, as always).

### 18.11 S2c: the clocks (2026-11-29)

**`si::clocks`.** The engine clock's loop words from `ComputeMemoryEnginePLL` and the memory
clock's from `ComputeMemoryClockParam` (both only calculate: the code refuses a divider table that
touches hardware), each starting from the clock registers as they were before power management;
spread spectrum from `ASIC_InternalSS_Info` (format 3; both clocks are spread on the D700, so the
Mac Pro thermal specification's "run without spread spectrum" does not apply here); the memory's
strobe mode, flags and delay-locked loops; and the 256-entry engine clock table.

**Checked against the trace:** the clock words, strobe byte and memory flags of every level of the
first state switch, and all 2048 bytes of the engine clock table, on both GPUs. Two deliberately
broken builds failed those tests.

### 18.12 S2c: whole levels and the state table (2026-11-29)

**`si::state`** lays out whole levels (activity thresholds and timers, clocks, voltages,
throttling, containment) and builds the **initial state table** (flags, voltages, limits, the
initial, ACPI and ultra-low-voltage states and the initial one again as the driver state) and each
**driver state** a switch uploads, with the display watermark threshold and the regulator-hot pin
that go in soft registers.

**Checked against the trace, on both GPUs:** all 3012 bytes of the state table as it stands when
power management has started, every byte of the first driver state switched to (four levels), and
both soft registers. Before the activity thresholds' formula was corrected (a missing factor of
100), the driver state's test failed at the first level.

**What the tests are given, not read:** the activity timers' clock (the clock pins are read by
code the trace does not cover; the machine's own timer words say the 27 MHz reference is used
as is) and the PCI Express speed (8 GT/s, as the capture's `pciconf` shows; `drmn` must read it
on the machine). The registers come from the trace's first reads.

**Left in S2c:** the memory arbitration timing table and memory register table (table 63 and the
video BIOS's memory register data), and the controller's power estimation tables (leakage, thermal
estimation, throttling configuration). With S2d, the switch sequence and the fan table question.

### 18.13 S2c: the memory arbitration timing sets (2026-11-29)

**`si::arbitration`.** A set is the memory controller's two timing registers, a refresh rate and a
burst time. The video BIOS's `DynamicMemorySettings` table **programs the live timing registers**
for a level's clocks, and the driver reads them back: building a set writes hardware. So the
arbiter first moves to its second set of registers (`switch_to_second_registers`), as the
reference does before any set. S2d must keep that order.

**Checked against the trace, on both GPUs:** the switch is the machine's five register writes; and
with the registers seeded as the GPU was and changed by the trace's writes, running the table for
the boot level (set 0) and the first switch's four levels (sets 3 to 6) gives every read-back the
machine saw and the bytes it uploaded. This tests `atom.rs` on a table that does real register
work.

**Left in S2c:** the memory register table (the video BIOS's per-clock memory settings, which each
level's register slot names), the thermal estimation table, the throttling configuration and the
1,024-byte leakage lookup. `si::state` still refuses a driver state until the caller declares the
memory tables in place.

### 18.14 S2c: the memory register table (2026-11-29)

**`si::memory_registers`.** From `VRAM_Info` 2.1, for the memory module `BIOS_SCRATCH_4` names
(2 on both GPUs): each listed register and its value per memory clock range, each paired with the
register the controller writes through while the memory runs slowly, plus the mode command
registers (upper halves from the live GPU) that `MC_SEQ_MISC1` and `MC_SEQ_RESERVE_M` bring along.
Only columns that differ between ranges are sent.

**Checked against the trace, on both GPUs:** the 14 copies to the shadow registers are the
machine's writes in order; the whole 1,348-byte table, the sequence-index soft register, and the
first switch's four sets match byte for byte.

**Left in S2c:** the thermal estimation table, the throttling configuration and the 1,024-byte
leakage lookup.

### 18.15 S2c finished: the estimation tables (2026-11-29)

**`si::estimation`** (and `si::fixed`, the 32.32 arithmetic of `drm_fixed.h`, MIT, ported with its
rounding and operand shifting): the thermal estimation filter's constants for Tahiti XT, and the
power estimate's configuration with the 16 by 32 leakage lookup, computed from the video BIOS's
leakage current and leakage voltage rows. The averaging window register is set first, as the
reference does, and its length read back.

**Checked against the trace, on both GPUs:** all 204 bytes of the thermal table, all 1,064 bytes of
the configuration table with its 512 leakage values (so the arithmetic is bit for bit), the window
register write and the ticks-per-microsecond soft register. Changing one leakage coefficient fails
the test.

**So every table the controller is given at power management's start and first switch is built and
matches the machine** (state table, engine clock table, memory timing sets, memory register table,
thermal and power estimate tables, soft registers named above). The fan table, if the extra upload
at the end of the enable is one (§18.10), is S2d's question.

**S2d** is the order everything happens in: the register programming around the tables (voltage
control, spread spectrum, thermal protection, timing and deep-sleep registers, the hardware
activity-counter configuration, whose constant lists are not yet ported), the controller's start,
the messages, the switch sequence, the read-only probe of the displays (with the pixel clock),
heat polling and `asmc`'s power limit. The trace holds every one of those writes and messages in
order.

**How S2d is to be built and tested.**

- One sequence, in `drivers/gpu/amd/amdgpu/src/si` over one hardware trait, so `drmn` and the test run the same
  code. Every step that can fail without the hardware runs before the first write. The controller's
  stopped, running and halted states become types; uploads and timing sets only when it is not
  running.
- The test replays the trace in lockstep: each access the driver makes must be the trace's next
  line (reads are served its values, writes must equal them). The exceptions are listed: the
  muted firmware words; the video BIOS tables' own accesses, run against a register map with the
  read-backs checked; and reads made by files the trace did not cover.
- **A matching replay is not proof of safety on AbyssBSD.** The trace starts from the state the
  fork's driver left after its other blocks started (only the two power management files were
  traced). So `drmn`'s read-only attach logs every register S2 reads, and on the first AbyssBSD
  boot that log is compared with the trace's first lines before the hardware path is ever
  triggered. The interrupt controller's enable is logged too: the enable unmasks thermal alerts,
  and these GPUs have no interrupt vector (S4), so heat is polled.
- **The power limit and shutdown paths have nothing from the machine.** Without a second capture
  (the fork's forced-level control toggled with logging on, and a reboot with its log streamed
  off the machine; neither needs a load), they are tested against the model only and marked
  unverified.
- The display probe needs the pixel clock, which the display controllers' registers do not hold:
  to settle, with the method's error stated, since the monitor's blank is 11 µs over the limit.

### 18.16 S2d: starting and switching, replayed (2026-11-29)

**`si::dpm`** is the sequence: `set_up`; `Design::prepare` (everything that can fail without the
hardware); `enable` (voltage control, the memory register table, timers and gaps, the controller's
firmware, every table, the counters, the delays, the controller's start, throttling and the thermal
controller with the GPU's fan table); `tell_displays`; `switch` to a planned state; `allow` its
levels; `renew_thermal_range`. `si::activity`, the counter configuration, is generated from the
reference.

**Checked in lockstep (`si::replay_tests`), both GPUs, to the end of the trace:** every register
access is the machine's next one; reads are served what the machine read, writes must match. That
covers the start, the first switch, the level setting, the one renewal of the thermal range, every
display update, and on bus 2 two later switches with the activity accounting already on. The first
of those is to the video decoder's state (see 18.19). Not checked:

- the reference's probe of the memory before power management (each GPU's first five lines). It
  includes one write, of `MC_SEQ_IO_DEBUG_INDEX`, which this driver does not make;
- the logging patch's snapshot; the muted firmware words (compared with the file instead); each
  GPU's last read, whose repeat count the logger never wrote; two reads by another thread's sensor
  query (`0x1e6` and `0x1c5`, read nowhere else);
- the video BIOS timing table's own accesses. They run on a register file whose read-backs are
  checked. The running controller also changes the burst time (`0xa02`), so the file is reseeded
  before the later switch.

The test is also told the chip revision, the two clock pin registers behind the timer clock (not
logged; read as 0) and the displays at each step. For bus 6's monitor it is told controller 0. The
second boot's switch with the monitor on writes that index to the controller (18.20).

**Branches the machine never took (`si::dpm_tests`, against the controller model):** the first
revision's sleep divider, a fan with no maximum duty, the wrong memory module, a controller already
running, moving the slow clock off a dark controller, and refused messages. As in the reference, a
refused display notice or disable passes, and a refused long-term average is given up. A refused
enable stops the switch. No test covers a board without engine spread spectrum or without a
regulator-hot pin.

**With displays on,** a switch also tells the controller the first one's index (18.20).

**What the replay showed that the table tests did not:** the state table goes up with its power
limits zero, which follow on their own; the controller's header words are read in another order;
a halt first checks the controller runs; the memory's sequencer and stutter registers are read
only for the levels that need them.

**Left in S2d:** shutdown (disable), heat (the platform limit and the GPU's temperature) and the
second capture of both, the display probe and its pixel clock, and `drmn`: the read-only log to
compare first, the trigger, and the sleepable lock that gives each GPU's controller one owner.
Nothing has run on a GPU.

### 18.17 S2d: the read-only survey (2026-11-29)

At attach, on a GPU the firmware initialised, `drmn` now logs the registers power management starts
from (`si::survey`), as `si survey <bus>: <register>=<value> ...` lines, then the revision, the
memory module and the memory type it reads from them. It writes nothing. A test checks that the
survey covers every register the reference read before its power management started, except
`MC_SEQ_IO_DEBUG_DATA`. That one, like the PCI Express port register, needs an index written first.
The survey also reads three registers the trace did not log: the timer clock's two pin registers
and the revision strap.

**On the first boot, from power off** (18.25), save the kernel messages to a file and compare,
before any run. (The comparison takes each GPU's first survey and golden preview in the file,
attach's, so what a later run logs does not disturb it.)

```sh
AMDGPU_SI_CAPTURE_DIR=<capture>/freebsd AMDGPU_SI_SURVEY_LOG=<messages> \
    cargo test -p amdgpu a_logged_survey -- --nocapture
```

It fails with every register that differs from the reference's first read, and prints those the
trace never read. A difference is not necessarily a fault. The reference read after its own driver
had set up the GPU's other blocks (memory controller, display), and AbyssBSD leaves them as the
firmware did. Each one has to be explained before the trigger is used. The comparison has run only
on logs made from the trace, one matching and one with a register changed.

### 18.18 S2d: the second boot, and a fan correction (2026-11-29)

A second cold boot's trace (`<capture>/freebsd2`) replays on both GPUs through its load, with the
same sequence of steps. It needed one more exception: one message's
second read of the answer is missing where the sensor thread's reads interrupted it (a logger race,
inferred). The VFCT comparison needs the first capture's `acpi/` directory.

**Corrected:** with a maximum fan duty of zero, the reference loads no fan table, sends no
`StartFanControl` and leaves the fan's mode alone. It also ignores a refusal of that message. The
first version started fan control regardless, and its test asserted that.

The shutdown path was not captured, so disable can only be tested against the model. The
platform-limit toggle is replayed (18.20).

**Before the trigger,** besides what 18.16 leaves:

- list from the reference's source what its other blocks do before its power management starts
  (golden registers, the memory controller's microcode, the interrupt controller's thermal
  enable), and do each one or say why not. The survey cannot show these: it reads only what power
  management reads.

### 18.19 S2d: the skipped switch (2026-11-29)

The switch the replay skipped, bus 2's second, is to the **video decoder's state**. This was the
video BIOS's state 2, of class `0x400` (`ATOM_PPLIB_CLASSIFICATION_UVDSTATE`). A state with video
clocks switches neither the engine's nor the memory's clock between levels, so the reference runs all
its levels as the top one: three at 650 MHz and 1370 MHz, 893 mV. With those levels the whole switch
and its level setting replay on both boots; with the state's levels unadjusted, the replay fails
inside it. The replay makes the levels itself. Planning for video, and the decoder's own clocks
(which the logging patch did not trace), are S5.

### 18.20 S2d: the power limit, and a switch with the monitor on (2026-11-29)

The second boot's longer trace replays to its end on both GPUs: the load, then the Mac's platform
power limit put on and taken off. Each is a display update and a switch. With the limit on, the plan
is the battery state with only its lowest level allowed, as the fork's change asks (this BIOS has
no thermal state). With it off, all four levels are allowed again. On bus 6 both switches have the
monitor on (its blank 461 µs, long enough to change the memory clock in).

**A reference bug, followed as it behaves.** With a display on, `si_upload_smc_data` means to give
the controller the first display's index and two watermarks. It writes the index, then compares
`si_write_smc_soft_register`'s result with `PPSMC_Result_OK` (1). The helper returns 0 for success,
so it returns early, and the watermarks are never written. The trace shows only the index write,
and the driver writes only the index. So a switch with displays on needs no watermarks from a
display driver, and the refusal 18.16 described is gone. Without the index write, the replay fails
at it.

What reads the limit (`asmc`'s `platform_limit`) and calls this is still to be wired.

### 18.21 S2d: when to switch (2026-11-29)

There is **one call for each thing that can change:** `Design::displays_changed`,
`platform_limit_changed` and `gpu_heat_changed`. The library keeps the last displays and heat, as
the reference keeps `thermal_active`, so a change of displays during a power limit does not lift
the limit, and neither source of heat clears the other. (The first version took both at once,
`update(heads, heat)`, which left each caller to remember the other's.) `switch`, `allow` and
`tell_displays` are not public, so `drmn` cannot call them. On each change, as the reference does
(`amdgpu_dpm_change_power_state_locked`), the library:

1. plans the levels (first, so that a plan that cannot be made sends nothing);
2. always tells the controller of the displays;
3. compares the planned levels (clocks, voltages, link speed) with the running ones
   (`si_check_state_equal`). If they are equal it sends nothing more, not even the level setting;
4. else switches, then allows all the levels, or only the lowest when hot.

The first update after `enable` always switches. Two differences from the reference: after a failed
switch or level setting the running levels count as unknown, so the next update tries again (the
reference takes the new state to be running); and the video clocks are not compared, since nothing
here plans a video state before S5.

**`Heads`** is now the controllers that are on, a bit each, and the first one's blank. The count
comes from the bits, so the two cannot disagree. A controller belongs in it only with a mode set,
which gives it a blank and gives the reference a line time. That settles the reference's other early
return in `si_upload_smc_data` (a line time of 0).

**The replay now checks the decision.** It says only what changed, and every switch made or left out
in both captures is the library's: 43, 8 and 131 updates on the two GPUs that must not switch, and
the switches at the start, after the video state, and on each change of the power limit. The video
state itself is still applied by the test. With every update switching, the replay fails. A
comparison of only the level count passes the replay, because every change of state in the captures
also changes the count; `si::dpm_tests` catches it (a short blank keeps four levels and changes
them).

**For `drmn`,** in the reference's order: after `enable`, say the displays, which makes the first
switch; then a power limit that is already on, as the fork applies it when its hardware
initialisation ends (`si_dpm_hw_init`); then call `renew_thermal_range` once (`si_dpm_late_init`).
A limit said first would make the first switch go from the boot state straight to the limited one,
which neither capture does. (An earlier version of this note had that order.)

**Open, before any run on the GPU with the monitor:** `Heads` cannot say that the displays are
unknown, so the policy's `Displays::Unknown` is not reachable from these calls. Until the display
probe exists, `drmn` cannot describe the firmware's picture on bus 6, and saying "none" would let
the memory clock change under it. Either the probe comes first or the calls take an explicit
unknown. Bus 2, with no display, does not depend on it.

### 18.22 S2d: what the reference sets up before power management starts (2026-11-29)

From the source (`e90c912900`; `amdgpu_device.c`, `si.c`, `gmc_v6_0.c`, `si_ih.c`, `gfx_v6_0.c`,
`si_dma.c`, `si_dpm.c`, all MIT). Tahiti's blocks are, in order: common, memory controller,
interrupt handler, graphics, DMA, power management, display, video. `amdgpu_device_ip_init` first
runs every block's software setup, with the common and memory controller blocks' hardware setup
inside that loop. Then come the interrupt handler's hardware setup, a firmware step that does
nothing here (power management has no `load_firmware`), and the rest in list order. So before
`si_dpm_hw_init` the reference has run what is below. The logging patch traced only power
management, so none of it is in the trace.

| Step | What it does | Decision |
|---|---|---|
| Device setup | `asic_init` only if the memory size reads 0; no reset (`si_need_reset_on_init` is false) | **Skip**, as the reference does on the Mac. An unposted GPU is already refused. |
| Before the blocks: `amdgpu_atombios_scratch_regs_init` | writes `BIOS_SCRATCH_2` and `6`: backlight and display switching flags for the video BIOS | **Skip.** The BIOS tables run here read neither (the lockstep's register file for the timing table holds `0x5cd`, `0x9dd`, `0x9de` and `0xa02` only, and the leakage table reads only its register). Before the third capture's window. |
| Common: revision | read from `CC_DRM_ID_STRAPS` | **Do:** `drmn` gives `Design` the surveyed revision. |
| Common: `si_fix_pci_max_read_req_size` | PCIe read request size | **Skip:** DMA only; bus mastering stays off. |
| Common: golden registers | four tables, 170 register patches (36 general, 7 run list, 126 clock gating, 1 more) | **Done:** `si::golden` (18.23). |
| Common: `si_pcie_gen3_enable` | retrains the link; returns early at 8 GT/s | **Skip, and require 8 GT/s.** On the Mac it touched no register (18.24). |
| Common: `si_program_aspm` | PCIe link power saving, with some clock settings | **Skip.** On the Mac it touched no register (18.24). |
| Memory controller: `mc_program`, `gart_enable` | CPU and GPU address maps, VGA, translation tables | **Skip** until S4. |
| Memory controller: `mc_load_microcode` | loads its engine's firmware and waits for memory training, only if the engine is not running | **Done:** `si::memory_engine` (18.25). |
| Power management's software setup | `si_dpm_init`: the trace's lines 1 to 5, a check that matters only to device `0x6819`; the link's speed | **Skip** the check. The speed comes from the PCIe capability's link status, a plain read. |
| Interrupt handler | interrupt ring, bus mastering, interrupts on | **Skip:** heat is polled (S4 adds interrupts). With bus mastering off the GPU cannot write a ring. `EnableThermalInterrupt` is still sent, as traced. |
| Graphics: `constants_init`, command processor | tiling and shader setup, rings | **Skip** until S4. |
| Graphics: run list controller (`rlc.resume`) | stops and resets it, writes two GPU memory addresses, loads `tahiti_rlc.bin`, starts it | **Skip** until S4 (see below). |
| DMA | its rings | **Skip** until S4. |
| `si_dpm_setup_asic` | clock registers, `STATIC_PM_EN` (trace lines 6 to 22) | **Done:** `dpm::set_up`. |

After `si_dpm_hw_init` come the display and video blocks and each block's late setup, including
power management's own `renew_thermal_range`, which is done. None of the rest comes first.

**Evidence for the skips** is the third capture's, in 18.24. (A first version compared the setup
functions' register names with the power management trace, which could not see computed addresses
or indirect spaces.)

**The run list controller is not needed to start (corrected).** An earlier version of this section
tied it to the golden tables and required porting it. That was wrong. It rested on the MIT `radeon`
driver's comment "DPM requires the RLC" (`radeon_pm.c`), which only checks that the controller's
firmware file is there. The order `radeon` runs in says otherwise. `si_init` writes the golden
registers, then calls `radeon_pm_init`, which for dynamic power management runs `si_dpm_setup_asic`
and enables it there and then (`radeon_pm_init_dpm`). Only afterwards does `si_startup` load the run
list controller. Neither `radeon`'s Southern Islands power management nor amdgpu's `si_dpm.c` uses
the controller. (`r600_dpm.c` has a function that asks it something; the Southern Islands code does
not call it.) So `radeon` starts power management on these chips with the golden values set and the
controller as the firmware left it. amdgpu's order, with the controller already running, is the one
the captures come from. So this driver follows `radeon` on this point, and loading the controller
waits for S4, with the GPU memory its two buffers need. `radeon` also loads the memory
controller's firmware inside `si_dpm_setup_asic`, which keeps the memory engine's check below.

**The link** and **the memory engine** are settled by the third capture (18.24): the firmware
leaves the link at 8 GT/s and the engine stopped.

**What the survey now shows** (read-only, added for this): the memory engine and its training
(`0xa32`, `0xa3a`), the run list controller (`0x30c0`), the interrupt ring (`0xf80`),
`MISC_CLK_CNTL`, `CB_CGTT_SCLK_CTRL` (`0x100` if the firmware already applied that clock gating
value; one register of 126, so not proof of the table) and the link's speed. The reference read the
first four as part of the steps above, and none has been read on the Mac under AbyssBSD.

**So the trigger needs** (as 18.24 settles it): read-only checks first (the link at 8 GT/s, the
interrupt ring off, no all-ones reads); then the golden settings; then the memory engine's firmware
loaded, and the engine required to run with its training done; then `set_up`.

### 18.23 S2d: the golden settings (2026-11-29)

`si::golden` writes Tahiti's four tables in the reference's order
(`si_init_golden_registers`). `si::golden_tables` is generated from `si.c`. An entry that clears
every bit writes the register without reading it. Any other entry reads, clears its bits and sets
its value, **unmasked**, as the reference does for chips of this age: two entries of the general
table set bits they do not clear. `apply` is to be called before `dpm::set_up`. Nothing calls it
yet.

**Checked:**

- the names resolve as `radeon`'s copy of the tables gives them in raw addresses. The 126 clock
  gating entries and the one-entry table are identical to `radeon`'s, in order. In the other two
  tables the differences are entries only amdgpu has (one general register, four more of the
  virtual memory block's, and `GB_ADDR_CONFIG`) and four wider or narrower masks on the same
  registers and values. This driver takes amdgpu's;
- on a model register file, the rule, the order and the unit selection (`GRBM_GFX_INDEX`) left
  reaching every unit;
- of the tables' registers the trace reads one, `CB_CGTT_SCLK_CTRL`, and it held the table's value
  on both GPUs.

**No capture covers the writes themselves,** so they are the one part of the start not compared with
the machine. A capture logging every register access from the common block's hardware
initialisation would cover them, and would show the memory engine as the firmware left it. It needs
another cold boot with an extended logging patch.

**Order within a table** matters for the unit selection and for two PCI Express index pairs: in
the general table (entries 18 and 19) and in the clock gating table (111 and 112), the index
(`0xc`) is written, then part of the data register (`0xd`) is changed.

**At attach,** `drmn` logs which of the settings the firmware has not made, for 41 entries: those
that change part of a register, less the two on the PCI Express data register. The reference reads
those registers early, with the GPU as the firmware left it but for the entries before them. It
never reads the registers it writes whole, most of the clock gating table, and nothing shows that
reading them is safe. A read of the data register without its index would report on whatever the
firmware left the index at. (The first version previewed those two as well, and said the reference
read all of them as the firmware left them.)

**For the trigger:** the read-only checks (18.22) come before `golden::apply`'s first write, as
`prepare` comes before `enable`'s. Golden values set with the run list controller not loaded is a
state only `radeon`'s order vouches for: both captures were made with the controller running.

### 18.24 The third capture: what comes before power management (2026-11-29)

`<capture>/freebsd3` is a third cold boot with `si-smclog-v3.patch`. It adds `SMCEARLY` lines for
the common, memory controller, interrupt, graphics and DMA blocks' setup, with the microcode
uploads left out, and a read of the GPU **before the reference writes anything**. Neither log has a
gap. Its power management lines are as before: **all the Southern Islands tests pass on this third
boot unchanged.**

**What the firmware leaves, both GPUs** (`si::early_tests`):

- **the memory engine stopped and untrained** (`MC_SEQ_SUP_CNTL` 0, `MC_SEQ_TRAIN_WAKEUP_CNTL`
  `0xe0`). The reference loads `tahiti_mc.bin`, starts the engine, and then reads both channels'
  training done (`0xc00000e0`). So requiring a running engine, as 18.22 had it, would always have
  refused;
- the run list controller and the interrupt ring off;
- the link at 8 GT/s: the port register at the snapshot, and `pciconf` before the load. (18.22
  inferred this. The patch's `l 12 0` lines are not a hardware value: the FreeBSD kernel's
  `pcie_capability_read_word` refuses that offset and returns 0.)
- `CB_CGTT_SCLK_CTRL` already `0x100`. But of the 41 golden entries `drmn` previews, the firmware
  had made only 9 on bus 2 and 10 on bus 6, so the first boot should report about 32 not yet made;
- on bus 6, the firmware's picture on display controller 5;
- chip revision 1, and clock pins that leave the timers on the video BIOS's reference clock: what
  the power management replay had to be told (18.16) is now measured.

**The golden settings replay the machine in lockstep** on both GPUs: all 170, in order, reads and
writes. With the set bits masked to the cleared ones, as newer chips do it, the replay fails. This
closes the gap 18.23 left.

**Next: port `gmc_v6_0_mc_load_microcode`.** It is needed before power management, and radeon's
order shows it needs no memory map set first: `si_dpm_setup_asic` loads it before `si_startup`
programs the memory controller. The capture covers its register writes but for the muted upload,
which can be checked against the firmware file. **What this capture cannot say:** the reference
ran `gmc_v6_0_mc_program` (which turns VGA access off) before the load, with the firmware's picture
up on bus 6, and radeon's order does not. Whether memory training disturbs that picture is not in a
register log. The first run is on bus 2, with no display.

**What the skips leave out, measured.** Between the last golden write and the memory controller's
setup, the log has no PCIe port access at all. `si_pcie_gen3_enable` reads the port before it
changes anything, and `si_program_aspm` right after its first check, so **neither touched the GPU**.
Which early return each took is not in a register log. (At 8 GT/s, as this link is, the gen 3
function returns after one port read in any case.) And of the registers the early setup writes,
less the golden settings and the memory engine's loading (343 on each GPU, through the memory
controller, interrupt, graphics and DMA setup), **power management reads or writes none**. A
register in common is not the only way to depend on a step: the memory engine is one such step.
Nothing writes the clock pins.

**The first-boot comparison** (18.17) now uses this capture where it can, so run it with
`AMDGPU_SI_CAPTURE_DIR=<capture>/freebsd3`: the survey against what the firmware left, and `drmn`'s
golden preview lines, now `si golden <bus>: <register> <now> <would be>`, against the list the
capture gives (32 on bus 2, 31 on bus 6), line for line. It has run only on logs made from the
capture, one matching and one lacking a preview line.

### 18.25 S2d: the memory engine's loader (2026-11-29)

`si::memory_engine::load` is `gmc_v6_0_mc_load_microcode`. If the engine is not running, it resets
it, writes the file's 36 register settings and its 7,808 microcode words, starts it, and waits up
to 100 ms for each channel's training. If it is running, nothing is loaded, as in the reference.
Nothing calls it yet.

**Stricter than the reference.** Loading retrains the memory, and nothing undoes that, so every
refusal comes before the first write: memory that takes another file (`MC_SEQ_MISC0`'s top byte
`0x58`, which takes `si58_mc.bin`; the Mac's is `0x50`) and registers that read all ones. A running
engine must report its training done. A training that does not finish is an error, where the
reference does not look, so power management does not start on untrained memory.

**Checked:**

- **against the machine, in lockstep** (`si::early_tests`, the third capture), both GPUs: every
  access from the engine's control read to the second channel's training, and the reference's next
  access is the one after. The microcode words were left out of the log;
- **the words,** against a sum made with `od` from the file's bytes at the header's offset and
  length, apart from this code's reading of the file. A dropped word fails it. Waiting for one
  channel only fails the lockstep;
- **on a model,** the branches the machine did not take: an engine already running (trained or
  not), the other memory kind, no answer, and training that never ends.

**Not checked by any of it:** what training does to a picture being scanned out. The reference also
loads this with the firmware's picture up on the Mac's second GPU, but after
`gmc_v6_0_mc_program` has turned VGA access off, which this driver does not do. `radeon`'s order
loads it first. The first run is on the GPU with no display.

**The start's order, for the trigger:** the read-only checks (18.22), `golden::apply`,
`memory_engine::load`, `dpm::set_up`, `Design::prepare`, `enable`, then the changes (18.21). (An
earlier version of this paragraph said `prepare` could come before the first write. It cannot: it
needs the clock registers that `set_up` reads.)

**The trigger** (18.27) settles what this section had left open: the early refusals, both
interrupt enables, one function for the order, powering off first, and the way back.

### 18.26 S2d: shutting power management down (2026-11-29)

**`Design::disable(hw, running)`** is `si_dpm_disable`, which `radeon`'s copy makes the same calls
as, in the same order. If the controller is not running, it does nothing. Otherwise:

1. the fan's own mode and minimum are put back (kept from the start), and `StopFanControl` is sent,
   on any board with a fan (the Mac's: the video BIOS's no-fan bit is clear);
2. voltage response is cleared, thermal protection turned off, power containment turned off, and
   activity accounting too if a switch had turned it on;
3. spread spectrum is turned off, whether it was on or not, then the protection bit is set again and
   power management's own bit cleared;
4. `ResetToDefaults` is sent, and the controller is reset and its clock stopped;
5. the memory arbiter goes back to its first registers, from whichever set the stopped controller's
   table names. `arbitration::copy_and_switch` now serves both directions, so the lockstep replay
   of the start checks it from the first set to the second.

**Every step is tried** whatever failed before, and the failures are returned afterwards, so a
controller that refuses or does not answer is still stopped. (The reference ignores every result
here.) `running` is `None` after a start that failed, which returns none: what needs it is left out.
The reference does not shut down after a failed start at all. (`enable` and `switch` stay as
strict as before.)

**One failed start it cannot clean up:** one that fails after the arbiter has moved to its second
registers but before the controller starts. `disable` finds no controller running and does nothing.
The second registers hold copies of the first's timings, so the memory runs as before.

**Checked on the model only** (`si::disable_tests`): the order of register writes, messages, the
reset and the clock's stop, read from the reference; each changed register's bits; a start again afterwards; every message refused, and all of them silent;
after a failed start; each arbiter set and an unknown one; a controller not running; a fan of no
duty, and no fan. With shutdown giving up at the first failure, the refusal tests fail. **No
capture has a shutdown,** and `StopFanControl` (`0x5c`) and `ResetToDefaults` (`0x84`) have their
numbers from `ppsmc.h` alone. A measured check would need a logging patch that calls the
reference's disable and enable again on the GPU with no display.

**It does not restore the firmware's state.** After a start, one switch and a shutdown on the
model, these registers hold other values than before (`what_a_shutdown_leaves_changed`): the deep
sleep clock (`0x18b`, `0x19c`), the thermal controller's source, trip points and interrupt masks
(`0x1c0`, `0x1c2`), the fan's tachometer settings (`0x1d7`, `0x1dc`), power management's control
and its timers (`0x1e0`, `0x1e1`, `0x1f0` to `0x1ff`, `0x201`, `0x203`), the display gaps
(`0x20a`), the last message's argument and the estimate's window (`0x221`, `0x22e`), and the
arbiter's clock gating and request (`0x96f`, `0x9fa`). The model starts every register at zero, so
a copy of zeros does not show: the memory register shadows and the second arbiter set are written
too. The golden settings and the memory engine, running and trained, stay. As the reference leaves
it, thermal protection is off, which is also how the firmware had it (the trace's first read of
`0x1e0` is `0x404`).

**So power off after a run, and before one.** Shutdown stops the controller, which lets the
reference's driver start power management again after a restart, as far as its own check goes.
Nothing shows that a start from this state behaves as one from power off, and every capture began
powered off. And a hang or a panic runs no shutdown at all.

**Wired** by the trigger (18.27). `disable` acts on any running controller, including one this
driver never started (the FreeBSD stick's, after a warm restart), so `stop` calls it only where a
trigger run left power management running. The trigger does not stop anyone else's: it refuses.
(Shutdown skips device nodes the kernel adopted; it adopts only its own, such as `nexus`, never
`drmn`'s.)

### 18.27 S2d: the trigger (2026-11-29)

**`si::bring_up`** holds the whole start: its checks, its order and its lifecycle. `drmn`
(its `amd/si/power.rs`) adds only the registers, the files and three sysctls under each D700's
node. None of it runs at attach, which still writes nothing. A run is made on its own kernel thread and logs
each step before making it.

| sysctl `dev.drmn.N.` | |
|---|---|
| `si_power` (write; needs `hw.drmn.debug`, on by default) | `0`: the checks alone. `1` to `5`: the checks, then the steps up to that one: golden settings, memory engine, set up, enable, first switch |
| `si_allow_display` (write 1 or 0) | whether a run may be made on a GPU showing a picture (18.28); 0 unless written |
| `si_shutdown` (write 1) | `Design::disable`, if a run left power management running |
| `si_state` (read) | where this GPU has got to |

**The checks,** all before the first write. The only write is the power controller's index
register, which asking whether the controller runs takes:

- initialised by the firmware; GDDR5; no register read as all ones;
- **as at power on:** the memory engine stopped and the run list controller off, as the third
  capture read them before the reference wrote anything. A warm reboot of AbyssBSD forgets that a
  run was made, but leaves the memory engine running;
- the link at 8 GT/s, from the PCIe capability;
- both interrupt enables off;
- **no display controller on** (bit 0 or bit 16 of `CRTC_CONTROL`), unless `si_allow_display`
  says so. The displays are probed and logged first (18.28), so the checks alone measure the GPU
  with the monitor (bus 6) while refusing it. The refusal keeps the memory retraining off a live
  picture;
- the memory engine's own checks (`memory_engine::check`);
- no power controller running: the trigger never stops one it did not start;
- the video BIOS read. Its leakage table runs against registers that give the leakage register and
  nothing else (`si::leakage_access`); both of the Mac's ROMs stay within that;
- both firmware files parse, and everything power management prepares can be prepared, from a
  first read of the clock registers. `set_up` reads them again, and a run logs it if they differ.

**One run that writes per power-on.** After a refusal nothing has been written and another try is
allowed. After a run, a failure or a shutdown, the lifecycle refuses another until the kernel
restarts, and after a warm restart the "as at power on" check does, once the memory engine was
loaded. (A run stopped after the golden settings alone leaves no engine running, so a warm restart
is not refused then: **power off** is still the rule.) A failure from
`enable` on shuts the controller down. `drmn`'s `stop` (shutdown, reboot, detach) waits for a run in progress (18.28) and shuts down what
one left running.

**Checked on the host:**

- on the controller model (`si::bring_up_tests`): every refusal writes only the index register and
  leaves the GPU untouched; the checks alone can be repeated; a whole run is the steps in order,
  once; each stop point; failures at the memory engine, `enable` and the first switch leave the
  controller stopped;
- **against the machine,** bus 6's GPU through the one function: the golden settings, the memory
  engine's loading, then power management's start, first switch and thermal range, each from its log
  and each log's part used to its end. Without the golden step, with one entry short, or without the
  thermal range, the test fails. Its display is presented to the checks as off, which the real
  checks would refuse. Bus 2's trace renews the range later, after the video switch, so the function
  does not replay it. The checks' own reads are served from what the machine first read.

**Not checked anywhere:** `drmn`'s `amd/si/power.rs` (nothing in QEMU has a D700); that each
step's log line is on the screen before a hang; a first run on bus 2, whose first switch matches the machine's only up
to the thermal range.

**On the machine (2026-12-23, `f755f348`), all five steps on bus 2** ([MACPRO.md](MACPRO.md) MP4), `kldload amdgpu` by hand from a
cold boot:

- both GPUs attach; the survey agrees with the captures wherever they read the register; both memory engines are stopped, both
  links at 8 GT/s;
- the checks alone: bus 2 (`drmn0`) passes, bus 6 (`drmn1`) reports controller 5 with a blank of **461 µs**, then refuses with
  `DisplaysOn(32)`;
- **step 1 on bus 2** finished, and 40 of the 41 previewed settings read back. The other is no fault: `0x52c`
  (`VM_PRT_APERTURE0_LOW_ADDR`) holds 28 bits and the reference writes 32, so it is always listed;
- the machine idled for a minute after it without trouble, then was powered off.
- **steps 1 to 4 on bus 2**, on the next cold boot: the memory engine loaded and trained, power management enabled, level 0 and
  57 °C read from the GPU, and `si_shutdown` ended in `shut down` without a failure. It ran for about ten seconds, too short to
  say anything of heat. Of the previewed settings `a293` and `23a2` read differently from the boot before, at power on: they are
  taken for whatever the registers wake up with, and the golden settings write both.
- **all five steps on bus 2**, on the third cold boot: level 0, 49 °C, and the watching began. 25 minutes later, under a
  processor load, `asmc` reported the Mac's power limit, and the watching switched to the low state (`state: 4, low_only`), back
  when it lifted for half a minute, and to the low state again. Every switch succeeded. What it did for the machine's heat is in
  MACPRO.md MP4.

The stick also needs `tahiti_smc.bin` and `tahiti_mc.bin` (AMD's firmware, not in this repository)
in `/lib/firmware/amdgpu/`. Heat and the Mac's power limit are watched (18.28). None of that has run on hardware, so **the
first runs are made on an idle machine.**

**What a run logs.** Each step is named and then waited on for a second before it is made: the
saved log buffer and serial port are written as a line is printed, but the screen's terminal draws
later. (That a line is on the screen by then has not been tested on hardware.) A run that wrote
logs the attach's reads again at its end: the survey, the golden preview (after step 1 it should
list `0x52c` alone of the 41; anything else listed is a finding) and the link. If power management runs, it also
logs the **current power level and temperature** (`0x1e6` bits 4 to 7; `0x1c5` bits 9 to 17, in
degrees). That is the check of step 5 beyond the messages' answers: at idle, with the first switch
made, the reference's GPUs read level 0. If the clock registers `set_up` reads differ from the
checks' reading, the run logs `ClocksChanged` and uses the later ones; a difference in the first
boot's survey in those registers (`0x180` to `0x189`, `0xae8` to `0xaf4`) would show first.

**Step 1 stays where no reference does.** `radeon` goes from the golden settings to starting power
management in milliseconds, with the run list controller off. A run stopped after step 1 is the
first time anything stays in that state.

**The firmware** is `tahiti_smc.bin` (SHA-256
`6fa1ebd7df9eabfe5764e3f4f1791bfb87a0c9ba970698680bf276b71e5cfa51`) and `tahiti_mc.bin`
(`d33b357cce7af8eabea0fa22197131e7a337fd4201a8cff96ad288cd882af533`), from FreeBSD's
`drm-kmod-firmware` (itself from linux-firmware), as the fork on this machine uses them.

**The first run** (once MP4 is done):

1. Power off. Boot AbyssBSD from the stick, and pass the survey comparison on the saved messages
   (18.17, 18.24).
2. `sysctl dev.drmn.0.si_power=0`, and the same for `drmn.1`. The GPU with the monitor must say
   what its display is (`Displays`, expected: controller 5, a bit mask of `32`, and a blank of
   about 461 µs) and then refuse with `DisplaysOn`; the other must pass with `Checked`. Any other
   refusal, or another blank, stops here.
3. On the GPU without a display, one run per power-on, each from power off, until one finishes:
   `si_power=1` (golden), then `2` (memory engine), `3`, `4`, and `5` (first switch). Save the
   messages after each. With `5`, the log says the watching has begun; at idle it should then say
   nothing more.
4. After step 4 or 5, `sysctl dev.drmn.N.si_shutdown=1`, and check `si_state`.
5. Power off. Do not warm-boot into FreeBSD or macOS after a run.

### 18.28 S2d: heat, the Mac's power limit and the displays (2026-11-29)

**Watching** (`si::thermal`, `Power::supervise`). The reference reacts to the GPU's two thermal
interrupts and, with the fork's change, to the Mac's limit. Nothing here handles the GPU's
interrupts, so `drmn` runs a thread per running GPU that looks **every second**. `asmc`'s listener
only wakes it, and the thread reads `asmc::platform_limit()` itself. `asmc` calls the listener
without a context that could switch anything, and its first call, made at registering, may arrive
after a later change's.

The rule is the reference's (`amdgpu_dpm_thermal_work_handler`, the trip points of
`si_thermal_set_temperature_range`):

- hot from **120 °C** until below **90 °C**;
- the same handler runs when the limit changes, and takes the temperature alone: at 90 °C or more
  is hot, so **a limit lifted from a warm GPU leaves it held back** until it cools;
- a sensor that reads all ones is taken for hot.

Only what changes is said to power management, the GPU's heat before the limit, so that lifting
the limit from a warm GPU does not for a moment allow every level. A limit already on is applied at
the first look after the first switch, as `si_dpm_hw_init` does. A switch that fails while watching
shuts power management down (`Abandoned`): it may leave the controller halted. A run stopped after
`enable` is not watched. `Power::start` says whether the call began something to watch, and `drmn`
keeps one watcher: a later write to `si_power`, refused, starts no second. (The first version did.) **Slower than the reference:** up to a second for heat, where it has an
interrupt. The limit arrives as soon as `asmc` says it. The controller's own thermal protection is
set up either way.

**The display probe** (`si::display`) reads only. It gives the controllers that are on and the
first one's vertical blank. The reference takes the blank from the mode it set. Nothing here set
the mode, and the pixel clock is in none of the display controller's registers, so **the frames
are timed:** the blank is its lines' share of a frame. Two runs of eight frames each are timed, the
shorter is taken and rounded down, and they must agree to 0.5 %. A thread kept from looking can
then only make the answer short or lost, never long. (With one run only, a stall of 20 ms gave
471 µs for 461.) A blank that cannot be measured is **0**, which the policy treats as too short to
change the memory clock in: every level then runs the top memory clock, so it never changes between
them. On the Mac's second GPU as the third capture's snapshot read it
(2560 by 1440 in 1481 lines, at the 59.95 frames a second of a 241.5 MHz clock, which no register
read gives), it finds controller 5 and **461 µs**, the reference's figure. That is 11 µs over the
450 µs that decides whether the memory's clock may change, so **the first boot's `si_power=0` run
should be compared with it.**

**Runs on a GPU with a picture** are an opt-in (`si_allow_display`). With one, the start follows
the machine's trace: the first switch with no display, the thermal range, then the displays found
(on bus 6 the trace's later monitor update). **What the last of those does depends on the blank.**
At 461 µs the levels do not change, so the controller is only told of the display. At 0 (not
measured) they do: one more switch, to levels that all run the top memory clock, which raises the
memory's clock once **while the picture shows**. (The first switch, with no display said, is as
traced either way.) **Still unverified, and the reason it is off:** the
memory engine's loading retrains the memory under the live picture, which the reference did on this
machine only after turning VGA access off. The firmware's picture is also on controller 5, while
the reference had moved it to controller 0 by its first switch, so the slow clock's selection is
written here where it was not traced (the model covers that write).

**`stop` no longer skips a shutdown.** It ends the watching, waits for whoever has the state (up
to 30 s), then shuts down. `si_state` reads the words last put back and takes nothing.

**Checked:** the heat rule and the watching on the host (what is sent for each change, nothing
when nothing changes, the order, a failed switch); the Mac's power limit toggle of the second
capture, on both GPUs, now through the watching, with its temperature read answered at 55 °C; the
probe against the reference's formula and against stalls. Said at every look, the replay and the
model test fail; said in the other order, or with warm not hot at a change, the model test does.
**Not checked:** `drmn`'s thread, listener and `stop` wait, and anything on hardware.

**The controller's lifecycle** is checked while running (`bring_up::Power`, and the consumed
`Running`), not by types for stopped, running and halted. That finer typestate is not done: a halt
is only ever followed by a resume inside one sequence, and a sequence that fails between them ends in
shutdown.

**What is left of S2d needs the Mac booted:** the first run (18.27), then a GPU with its picture,
and the measurements those give.

### 18.29 S4a: the engines, replayed (2026-12-24)

The owner put the driver and acceleration before the installer (2026-12-24). **S4 comes before S3**:
the GPU at bus 2 has no monitor, so its engines can be brought up without risking a picture, and what
it draws can be copied to the card `gop-kms` already makes. S3, the display of the GPU at bus 6, follows.

| Part | Work | Exit |
|---|---|---|
| **S4a** (done) | The hardware's half, in `amdgpu::si`: address space, page tables, interrupt ring, graphics block, run list controller, command rings, DMA engines, packets | The machine's trace, in lockstep |
| **S4b** (done, 18.30) | The kernel's half: video memory, the driver's table, the rings in memory, interrupts; behind a trigger | Host tests; then the ring tests pass on the GPU at bus 2 |
| **S4c** (done, 18.30) | Work in a process's address space: indirect buffers, fences, faults reported | A copy and a fill on the GPU at bus 2, checked by the processor |
| **S4d** (done, 18.31) | The render node, for `radeonsi` | Its requests by host tests; then a frame drawn on the machine |
| **S4e** (done, 18.32) | The frame shown on the monitor, through `gop-kms` | The same scene as the processor drew on 2026-12-24, faster |

**What S4a rests on.** The third capture (18.24) logs all of the reference's engine setup on both GPUs, up
to the DMA engines' ring tests. `si::engine_tests` makes the same accesses in the same order with the same values,
and no others, on both GPUs. With one value changed in each of the five modules, that module's test
fails. The microcode's words, which the log left out, are checked against sums made apart from this code.

- **`memory_hub`**: video memory is at `0xf4_0000_0000`, the driver's window on system memory (1 GiB) at
  `0xff_0000_0000`, as the reference logged. Faults go to a dummy page and may interrupt.
- **`page_table`**: a process has 256 GiB, a directory of 512 KiB and page tables of 8 KiB, 4 MiB each.
  **Two kinds of address:** the directory's entries hold the memory controller's address of a table, but a
  page's entry holds video memory's *offset*. Not in any trace: tested by a model that walks the tables.
- **`graphics`**: refuses a GPU without all eight render backends, or with memory rows that are not 2 KiB. Both D700s have
  32 compute units and all eight backends.
- **`interrupt_ring`, `command_ring`, `dma_engine`, `packets`**: three command rings (one for graphics) and two
  DMA rings. The packets go to memory, so the trace shows only their lengths: their words are
  checked against the reference's code by hand-made values, and by the machine in S4b.
- **`graphics_tables`** is generated by compiling the reference's initialisers
  (`<notes>/generators/gen_graphics_tables.sh`).

**Found on the way.** The reference's wait for the graphics block to become quiet runs its whole tenth of a
second once the run list controller runs (100,000 reads of the same busy value), on both GPUs, and the
reference goes on. So does this; `idle_interrupts` says which it was.

**Order on the machine.** The reference brings the engines up before power management. So far a run does one or the
other (18.30).

### 18.30 S4b and S4c: the engines' triggers (2026-12-24)

**`si::engines`** holds the bring-up as `si::bring_up` holds power management's: the checks, ten steps in the reference's
order, each ring's test, a fence and its interrupt, and turning everything off. **`si::trial`** then tries what the machine's trace could
not cover: page tables, indirect buffers and faults. `drmn` (its `amd/si/engines.rs`) adds the memory, the interrupt and the triggers.
Nothing runs at attach.

| sysctl `dev.drmn.N.` | |
|---|---|
| `si_engines` (write; needs `hw.drmn.debug`, on by default) | `0`: the checks alone, which only read. `1` to `10`: the steps up to that one: golden settings, address space, memory engine, translation, interrupts, graphics block, run list controller, graphics ring, compute rings, DMA rings |
| `si_engines_try` (write) | `1`: each ring moves or writes memory in a process's address space, and the processor checks the result. `2`: a DMA engine first writes where nothing is mapped, which must be told of with its page and context; then as `1` |
| `si_engines_stop` (write 1) | everything off |
| `si_engines_state` (read) | where they have got to, and the interrupts by kind |

**All up or all off.** A run that stops before step 10, as asked or by a failure, and a trial that fails, turn everything off
again: DMA engines, command processor, interrupts, translation, and last the PCI function's
bus mastering, which is on only from step 5. A failure is logged first, then the status of each part. Each part is named, and waited
on for a second, before it is read and before it is turned off.

**One run that writes per power-on, and either the engines or power management, not both yet.** Each refuses a GPU that is not as
it was at power on, and the other leaves the memory engine running. Until that is joined up, the engines run at
the clocks the video BIOS set. The two never work at once: they share one turn per GPU.

**What `vgapci` now gives a Southern Islands GPU:** its window on video memory (BAR 0, 256 MiB), a DMA tag of 40 bits and one
message-signalled interrupt, set up at attach and unused until a run.

**Checked on the host** by a model GPU (`si::engines_model_tests`) that finds the rings through the driver's own table, runs the
packets, walks a process's directory and interrupts through the real handler:

- a whole run; 1,200 fences on each ring, round every ring; each stop point; each refusal, with nothing written;
- a dead ring, lost fences, lost interrupts, unreachable video memory: each fails at its step and leaves everything off;
- a full ring refuses work, is never overrun, and goes on once it moves;
- the trials, and failing ones: stale translations, a wrong copy, a fault not told of, a fault beside right work.

The model found one fault in the handler: an interrupt whose entry ended exactly at the ring's end was not seen until the next.

**On the machine (2026-12-24, `8f1d2639`),** bus 2's GPU from a cold boot, `kldload amdgpu` by hand:

- the checks: bus 2 passes with the reference's memory map; bus 6 refuses with `DisplaysOn(20)`, its picture undisturbed;
- **all ten steps at the first try:** each of the five rings passed its test, wrote its fence and interrupted once; 32 compute units;
  no fault;
- **`si_engines_try=1` passed:** every ring worked in a process's address space;
- **`si_engines_try=2`, the fault on purpose, ended in a machine check** that reset the Mac within seconds. It then started macOS, whose
  report of the firmware's error record names two reads that were never answered: `0xa070c340`, in this GPU's register window the 64 bytes
  from dword `0x30d0`, where `RLC_STAT` (`0x30d3`) is, and `0xa0760040`, the same card's sound function. So the whole card had
  stopped answering.

Nothing reads `RLC_STAT` in that trial but what follows a failure. With `6ba5a88e`, whose log names each part before it is touched and was
followed over the network, two more runs:

- **bring-up, trial 1, `si_engines_stop=1`: all passed,** the run list controller stopped and its status read included;
- **bring-up, trial 2: the fault itself did no harm.** It was told of with the right page (`0x512345`), context (1) and direction, the DMA
  engine went on and wrote its fence, and the status registers read afterwards were in order. **The trial was wrong:** the
  handler counted the fault before it stored the particulars, and the trial looked in between. It then turned everything
  off, and the machine was reset at `TurningOff(RunList)`.

So the hang needs a fault before it and comes with stopping the run list controller, or reading its status. **Why is not known.** Since then a
fault's particulars are stored before it is counted, and turning off leaves the run list controller running: it works in video memory
alone, the GPU no longer masters the bus, and a power-off follows. A process's fault never turns anything off: only a
failed step or trial, or the driver's stop, does.

**With `02566029` everything passed in one power-on:** `si_engines=10`, `si_engines_try=2` (the fault told of once, as page `0x512345` of
context 1, and every ring at work after it), `si_engines_try=1`, `si_engines_stop=1`. That meets S4b's and S4c's exits.
**Still open:** why stopping the run list controller after a fault hangs the card. It matters to resetting a hung GPU.

The files needed are `tahiti_pfp.bin`, `tahiti_me.bin`, `tahiti_ce.bin` and `tahiti_rlc.bin`, beside the two power management
takes (18.27).

### 18.31 S4d: the render node (2026-12-24)

**It drew its first frame on the machine on 2026-12-24.** Programs get the same interface as on the Radeon 610M: `amdgpu` 3.64, which Mesa's
`radeonsi` uses.

- **`drmn`'s `amd/render.rs`** is the interface itself (buffers, contexts, submissions, waits), for any chip behind the trait
  `Chip`. RDNA2's half is `rdna2/jobs.rs`, the D700's `si/render.rs`. **The split has not been run on the X870E.**
- **`amdgpu::si::frame`** writes a job around a program's commands and checks their addresses and lengths first;
  **`si::device`** is what the program is told of the GPU.
- **Each program has its own address space:** 15 at a time, 256 GiB each, page tables in video memory. A job switches the ring to it if the
  ring last ran another's, or if any mapping changed.
- **Memory:** buffers in video memory come from 16 to 200 MiB, page tables from 200 to 224 MiB; the driver's own part follows. All of it is in the
  processor's 256 MiB window. The rest of the 6 GiB came later (§18.36).
- **A program is told that a job is done** by a word in its own page, which the ring writes through the driver's table (4,096 slots).

| sysctl `dev.drmn.N.` | |
|---|---|
| `si_render` (write) | `1`: a render node on engines that `si_engines=10` brought up. `0`: takes it away once its jobs are done, and leaves the engines up |

While there is a node the engines' other triggers answer `EBUSY`. The driver's stop takes the node away first.

**A ring that hangs is not reset** (18.30: stopping the run list controller after a fault hangs the card). After ten seconds, the
reference's limit, the GPU is taken off the bus, its jobs count as done, new ones are refused, and the log asks for a power-off.
A program's fault alone stops nothing; the first 32 are logged.

**Checked on the host.** The model GPU of 18.30 runs two programs with the same addresses and different memory on every ring in turn: each
reaches only its own, and is told in its own page. Mistakes made on purpose in the context's number, the slot of that page and the
fence waited for each fail it. **Not checked:** a whole request through the kernel's half (`si/render.rs` over `sys/drm`), which has no
model; only its arithmetic and its split of video memory have tests. The hang path has not run at all.

**On the machine (2026-12-24, `239ee67d`),** bus 2's GPU from a cold boot, all in one power-on and at the first try:

- `si_engines=10`, `si_engines_try=1`, `si_render=1`: up, with a render node at `dri/renderD129`;
- **`tests/graphics/amdrender_si.c`:** two programs at once, at the same addresses, had every ring write words in system and in video
  memory, 201 rounds. Each found only its own: 2,010 jobs, 2,005 of which switched address space;
- **`tests/graphics/gl_still.c`:** Mesa 26.2.2's `radeonsi` ("tahiti", ACO) drew a shaded triangle off screen, and all six pixels the
  processor checks were right (the same picture as a workstation's Radeon draws under Linux);
- `si_render=0`, `si_engines_stop=1`: the node went and everything was turned off. No fault, no ring reset.

That meets S4d's exit, but for a host test of a whole request (above), which the machine has now done instead. **Open:** five information
requests were refused (`EINVAL`) without the log saying which; Mesa went on. (18.32: they ask about video engines.)

### 18.32 S4e: frames for another card's display (2026-12-24)

**Ran on the machine on 2026-12-24.** Sway draws on the render node of bus 2's GPU and shows its frames on the card `gop-kms` makes:
wlroots shares each frame's buffer with that card, whose commit waits for the job that draws it, and the processor copies it to the screen.

- **Where buffers are.** Mesa marks a buffer "never shared" only for later generations, so on the first frame (18.31) nothing was in video
  memory. On a card (`Chip::DISCRETE`) every buffer now goes where Mesa asks.
- **Sharing one** (`DrmDriver::move_to_share`, from `PRIME_HANDLE_TO_FD`) moves it to system memory: a new buffer behind the same handle, at
  the same addresses for the engines. It is copied only if a job or the processor has used it; that copy is slow, and logged. One that is
  still mapped by the processor, or has a second handle or a name, is refused with `EBUSY`.
- **The new buffer is cached,** though Mesa asks for write-combined: the processor reads every frame, and `gop-kms` cannot otherwise.

**Differs from the reference,** which moves a buffer when another device attaches, not at export: here a window's buffer, too, leaves video
memory when its program shares it with the compositor on the same GPU.

**On the machine (2026-12-24, `03dce448`),** 2560x1440, from a cold boot, all in one power-on:

- the tests of 18.31 again, now with every buffer that was to be in video memory there, and one the GPU had written to that was shared:
  it kept its contents, and the GPU's next write showed;
- Sway with an empty desktop, a terminal, and glmark2's jellyfish (800x600, a window) for three minutes
  (`tests/graphics/accept-x86_64-macpro-radeonsi-sway.png`):

| jellyfish, in the same session | Frames a second |
|---|---|
| D700, `radeonsi` | 565 over 20 s; 580 to 589 later |
| Processor, `llvmpipe` | 212 |

- 103,546 jobs, no fault, no ring reset. The GPUs were at 50 °C at most, the processor at 56 °C; nothing throttled;
- the owner saw the terminal and the jellyfish as they should be on the monitor, and the console back after each stage. That meets S4e's exit.

**Two things the test set by hand, to be made unnecessary:**

1. **A link `renderD128` to `renderD129` in `/dev/dri`.** wlroots allocates frames on the display card's own render node, and libdrm takes its
   name from the card's number; `gop-kms` has none.
2. **`AMD_DEBUG=notiling` for Sway.** This generation has no format modifiers, so nothing tells Mesa that the display wants rows; it is
   expected to choose tiles, which `gop-kms` would copy as they are. (Not seen: the first, empty desktop ran without it, and one
   colour looks the same either way.)

**Also open:** glmark2 draws into its window's buffers before it shares them, so 2 MiB each are copied by the processor, slowly; a DMA engine
should. The information requests that are refused are Mesa's questions about video engines, which are not driven.

### 18.33 S3a: the monitor's GPU as a graphics card, in the firmware's mode (2026-12-24)

**Done: ran on the machine on 2026-12-24.** Until now the GPU at bus 6 was only read. The display comes in three steps, so that the
first ones cannot lose the link to the monitor:

| Step | What | What it writes |
|---|---|---|
| **S3a** | The firmware's picture taken over in its mode, and frames copied to video memory shown in its place | The surface's address, pitch and layout, at the vertical blank |
| **S3b** | The engines of the same GPU, so that Sway draws and shows on one card, with no copy and in tiles | The above, and what S4 writes |
| **S3c** | Setting modes: the pixel clock, the DisplayPort link and hot plug, through the video BIOS's tables | Clocks, timing and the link |

S3b makes both hand settings of 18.32 unnecessary.

- **`si::scanout`** (from `dce_v6_0_page_flip` and `dce_v6_0_crtc_do_set_base`). `adopt` only reads. It takes the picture over if one controller
  alone is on, it shows rows of 32-bit pixels from their corner, unscaled, and the surface is wholly in video memory. `Scanout::show` puts another
  surface in its place, in rows or in the tiles a buffer's flags say; `restore` puts everything back, with no wait and no lock.
- **`drmn`**, `dev.drmn.N.si_card`: 1 makes the card in place of `gop-kms`'s, 0 takes it away and shows the firmware's picture. It is refused unless the
  console draws on the very surface the controller shows. While there is a card nothing else has a turn at the GPU. Nothing happens at attach.
- **Attach logs the surface's registers** and whether they could be taken over, which reads only. The tests
  use what the machine's read.
- **Outputs.** Both video BIOSes list the same six, all DisplayPort, each wired to a link of its own with no router: connectors 1 to 6
  on hot plug pins 1 to 6, and auxiliary channels `0x92`, `0x93`, `0x90`, `0x91`, `0x94`, `0x95`. The boot display is macOS's port 5, so
  presumably the sixth. The HDMI of 18.7 is thus behind a DisplayPort output of bus 2's GPU.

**On the machine (`474c2150`).** The log first: controller 5, 2560 by 1440 in rows, `0x180000` into video memory, which is where the console
draws. Then `si_card=1` made `card1` in place of `gop-kms`'s, and Sway ran on it, drawn by the processor (pixman): an empty desktop, a terminal,
and three minutes of jellyfish, each to its full time, with no error; then `si_card=0`. The owner saw the desktop, the terminal and the jellyfish
moving on the monitor, without flicker or tearing, and the console back after each stage.
Jellyfish by `llvmpipe` was at 121 to 124 frames a second. Every frame is copied whole by the processor, which S3b ends.

That run wrote 2 to `GRPH_CONTROL` for rows, as the reference does. The firmware has `0x0a10800a`: aligned rows, with fields for tiles left set. Since then rows are
shown with the firmware's own value, so that a flip does not change the layout; that has not run on the machine.

### 18.34 S3b: one card that draws and shows (2026-12-24)

**Done: ran on the machine on 2026-12-24.** `si_engines=10` and `si_render=1` on the GPU with the monitor now make one card with a render node,
in place of `gop-kms`'s. `si_card` stays, for the display alone.

- **The engines come up under the picture, as the reference's do.** Its trace of bus 6 (`freebsd3`, 18.22) reads controller 5 on, then loads the memory
  engine and trains the memory with no write to a display controller logged in between; both channels were trained by the second read. Here too nothing was seen on
  the monitor (owner, 2026-12-24). A run needs a picture that `scanout::adopt` takes; any other is refused as before.
  A model test holds that a start, a stop and a failure write nothing of the display's block but four golden settings, which the
  reference makes too.
- **A shared buffer stays in video memory** (`DrmDriver::shares_in_place`): programs share each frame with the compositor, and the compositor its own with
  the display. Its descriptor opens on this card alone; another card gets `EOPNOTSUPP`. The D700 without a display still moves
  what is shared to system memory, for `gop-kms`.
- **Frames are shown where they are**, in rows or in the tiles their tiling word says (18.33), with no copy. A buffer of system memory is still copied, if
  it is in rows. One the display would show wrongly is refused when it is checked, not drawn as noise.
- **Video memory.** Buffers start at the alignment asked for, which tiles need. On this GPU they are from 64 to 200 MiB: the firmware's picture and the two
  surfaces for copies are before them. A picture of more than 16 MiB (3840 by 2160) has no room for those surfaces and makes no card yet.

**No host test:** showing a buffer in video memory from the card down to the registers, since no emulator has this GPU. The parts are: the sharing
(`sys/drm`), the layout, the place in memory and the register writes (`scanout`).

**On the machine (`2675b8a5`),** 2560x1440, from a cold boot, all first time: the ten steps, the trial, the tests of 18.31 and 18.32, then Sway with an
empty desktop, a terminal and three minutes of jellyfish (`tests/graphics/accept-x86_64-macpro-one-card-sway.png`), with neither hand setting of 18.32.
The owner saw no flash, sharp text, smooth movement without tearing, and the console back.

| jellyfish (800x600, a window) | Frames a second |
|---|---|
| This card, 20 s | 2628 |
| This card, to the end | up to 2653 |
| Processor (`llvmpipe`), same session | 213 |
| Bus 2's D700 through `gop-kms`, the same day (18.32) | 565 |

431,836 jobs, no fault, no ring reset, no buffer moved out of video memory. The GPUs were at 52 °C at most, the processor at 56 °C. 118 of the 136 MiB for buffers were in
use, so the window of 256 MiB is nearly spent by one desktop.

**These are the start-up clocks** (450 MHz and 150 MHz, of 850 and 1370), since the engines and power management still exclude each other. The comparison with
stock FreeBSD on this machine (owner, 2026-12-24) waits for full clocks: same monitor, window, Sway, Mesa and glmark2, and more scenes than this one, which at such rates
measures the driver's overhead as much as the GPU.

### 18.35 Power management on running engines (2026-12-24)

**Done: ran on the machine on 2026-12-24; its one defect, an idle GPU at its highest level, was fixed the same day (below).** `si_power` may now be asked for after `si_engines=10` and before `si_render=1`. It then makes steps 3 to 5 only:
the engines have made the golden settings and loaded the memory engine. From power on, without the engines, it works as before.

- **The order is the reference's.** Its trace of both GPUs (18.22) has the engines up before power management starts, so 18.22's order from `radeon`,
  the only one this driver had run, is no longer the only one vouched for. A test replays the start on running engines against the trace of bus 6: the same accesses,
  and none before the setting up. All of the memory engine, its training, the run list controller, the interrupt ring and the interrupts must be on, or it is refused.
- **Before a switch, the jobs given so far are waited for** (`amdgpu_dpm_compute_clocks` does the same), for 10 s at most, and before power management is shut down. Later jobs are not held back,
  as the reference's are not.
- **Whose turn it is.** Programs' work holds the GPU's turn for as long as there is a render node, so power management has a turn of its own for its state, and
  heat and the Mac's limit are watched meanwhile. Starting it takes both, so it does not start under programs or while the engines change.
- **It stops first.** Turning the engines off, a failed trial and the driver's stop shut it down before the engines go.
- **Programs are told the range of clocks** (300 to 850 MHz, memory 150 to 1370) rather than the start-up ones, if it runs when `si_render` is written.

**Open.** The thermal interrupts now reach the interrupt ring, where they are only counted; heat is still looked at every second. The display's priorities at the memory
(line buffer, marks, watermarks) stay as the firmware set them for its slow clocks; the reference sets them anew at each change. They are logged
now, and are the first suspect if the picture breaks up under load. They belong to S3c.

**On the machine (`e7f3a2fb`),** one cold boot: bus 2 first (engines, a trial, power management, the trial again, the tests of 18.31 and 18.32, then off), then the same on bus 6 under
its picture, and the three desktop stages of 18.34. The owner saw no flicker at the change of clocks nor under load, sharp text, no tearing, and the console back.

| jellyfish (800x600, a window), bus 6 | Frames a second |
|---|---|
| Full clocks, 20 s | 6811 |
| Full clocks, to the end, with the scene's own counter shown | 6242 to 6275 |
| Start-up clocks (18.34), 20 s | 2628 |
| Processor (`llvmpipe`), same session | 212 |

1,016,990 jobs, no fault, no reset. Highest by the Mac's sensors: 60.5 °C for the GPU and 58.6 °C for the processor; 65 °C by the GPU's own; no throttling. Both GPUs shut down without a failure,
power management before the engines. The firmware's display priorities (both marks 0, the watermark register `0x7fff`) did for this load.

**Defect: idle at the highest level.** Level 0 was read right after the first switch, and level 3 from the next readings, seconds later, on, on both GPUs, with nothing drawn. On bus 2, idle, `GRBM_STATUS` read
`0x3028` in 1,000 of 1,000 reads: the graphics block is not active. The GPU warmed to 59 °C, 5 °C over the other by the Mac's sensors. Stock's idle GPUs, engines up, read level 0 (`post-load-state.txt`,
second and third captures). Under power management without engines (18.27) bus 2 stayed slightly cooler than bus 6, so it is taken to have idled at a low level; the level was not read then.
**The clearest difference found, not shown to be the cause:** the reference ends its start by turning on the clock gating of the graphics block and the DMA engines
(`amdgpu_device_set_cg_state`; `gfx_v6_0_enable_mgcg`, `si_dma_set_clockgating_state`), which this driver does not do. No capture covers it.

**Fixed: the gating is now set.** Reading the third capture for it gave a better reason than a missing step: the golden settings turn on the
gating of the *whole* graphics block's clock (`RLC_CGCG_CGLS_CTRL`, `0x3101`, written `0x20003f`), which the reference does not support on this chip
(`AMD_CG_SUPPORT_GFX_CGCG` is commented out in `si.c`) and turns off again with that last step (`0x20003c`). So this driver has run in a state the reference
leaves before any program draws.

- `Up::gate_clocks` does as `gfx_v6_0_set_clockgating_state` and `si_dma_set_clockgating_state` do: gating unit by unit on, that of the whole block off.
- `si_render=1` makes it, once, so after power management as in the reference, and before any program's work. The level read just before and just after it, idle, is the test of whether it is the cause.
- It reads the run list controller's status, which after a fault reset the Mac (18.30), so it is left out if there has been a fault. For the same reason it is not undone when the engines stop, as the
  reference would: they do not start again before a power off.

**On the machine (`fc226e5b`),** both GPUs, one cold boot: idle at level 3 in every reading before `si_render=1`, at level 0 within seconds after it, and again after the drawing tests. Which part of the step does it
was not separated. Bus 2 cooled from 57 to 54 °C in half a minute. Then the desktop on bus 6, the level sampled every 3 s: 0 throughout the empty desktop and the terminal; 3 under jellyfish by the GPU, 0 or 1 while the processor
drew it, 3 again. So the memory's clock changed under the picture several times; the owner saw no flicker, with the mouse moved too. Jellyfish 6822 frames a second (20 s), as before the fix; 1,018,674 jobs, no fault, no reset;
58.0 °C at most for the GPU by the Mac's sensors, 49.5 °C with the empty desktop (56.2 before the fix).

### 18.36 Video memory past the processor's window (2026-12-24)

**Done: ran on the machine on 2026-12-24.** Programs had what was left of the 256 MiB window: 184 MiB on bus 2, 136 on bus 6, of which one desktop took 118. They now have the other 5.75 GiB of each GPU too. The reference is
`amdgpu_object.c` (`amdgpu_bo_placement_from_domain`, `amdgpu_bo_fault_reserve_notify`). Neither video BIOS keeps any of the memory for itself (`VRAM_UsageByFirmware`: 0 KiB).

- **Two pools (`drmn/src/amd/vram.rs`, `VideoMemory`):** *near*, in the window, and *far*, from 256 MiB to the end. The radeonsi driver says of every tiled texture that the processor will never touch it: those go far, or near if
  far is full. What the processor needs goes near, or to system memory. For what nothing is said of, and what is its program's alone, small buffers go near and large ones (over a sixteenth of near) far; the reference puts all of those far,
  and moves each back at the first page fault. A buffer nothing is said of that can be shared stays near.
- **A far buffer cannot be mapped (`drm::gem::Gem::new_hidden`).** Past the window, the address it would have is another device's. The mapping requests answer `EPERM`, for the card's file and for a shared descriptor alike.
- **It moves when it is to be mapped** (the `GEM_MMAP` request, where the reference waits for the fault): into near if there is room, else to system memory, through 1 MiB of near kept for that. The engines find it at the same address.
  A buffer said never to be touched is refused, as in the reference.
- **While a buffer moves, its program's new jobs wait.** Before, a move for sharing began again whenever another thread had given work, and could have gone on for ever. A buffer that is its program's alone counts as used from the start:
  no job lists it, so its contents would have been left behind.
- **Cleared by a DMA engine:** the first, as in the reference, by packets on the ring itself in the driver's own address space; the maker waits for it, and not even a signal ends that wait.
- **What programs are told:** all video memory, and near as the visible part. Mesa then copies to large buffers rather than map them. An imported buffer's domain and flags are now told as they are.
- **`tests/graphics/amdfar_si.c`:** what is above, by raw requests, with one of 1 GiB.
- **Limits:** a buffer is one run of memory, at most a quarter of its pool; nothing is moved out for another's sake: when a pool is full, new buffers go elsewhere. The page tables (24 MiB) reach about 8 GiB of mappings, for all
  programs together.

**On the machine (`0ab52778`),** both GPUs in one cold boot, both managed and idle beside each other: `amdfar_si` passed on each, with 6,064 and 6,016 MiB told of. 16 MiB moved into the window in 1 to 3 ms, and twenty times beside
8.7 million jobs of another thread; 1 GiB was cleared in 40 ms. 16 MiB to system memory, the window being full, took 1.4 s: the processor reads the bounce buffer a word at a time (a DMA engine could write to system memory itself, through the driver's
own table: built in 18.37). The desktop on bus 6: 98 MiB past the window and 19 of the 136 MiB in it, where it had 116 of them; jellyfish 6833 frames a second (6822 before); no fault, no reset, 58.1 °C at most by the Mac's sensors.

### 18.37 Started by the driver itself (2026-12-24)

**Done: ran on the machine on 2026-12-24.** Until now a D700 was only identified at attach, and each part was switched on by a sysctl. Loading `amdgpu` now starts it, as the reference's does.

- **The order (`SiEngines::start`):** the engines (all ten steps), power management (all five), the clock gating, then the card for programs, which replaces the firmware's if this GPU has the picture. It runs in the driver's `start`, one GPU after
  the other, so `kldload` returns when both are done. The log says `engines: started after N ms`, or `NOT started`.
- **No waits.** A run by hand still pauses a second before each step, so that a hang has its step on the screen; the driver's own start does not, nor does turning off what it started. It does not log the register survey either.
- **What cannot be started leaves the console.** The firmware's card is only retired once the new one is registered:

  | What goes wrong | What is left |
  |---|---|
  | A check refuses (not as at power on, a picture that is not known), or a firmware file is missing | Nothing was written: the firmware's picture |
  | A step of the engines fails | They are turned off; the firmware's picture |
  | Power management refuses before it writes | The GPU is used at the firmware's clocks |
  | Power management fails after it began | It is shut down, the engines are turned off, and no program gets the GPU; the firmware's picture |
  | No card can be made | Both are turned off; the firmware's picture |

- **If the machine hangs instead**, the module must not be loaded: `hw.drmn.kms=0` on the command line has the driver only identify the GPU, as before (the triggers of 18.27 to 18.36 are for that case), and `devmatch_blocklist=amdgpu` or FreeBSD's
  `boot_safe=YES` keeps `devmatch` from loading it. To try a start for one boot only, with the block in place for every other: `nextboot -k kernel.test -e devmatch_blocklist=none`.
- **After a warm restart** the checks decide: a GPU the firmware has not reset is refused as not cold, and the console stays the firmware's. Whether the Mac's firmware resets them is not known.
- **Buffers copied to system memory by the DMA engine** (`Chip::copy_out`, `Up::place_run`): the last 512 of the driver's own page slots point at the buffer's pages, 2 MiB at a time, and the engine writes there directly. The 1 MiB bounce buffer
  is gone. The slots are emptied after each buffer.

**On the machine (`58b43b56`),** from a cold power-on, with nothing written by hand: `devmatch` loaded the module late in the boot, bus 2's GPU was started in 333 ms and bus 6's in 622 ms, and the console went on without a visible change.
`amdrender_si`, `amdfar_si` and `gl_still` passed on both. 16 MiB to system memory took 4.4 ms (1.4 s before). The desktop on bus 6: jellyfish 6889 frames a second (6833 before), no fault, no reset, 55 °C at most by the Mac's sensors.
At the shutdown the machine left the network 4 s after it was asked. Not tried: a start that fails, and a warm restart.

### 18.38 S3c: modes and hot plug, in parts (begun 2026-12-24)

Each part can be run on the machine without the next.

| Part | What | What it writes | State |
|---|---|---|---|
| 1 | The outputs, whether something is plugged in, and what the monitor says it is | The side channel's registers and its pad | Done, ran on the machine 2026-12-25 |
| 2 | The connector's state, the running mode with its true timing, and the monitor's identification given to programs; the plug interrupt; the real vertical blank interrupt | The plug pins' and the blank's interrupt registers | Done, ran on the machine 2026-12-25 |
| 3 | The monitor's other modes offered and set: the pixel clock, the timing, the link's training, all but the training's order by the video BIOS's tables; the picture back after a replug | Clocks, timing, the link and the controller's colours | Done, ran on the machine 2026-12-25 |
| 4 | The display engine's clock, its watermarks and priority for the mode and the GPU's clocks, and with them the monitor's faster modes | The generator, the display's buffers and arbiter, the core voltage | Done, ran on the machine 2026-12-25 |

**Part 1 (`si::outputs`).** The list of outputs is the video BIOS's: six `DisplayPort` ones on each GPU, with their encoders, plug pins and side channels. A message on a side channel is the command table `ProcessAuxChannelTransaction`, under the shared
`displayport` library's protocol, which the Intel driver uses too. The driver reads the receiver's abilities, the link as the firmware set it up and whether it holds, and the identification with up to three extensions; it writes nothing to the monitor but
the I2C offset. It does so once at the start, after the card is made, and logs a line for each monitor; `dev.drmn.N.si_monitors` has it, and `si_look=1` looks again. A monitor that does not answer changes nothing else.

Tested on the host with both GPUs' own video BIOSes: their tables, run over a model of the channel's registers with a monitor behind it, read identifications of one to four blocks. (Those tests run only where the BIOSes are, `AMDGPU_SI_VBIOS_DIR`.)

**Part 2 (`si::heads`, `drmn/src/amd/si/display.rs`).**

- **The monitor is asked before the card is made,** so that the card knows it: the picture is on the one monitor whose link holds. If none does, or two do, the card is as before: always connected, at 60 frames a second by a timer's count.
- **The mode that runs is found:** the monitor's own with the controller's width, height and totals. Its pixel clock is the monitor's word.
- **Frames are told by the controller's vertical blank interrupt,** on only while a program waits for one, and told from the interrupt's thread. A GPU that hangs goes off the bus and tells nothing: from then on frames are timed again, and a waiter left over is freed within a second.
- **A flip is complete when the controller has taken it,** which it tells by an interrupt of its own, after the blank's. The first run (2026-12-25 by the machine's clock) went by the blank alone: the surface still waited then, so every flip counted a frame late, and a program that waits for each frame got 31 a second of the monitor's 59.95. With the flip's own interrupt it gets 61 by the benchmark's count (16.6 ms a frame).
- **The monitor's identification reaches programs** as the connector's `EDID` property, for every driver: until that run the display core answered 0 for all of them.
- **Plugs:** the interrupt at a pin wakes a thread, which lets the plug settle for 300 ms, asks the monitors again and tells programs as `drm-kmod` does. It also reads the pins once a second. Both GPUs' plugs are watched; only the card with the picture tells programs.
- **On the machine (2026-12-25 by its clock):** the monitor was read at boot with its 13 modes, and Sway shows its maker, model and 59.951 Hz. Pulling it out and putting it back made one interrupt and one notice each; the monitor answered again, its link at 0 lanes. No interrupts come while nothing waits for a frame. jellyfish 6,837 to 6,908 FPS, no fault, 60 °C at most.

**Part 3 (`si::modeset`, `si/modes.rs` and `si/display.rs` in `drmn`).**

- **The order is the reference's** (`dce_v6_0_crtc_mode_set`, `dce_v6_0_encoder_mode_set`): the controller is held, blanked and stopped; it gets its pixel clock, timing and surface; the wires go off and the monitor to sleep; the controller runs again; the link is trained by the shared `displayport` library, and the picture comes on. Eleven command tables do the writing. Their versions are checked first, and with others only the firmware's mode is offered.
- **The links' clock** is the generator the display engine runs from (`ATOM_PPLL0`), for these BIOSes name no external one. This part does not touch it, its spreading included (part 4 does, for the display engine's clock): for `DisplayPort` the pixel clock's table takes no dividers and sets a ratio. The reference sets the spreading again each time; this does not.
- **The modes offered** are the monitor's that ask no more of the display than the firmware's did: no higher pixel clock, no bigger, no shorter vertical blank. On the Mac's monitor that left out its 100, 120 and 144 Hz modes until part 4.
- **The console comes back in the firmware's mode.** A program that quits, or a switch to a text window, is told of where nothing can wait: the console's surface is shown at once, in a smaller mode its corner, and the thread that watches the plugs then sets the firmware's mode. A program that comes back to the mode it had sets none, so the thread does that too: a frame waits until the mode of its size runs. A panic shows the console in whatever mode there is.
- **A plug:** if the monitor's link no longer holds, or another monitor is there, or it is at another output, the mode is set again; another monitor that lacks the mode gets the best it has. A link that does not come up is tried four times, a second apart, and again when a program sets a mode or something is plugged in.
- **On the machine (2026-12-25 by its clock):** six modes were set in turn from Sway, each in 43 to 59 ms with the link up at the first try, at 60, 50 and 59.95 Hz by a benchmark that waits for frames, and the firmware's mode came back at the end. No fault. The background was magenta in the modes set, and was right in all of them with the colours corrected (below). A monitor pulled out of one output and put into another got its picture back.
- **Colours:** the controller's whole colour path is therefore set to leave pixels as they are, as the reference does at each mode set (`dce_v6_0_crtc_load_lut`), which the first version left out. The Mac's firmware sends YCbCr (`OUTPUT_CSC_CONTROL` 3, `DP_PIXEL_FORMAT` 2 in the log at attach), and the encoder's table says RGB. The same log has the wires' clock source and the pixel clock's ratio, both as this driver sets them.
- **Power management was not told** before part 4: the offered modes' blanks are long enough for the plan it has. A memory clock switch that waits for the blank of a stopped controller gives up after 100 ms by itself.
- **For every AMD card:** a frame of another size than the mode it is committed with is refused.

Tested on the host with both GPUs' own video BIOSes over registers that keep what is written, with a monitor behind the side channel: for the firmware's mode the controller's totals and blank come out as the machine's registers read, the wires' clock is the generator's, a link that does not train leaves the controller running, and a mode that cannot be set writes nothing. The registers for the clocks as the firmware left them are in the log at attach, to compare.

**Part 4 (`si::bandwidth`, `si::modeset`, `si::policy`).**

- **The modes offered** are now all of the monitor's up to a pixel clock of 600 MHz that are no bigger than the firmware's, if power management runs; without it, as in part 3. The firmware's stays the preferred one.
- **The display engine's clock:** 500 MHz, the video BIOS's own, if that leaves 15 per cent over the pixel clock (`dce60_update_clocks`), else 600 MHz, the most the reference sets. The reference sets 600 once at its start (`dce_v6_0_hw_init`). Here it stays as the firmware left it until a mode needs more than the firmware's did. The table that sets it starts the generator anew, so it runs with the controller stopped and the wires off.
- **The voltage for it:** the reference holds every level at 900 mV or more, for a clock of 600 MHz that it takes from the BIOS whatever runs; the fork and part 3 left that out. Now each level has at least what the clock in use needs (`vddc_dependency_on_dispclk`): nothing more at 500 MHz, 900 mV at 600. Power management is told before the mode is set of what both modes can do with, and after it of what the new one needs. That also tells it the blank, so a mode with one too short for a memory clock switch has the memory's clock held.
- **The power estimate at 900 mV:** that is the 918 mV step, which no row of the BIOS's voltage table has. The reference then tells the controller the 1062 mV row's estimate (1025 mV), and under a load that reaches the 129 W limit the controller holds back. On the Mac a shader that does nothing but arithmetic made 2,529 GFLOP/s at 60 Hz and 2,080 at 144. The step is now told as its share between the two rows (887 mV on bus 2); every voltage the reference runs is told as before. On the Mac (2026-12-24) that gives 2,529 GFLOP/s at 144 Hz too.
- **The share of memory** is worked out as `dce_v6_0_program_watermarks` does, at each mode set, for the highest and the lowest level's clocks. At 144 Hz the lowest level's memory clock gives the display less than it reads by the reference's rule, so the display always goes first. It gets two buffers, as the reference's text means and AMD's newer display code gives; the firmware gave it one. The line buffer's split stays in halves.
- **On the machine (2026-12-25 by its clock):** the firmware runs the display engine at 500 MHz, by the generator's registers. 100, 120 and 144 Hz were each set at the first try in 36 to 53 ms, on four lanes at their highest rate, with a steady picture; a benchmark that waits for frames got 101, 121 and 145 a second. One that does not got 6,747 to 6,850 at every rate, at the highest level. The clock went to 600 MHz for 120 and 144 Hz and back for 60 and the console. Their blank of 464 us is enough for the memory's clock to change in. No fault, 57 °C at most.

Tested on the host with both GPUs' own video BIOSes: the generator's divider and ratio for both clocks, untouched for a mode like the firmware's; the levels' voltages; the switch and its failure.

### 18.39 Speed compared with macOS (2026-12-24)

macOS 12.7.6 on the same Mac, the monitor's D700 in both, by `tests/graphics/glrate/glrate.c`: OpenGL 4.1 core, drawn off screen at 2560 by 1440, the median of three runs of 3 s. It is our own, for `glmark2` has no version for macOS. AbyssBSD ran `3db69f42` at 60 Hz with Mesa 26.2.2.

| Test | macOS | AbyssBSD | |
|---|---|---|---|
| fill, Gpixel/s | 26.82 | 26.89 | +0% |
| blend, Gpixel/s of 8 bytes | 13.18 | 25.14 | +91% |
| arithmetic, GFLOP/s | 2,551 | 2,529 | -1% |
| samples, Gsample/s | 66.1 | 107.5 | +63% |
| scattered reads in 64 MiB, Gfetch/s | 2.19 | 2.19 | 0% |
| scattered reads in 256 MiB, Gfetch/s | 2.16 | 1.69 | -22% |
| copy, GB/s | 100.3 | 107.8 | +8% |
| geometry, Mtriangle/s | 1,277 | 1,444 | +13% |
| draws, Mdraw/s | 1.41 | 2.79 | +98% |
| heavy, one minute, frame/s | 19.88 | 18.41 | -7% |

The geometric mean is 1.18. Fill and samples are at 99 per cent of what 850 MHz gives. Under `arithmetic` the controller held level 2, 650 MHz, at the GPU's 129 W, and got 95 per cent of what that gives; the rate under macOS says the same of it. **Behind** are reads spread over much memory, and the heavy mix, which has them. This is not the comparison with FreeBSD that the parity rule asks for.

**Larger runs of pages (2026-12-24).** A throwaway kernel set the largest run in the page tables and the second level cache's two sizes apart from each other, on the Mac, by scattered reads (Gfetch/s) and the memory that one program doing the `draws` test holds:

| Largest run | 64 MiB | 256 MiB | 1 GiB | heavy, frame/s | held of the 136 MiB the processor reaches |
|---|---|---|---|---|---|
| 2 MiB, the reference's | 2.19 | 1.69 | 1.57 | 19.36 | 35 MiB |
| 4 MiB | 2.19 | 1.96 | | | |
| **8 MiB** | 2.19 | 2.16 | 1.96 | 22.75 | 47 MiB |
| 16 MiB | 2.19 | 2.16 | 1.96 | 22.75 | 63 MiB |
| 32 MiB | | | 2.15 | 22.75 | 95 MiB |
| 64 MiB | 2.18 | 2.16 | 2.15 | 22.75 | |

The second level cache's sizes changed nothing, so they stay as the reference has them. The first level cache holds about 32 runs of any size. Mesa takes its pools of small buffers in the size it is told, so the driver has 8 MiB: level with macOS over 256 MiB, and ahead of it in the heavy mix.

**The Mac's default kernel since 2026-12-24** is `be340c4c`, with both. The whole of `glrate` on it: scattered reads over 256 MiB 2.16 Gfetch/s, the heavy mix 22.78 frames a second for 25 s and then 21.86 (not looked into; the GPU was at 64 °C and level 3), the others as in the first table within 2 per cent. The geometric mean against macOS is 1.23, and nothing is more than 1 per cent behind. jellyfish makes 6,905 FPS, no faults.

### 18.40 Resetting a GPU that hangs, in parts (begun 2026-12-24)

Goal: a program that hangs the GPU loses its own work and nothing else. Until this is done a hang takes the GPU
off the bus until a power off (18.31).

**What the reference does for these chips.** It has no reset of one ring and no soft reset: the whole chip is
reset by a write to the PCI configuration space (`si_gpu_pci_config_reset`), the video BIOS initialises it
again (`asic_init`), and every part is started again with video memory taken as lost.

**Part 1, the reset (`amdgpu::si::reset`): built, tested on the host only.** The same order, with three
differences:

- The engines are not turned off first. Stopping the run list controller after a fault hung the card (18.30).
- After the reset the configuration space is asked whether the chip is back, and gets its contents again if they
  were cleared, before any register is read: a register read that nothing answers can reset this machine.
- **The memory module's number is carried over.** Both D700s' BIOS images say module 0 in the firmware-info
  table (offset 0x58), and have memory timings for modules 1 and 2 only. With the image as it is the
  initialisation table finds no match and programs the last timings there are, those of module 2 at 2,000 MHz,
  while the memory runs at its boot clock. On the running machine the number noted in `BIOS_SCRATCH_4` is 2, so
  whoever initialised the chip at power on gave it. The reset reads that note first and puts the number in its
  copy of the image. Run on a model of the registers, the table then leaves all seven timing registers as they
  were read on the machine, for both GPUs; without it, none of them. The reference does not do this.

The model answers what the table waits for and otherwise holds what is written, so it shows the order, the end
and the values, not that the hardware accepts them.

**Part 2, the driver's half (`drmn`'s `si::reset`): built.** `dev.drmn.N.si_reset` 1 resets a GPU that no
program has, and 2 starts it again too. The engines and power management then count as untouched. A GPU with a
picture is refused.

**First run on the Mac (2026-12-25, bus 2, healthy): the reset works, the initialisation did not end.** The card
came back with its configuration space as it was, its 6 GiB in the memory size register and the link at 8 GT/s
on 16 lanes, and the Mac ran on. The initialisation table was still running after 15 minutes. The interpreter
ignored the ports a table may choose (`SET_ATI_PORT`), and accessed the GPU's own registers of the same numbers
instead. The initialisation reaches the PCI Express block through ports 3 and 4 and the memory's link through
port 2: 667 values never arrived there, and about 30 registers were written that should not have been. Which
loop did not end is not known. The model could not show it, as it takes any write. No table the driver runs
otherwise chooses a port.

**Changed (27c829ad):** ports are reached by the image's own programs, as the reference does
(`atom_iio_execute`), and one it has no program for stops the table; a loop is given up after the reference's 20
seconds, and the error names the table, the offset and the register read last.

**Second run (2026-12-25, the same GPU, healthy): the reset and the engines pass.** The reset with the
initialisation took 1.0 s. The memory's timings, its map and the link are then what the firmware leaves, every
engine starts, and the trial of work in a process's address space passes. Power management refused to start: its
controller still ran. **The reset does not reach the controller or its registers**: it went on with its old
firmware, and had moved the memory to another level by the time the engines were up. The reference has shut
power management down by then.

**Changed (8b2d370e):** power management is shut down before the reset (`Design::disable_for_reset`: the
reference's steps up to the return to the default level, which also puts the voltage back; the controller is then
held without the reference's four reads of a graphics register, which a GPU that hangs may not answer), and
the reset itself holds a controller that still runs.

**Third run (2026-12-25, the same GPU, healthy): all of it passes.** The GPU was reset and started again by
steps, then once more with `si_reset` 2: each reset took 1.0 s, and the start by itself 0.4 s. A heavy scene is
drawn at 22.81 frames a second after each, as before the first, at the highest level and up to 71 C. No fault
and no refused interrupt was counted, and the GPU with the monitor ran on.

**A GPU hung on purpose (2026-12-25, bus 2, the same kernel): it comes back without a power off, twice.** First
a job that waits for a word that never comes (`tests/graphics/amdhang_si.c`), then a shader that never ends
(`tests/graphics/gl_hang.c`). Each time the driver gave the GPU up after ten seconds and the program's wait came
back; `si_render` 0 let the node go, with the engines left as they were, and `si_reset` 2 reset the GPU in 1.0 s
and started it in 0.4 s. Power management's controller answered every message while the engines hung. The heavy
scene was then drawn at full speed. This was done by hand: a program with the node open loses it, and a
context cannot yet be asked about the reset (`ENODEV`).

**The render node recovers in place (2026-12-25).** When a job makes no progress
for ten seconds the GPU is taken off the bus and all jobs count as finished, as before. A thread then does what was
done by hand: the reset, the engines, power management. Requests of programs wait meanwhile. The node, its
files, buffers and address spaces stay:

- The page tables are written again from the copies the driver keeps of them, and the pages that jobs tell
  programs in are put back in the driver's own address space.
- Jobs are numbered on from where they were, so that what a program waits for keeps its meaning.
- Video memory is taken as lost. The reference looks at 64 bytes of it to decide; here the log says how many page
  table entries differ after the reset, to know whether more can be kept.
- As in the reference, every context made before then is refused (`ECANCELED`) and is told why: a reset, video
  memory lost, and, for the one whose job hung, that it was the cause. A program makes a new context and
  fills its buffers again; one that cannot (most OpenGL programs without robustness) is ended by Mesa.
- The cause is the first job that had not finished. Until now it was the last one submitted, on all AMD GPUs. The
  guilty context is now refused on RDNA2 too, after a ring's reset as well.
- The driver's own copies and clears that a reset cut short are made again.

A program that has a buffer in video memory mapped can read or write it while the GPU is being reset; the reference
does not prevent that either. A GPU with a picture is still given up.

**On the Mac (2026-12-25, bus 2, `b920140d`): both hangs were recovered from without a hand.** With the job that
waits for ever, programs could go on 0.42 s after the GPU was given up; with the endless shader, 0.35 s. (The reset
itself takes 5 ms: the second it took by hand was the wait before a step.) `amdhang_si` was told what it should be: its
context guilty, the other not, video memory lost for both, both refused; a new context in the same open file then
wrote to the buffer mapped before the hang. The heavy scene ran at 22.80 and 22.81 frames a second after, 22.81
before, and on the GPU with the monitor at 22.77 to 22.79 throughout.

Not shown yet:

- Whether video memory survives. No entry of the 1024 looked at was lost, but all were one small program's table,
  of which one was in use. The second time there was no table left to look at.
- A program going on after another's hang. The one that drew beside the endless shader gave up by itself, for
  it waits ten seconds for a frame at most, as long as the driver does.

**Left:** those two; the GPU with the monitor.

## 19. Review of `drivers/gpu` against this design (2026-12-09)

Method: every path this document names was checked against the tree, every crate's dependencies and size
were listed, and the places where two drivers do the same job were read side by side. No production code
was changed.

### 19.1 Drift, corrected above

- **`sys/fence` does not exist.** Fences, timeline objects, reservations, sync files and the software sync
  timeline are modules of `sys/drm` (`syncobj.rs`, `resv.rs`, `sync_file.rs`, `sw_sync.rs`). Sections 3
  and 9 and the M-G.2 row now say so. There is no `FenceSignalCx` type; the rule of 5.3 is kept by
  the drivers' own signalling paths (checked by review, not by a type: see 19.3).
- **`lib/dp` does not exist.** DisplayPort AUX, DPCD and link training are inside
  `drivers/gpu/cix/sky1-dp-tx` (`aux.rs`, `dpcd.rs`, `link.rs`, with the simulator `sim.rs`). The first
  second user (the Radeon's DisplayPort, or a Mali board's) makes it a shared library; until then it stays.
- **`unsafe` is forbidden in `drivers/gpu`, and is:** every crate under it has `forbid(unsafe_code)` and no
  `unsafe` block. Section 9's table is right.
- **Not in the document at all:** `drivers/gpu/virtio/gpu` (the 2D, Venus and virgl driver, 3,700
  lines: only the phasing rows mention it), `drivers/gpu/vgapci` (the PCI attach glue for the Radeon),
  and `drivers/gpu/firmware/fb-console`. Sections for them are due: the virtio one is the render
  node's reference for a ring-fed device (5.3, 6) and is what the Venus work of M-G.3 added to.
- `drivers/gpu/drm/amd` in 18.1 is the *reference* tree's path, not ours.

### 19.2 Duplicated components, and where they belong

Ranked by how many drivers repeat them and how little differs:

1. **Publishing the DRM identity (`dri.rs`).** `panthor`, `linlondp` and `virtio-gpu` each carry a ~65-line
   `dri.rs` that adds `hw.dri.<unit>.busid`, `.modesetting` and `dev.drm.<minor>.busid`; the Radeon's
   `drmn/src/amd/rdna2/mod.rs` does the same inline. They differ by one flag and one string. This is
   `sys/drm`'s job: `DrmDriver` already knows its unit, its minors and whether it has a render node, so
   it can publish them when the card is registered (a `busid()` method, with `modesetting` from
   `kms()`). Four copies go.
2. **A fence that a device's answer completes.** `virtio-gpu`'s `Completion`, `panthor`'s `JobFence`,
   `drmn`'s `JobFence`, `sw_sync`'s `Point` and the syncobj `Done` all hold "a done flag or a number, a
   list of waiters to wake once, and a wait that sleeps on a queue with a timeout". The `register`
   race (finished before it was asked: wake at once) is hand-written in `Completion`; the others rely on
   their device's wake list. A `sys/drm::fence::Signal` (flag, waiters, `complete()`, a `wait` over a given
   `WaitQueue`) serves the flag-style fences, and is the type 5.3 asks for: `complete()` takes no lock
   that allocates. The number-style fences (a ring's sequence word) keep their `signaled`.
   **Done 2026-12-23** as `drm::fence` (5.3), for `virtio-gpu` and `sw_sync`.
3. **The fake mode of a display with no timings.** `gop-kms`, `amd/kms` (for its fallback) and
   `virtio-gpu` each build the same `Mode` for a width and height (sync equals active, 60 hertz, no
   blanking). `Mode::framebuffer(width, height)` in `sys/drm` replaces three.
4. **First-fit range allocators.** `virtio-gpu`'s `Region` (host-visible memory), `panthor`'s `VaRange`,
   the Radeon's `vram.rs` and `nvgpu`'s `mem::Region` hand out ranges first fit and coalesce. A page-granular
   `RangeAlloc` in `sys/vm::dma` (or `sys/drm`) with the host-visible one's tests serves all four; the Radeon's and
   panthor's keep their extra policy (alignment, per-VM state) on top.
   **Begun 2026-12-23**: `drivers/gpu/common/range-alloc`, used by the Intel driver; the four have yet to move to it.
5. **Ioctl argument access.** Every render driver (`virtio-gpu`, `panthor`, `amdgpu`'s `uapi.rs`, `nvgpu`) has
   its own `u32_at`/`u64_at`/`put_u32` over a byte slice. A small `drm::uapi::Args` reader/writer in
   `sys/drm` ends that, and is where bounds checks (no panics on user input) are done once.
6. **Mode-setting hand-off checks** are already shared (`kms-check`, `edid`, `drm-fourcc`): no change.

Not duplicates (different hardware, shared only in shape): the rings (`gcring`, `sdma`, panthor's `ring`,
virtio's queue), the page-table encoders, and the firmware loaders. Sharing these would be a premature
abstraction; the common surface is `DrmDriver`, `IoctlCx`, `Gem` and `Fence`, which they already use.

### 19.3 Order of work (no code yet)

1. Move the identity publication into `sys/drm` (item 1), deleting the four copies. It touches every
   card and needs the boot tier on both architectures and the Radeon's X870E check, so it goes with a
   phase's closing runs, not alone.
2. `Mode::framebuffer` (item 3; item 2 is done, see 5.3): small, and host-testable in `sys/drm`.
3. `RangeAlloc` and `Args` (items 4, 5), moving each driver over with its own tests as the guard.
4. Write the two missing sections (virtio-gpu; `vgapci`), and fold 19.1 into 3 and 9 once the moves land.

