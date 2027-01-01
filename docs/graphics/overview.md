# Graphics

Status: partly built

The kernel side of graphics and display: buffer memory, synchronization, job submission, mode setting and the user interface to them. Video codecs, NPUs and audio are out of scope. Per-GPU documents: [Sky1 display](sky1-display.md), [Panthor](panthor.md), [Radeon](radeon.md), [Southern Islands](southern-islands.md), [Intel UHD 630](intel-uhd630.md).

The interface is the Direct Rendering Manager (DRM) interface as FreeBSD's ports see it, implemented natively in Rust, with no LinuxKPI. libdrm, Mesa, wlroots, Sway and Xorg run from FreeBSD packages. Buffers are VM objects with a device pager (graphics execution manager, GEM), and display hardware is driven through a kernel mode setting (KMS) class.

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal | Why |
|---|---|---|
| G1 | FreeBSD's graphics userland runs unmodified | The ABI target is FreeBSD userland ([compatibility](../overview/compatibility.md)). Writing Vulkan and GL drivers is far beyond us; Mesa already has them |
| G2 | Drivers are safe Rust and follow the [driver model](../drivers/model.md) | Framework-owned lifecycle, gates, grants |
| G3 | No fence deadlock: the paths that signal fences cannot wait on memory reclaim | The defining bug class of GPU drivers |
| G4 | A device can go away: unbind, reset or hang recovery never leaves userland with memory the device can still reach, and never crashes the kernel | |
| G5 | Performance parity with FreeBSD and `drm-kmod` on the same machine, where FreeBSD has the driver | [Performance](../dev/performance.md) |
| G6 | Both ISAs from the first driver: nothing assumes x86 PAT, snooping or a discrete GPU | The Sky1 and Q8B GPUs are non-coherent |

### 1.2 Non-goals

- LinuxKPI and `drm-kmod`.
- Linux interfaces outside DRM (sysfs, udev, uevents, fdinfo, debugfs). Where userland needs what they give, we provide FreeBSD's equivalent (sysctl, devd).
- fbdev (`/dev/fb*`) for userland. The kernel console has its own path (§7.6).
- New userland graphics APIs.

## 2. User interface

- Device nodes `/dev/drm/<minor>`, with links `dri/card<N>` (primary: mode setting) and `dri/renderD<128+N>` (render only). Events are `read()` from the file; `mmap` uses offsets the driver returns; `poll` and kqueue work.
- **Request numbers use FreeBSD's `<sys/ioccom.h>` encoding**, not Linux's `_IOC`.
- **Structure rules are DRM's.** A shorter caller structure is zero-extended. A longer one is cut to the kernel's size and its tail ignored, as `drm_ioctl` does. A driver whose own requests need a zero tail checks it itself. Object arrays carry a stride.
- Structures are those of the MIT uapi headers, checked at compile time against the sizes a C compiler gives (`cargo xtask abi-check` cannot compare them, because the headers come from the libdrm port).
- **Driver names are Linux's** in `DRM_IOCTL_VERSION` (`simpledrm`, `virtio_gpu`, `panthor`, `amdgpu`, `i915`, `msm`), because Mesa selects its driver by them. Differences from `drm-kmod`'s names are recorded in [deviations](../overview/deviations.md).
- **Discovery is FreeBSD's.** libdrm finds devices by devfs name and by `hw.dri.<unit>.busid`, `hw.dri.<unit>.modesetting` and `dev.drm.<minor>.busid` (`pci:0000:7a:00.0`, `platform:panthor`), which `drm::Card::publish_bus_info` publishes.

**Why not a new interface.** It would need new Vulkan and GL drivers, or a translation layer in userland, for every GPU.

**Sources.** DRM's uapi headers, libdrm and Mesa (all MIT), wlroots, and the clean-room specifications in `~/Projects/OS/chinese-wall/specs/`. Kernel sources are used only where the file is MIT or BSD, checked per file. GPL-only DRM core and driver files are never read ([engineering](../dev/engineering.md)).

## 3. Architecture

```
userland   Mesa, libdrm, compositor or Xorg, igt
files      /dev/dri/cardN  /dev/dri/renderD*  |  dma-buf, sync file, syncobj descriptors
sys/drm    ioctl dispatch, GEM handles, PRIME, syncobj, fences, KMS core, vblank, master
sys/vm     buffer pages (VM object + device pager), combining frames; vm::dma, sys/iommu
drivers    gop-kms  virtio-gpu  panthor  linlondp+sky1-dp+phy  amdgpu  i915  nvgpu
common     edid  displayport  drm-fourcc  kms-check  range-alloc
```

| Crate | Contents | `unsafe` |
|---|---|---|
| `sys/drm` | DRM files and ioctls, GEM (`gem.rs`), dma-buf, syncobj, sync files, `sw_sync`, fences, reservations, KMS object model and atomic core, vblank, master, `DrmDriver` and the KMS traits | `deny(unsafe_code)` |
| `sys/vm` | VM objects and pager, write-combining frame pool, DMA | yes (it is the VM) |
| `drivers/gpu/common/{edid, displayport, drm-fourcc, kms-check, range-alloc}` | Pure logic, host-tested | forbidden |
| `drivers/gpu/*` | GPU and display drivers | forbidden (every crate has `forbid(unsafe_code)`) |

The GPU drivers `amdgpu`, `i915kms`, `nvgpu`, `panthor` and `linlondp` are loadable modules; `sys/drm`, `gop-kms` and `virtio-gpu` are built in ([modules](../drivers/modules.md)).

## 4. Memory

### 4.1 Buffer objects

A buffer is `drm::gem::Gem`: pages in a VM object at a fake file offset of its own. It is the single type behind GEM handles, dma-bufs, scan-out buffers and GPU allocations. Offsets start at 4 GiB and come from **one space for all cards**: a PRIME import keeps the exporter's offset, so per-card spaces would make imported buffers overlap a card's own.

`Placement { backing, cache, coherent }` is chosen **per buffer by the driver**, never assumed from the architecture.

| `Backing` | Used for | State |
|---|---|---|
| `System` | Unified-memory chips, and anything shared between devices | built (cache write-back or write-combined) |
| `Contiguous` | Hardware that cannot gather pages and has no translation | refused with `EOPNOTSUPP` |
| `DeviceLocal` | A discrete card's own memory | the generic core refuses it; the AMD drivers manage video memory themselves (`Gem::new_device`, `Gem::new_hidden`) |

- **Coherency.** `coherent: false` (Sky1's display and GPU, the Q8B) makes the core call `DrmDriver::sync_for_device` before a commit shows the buffer and `sync_for_cpu` before the processor reads what a device wrote. A snooping device costs nothing. Commits clean only the buffers the request names.
- **Lifetime.** A buffer is counted and held by handles, dma-buf files, CPU and device mappings and in-flight jobs. It may outlive the driver that made it; after the binding goes, its device mappings are gone and CPU faults on device memory deliver `SIGBUS`.
- **Pinning.** Built buffers keep their pages while mapped to a device; there is no general pin or eviction.

### 4.2 CPU mappings

- `mmap` of a DRM file at a returned offset resolves to the buffer (FreeBSD's `d_mmap_single` returning a VM object).
- The cache mode is fixed for the buffer's life.
- **The cache type belongs to the page frame, not the mapping** (as `pmap_page_set_memattr`). Both architectures leave memory mapped with two cache types undefined, and the kernel's direct map is a mapping. So a write-combined buffer is made of write-combined frames:
  - `PageOps::alloc_combining` takes them from a pool (`vm::typed`, `kernel/src/mm/combining.rs`) of blocks, 2 MiB where possible (a whole direct-map leaf). Adding a block rewrites its direct-map entries, flushes all CPUs' translations, then writes its lines back out of the caches.
  - Freed frames stay in the pool and count as free. Unused blocks are made write-back again and returned when the page daemon or an allocation is short. A drop may happen where other CPUs cannot be waited for, so it never changes a type.
  - Kernel access goes through the direct map with the same type: reads are slow, and there is no cache maintenance.
  - `/dev/mem` maps a frame with the type it has at first touch. A page copied on fork out of a buffer is ordinary.
  - On Arm a large leaf in use is split through an invalid entry. The entry is written through another address and a faulting access from another CPU is retried (`mmu::retry_fault`). Nothing the exception entry touches before saving state may be in the direct map.
- Population is at fault time under the object lock, never under a fence wait.
- A read-only page of a granted register window (Mali's flush ID) is served to userland by `DrmDriver::mmap_special`.

### 4.3 Device address spaces

GPUs translate through their own page tables, or a system IOMMU context. Today each driver owns its GPU page tables (`panthor::mmu`, the AMD `vm.rs` and `page_table`, the Intel `space`), in safe Rust over DMA memory; those in the Arm long-descriptor format share one walker, `pt::indirect`. The Adreno's driver also programs the SMMU that serves its GPU alone (`adreno::smmu`). Display engines behind an SMMU use `vm::dma` domains ([IOMMU](../drivers/iommu.md)).

Designed, not built: one `IoAddressSpace<F: PteFormat>` in the DMA layer for every format (Mali AArch64 tables, Adreno per-process SMMU switching, AMD GPUVM; the SMMUv3 stage-1 format is AArch64 too), with opaque `BusAddr` values writable only into a PTE or an address-typed register field, asynchronous bind and unbind with fences (page-table memory allocated before the operation enters the signalling path), and fixed windows and holes as constraints on the IOVA allocator. Drivers never see physical addresses.

### 4.4 Sharing: dma-buf

- A dma-buf is its own file type (`DTYPE_DMABUF`, 17; an AbyssBSD addition, since FreeBSD keeps these inside LinuxKPI). It passes over `SCM_RIGHTS`, can be mapped and works with kqueue. `procstat -f` shows it as unknown.
- `PRIME_HANDLE_TO_FD` and `PRIME_FD_TO_HANDLE` export and import. Importing a buffer the file already has returns the same handle.
- A device-local buffer shared with another device moves to system memory (`DrmDriver::move_to_share`), unless the driver shares in place (`shares_in_place`), in which case another card gets `EOPNOTSUPP`.
- The producer's fence is the hand-off. If the consumer does not snoop, the producer's completion includes the cache clean.
- Each buffer has a reservation (§5.1), so userland without explicit sync gets correct ordering.

### 4.5 Reclaim

Designed, not built: evictable buffers register with pageout as a reclaim source (video memory evicted, system pages swapped). Reclaim may wait on fences, so nothing that signals a fence may wait on reclaim (§5.3).

## 5. Synchronization

### 5.1 Objects

| Object | Code | What it is |
|---|---|---|
| `Fence` | `syncobj.rs` | One-shot completion with an error. `Fence::register(Arc<dyn Wake>)` wakes from thread context when it may have finished; `set_deadline` passes a waiter's deadline to the driver |
| SyncObj | `syncobj.rs` | A container: binary (one fence, point 0) until a point above 0 is put in, then a timeline, a map from 64-bit point to fence whose points only grow (`EINVAL` otherwise). A point is finished when its fence and all earlier ones are |
| SyncFile | `sync_file.rs` | A descriptor holding fences (`DTYPE` 18, `KF_TYPE_SYNCFILE`) |
| SyncObj descriptor | | `DTYPE` 19, `KF_TYPE_SYNCOBJ` |
| `Reservation` | `resv.rs` | Per-buffer fences by use (write or read), marked if external |
| `sw_sync` | `sw_sync.rs` | `/dev/sw_sync`, a root-only timeline device made with the first card, for tests |

Syncobj requests: create, destroy, wait, reset, signal, `TIMELINE_SIGNAL` (0xcd), `TIMELINE_WAIT` (0xca; `WAIT_ALL`, `WAIT_FOR_SUBMIT`, `WAIT_AVAILABLE`), `QUERY` (0xcb: last finished point, or with `LAST_SUBMITTED` the last put in; a binary object is at 0), `TRANSFER` (0xcc: waits up to 10 s for submission with `WAIT_FOR_SUBMIT`), `HANDLE_TO_FD`/`FD_TO_HANDLE`, and `SYNCOBJ_EVENTFD` (0xcf, allowed on render nodes: adds one to an eventfd when the point finishes, or with `WAIT_AVAILABLE` when a fence is there). `DRM_CAP_SYNCOBJ_TIMELINE` is 1. Waiting for a point past the last needs `WAIT_FOR_SUBMIT`. Waits take absolute `CLOCK_MONOTONIC` deadlines. `WAIT_DEADLINE` (flag 8) tells each unfinished fence the deadline once; other flags are `EINVAL`.

- `HANDLE_TO_FD` with no flags exports the object itself, so a signal through either handle is seen through the other. With `EXPORT_SYNC_FILE` (and `TIMELINE` for a point) it exports a sync file; an empty syncobj is `EINVAL`. `FD_TO_HANDLE` with `IMPORT_SYNC_FILE` puts the file's fence in the named syncobj, or a new one for handle 0.
- A sync file answers `poll` (`POLLIN`) and `EVFILT_READ` (data 1 when finished), has no `read` or `write`, and takes `SYNC_IOC_MERGE` (a fence held by both counts once) and `SYNC_IOC_FILE_INFO` (name, status, count, then 72-byte records).
- `DMA_BUF_IOCTL_EXPORT_SYNC_FILE` gives the fences a reader (the writers') or writer (all) must wait for; `IMPORT_SYNC_FILE` adds a fence as reader's or writer's, marked external.
- A timeline drops its leading finished points at every new point, and a wait covers only unfinished ones. Keeping them made every frame wait on every earlier frame.

### 5.2 Locking several buffers

Designed, not built: a wound-wait mutex with an acquire context (`WwMutex`, `AcquireCx`, checked by witness) for submissions that lock overlapping reservation sets. FreeBSD has no counterpart outside LinuxKPI.

### 5.3 The signalling rule, and who may finish a fence

Between publishing a fence and signalling it, code must not:

- allocate with a call that may sleep for reclaim;
- take a lock that is ever held while allocating that way;
- wait on another fence that could depend on this one.

Each driver's signalling path keeps these; they are checked by review.

**Finishing is a type** (`drm::fence`). `completion()` gives a fence and its `Completer`:

- `complete` and `fail` use it up, so a fence finishes once;
- dropping it fails the fence with `ECANCELED`, so no one waits forever;
- whoever keeps a `Completer` for a device also keeps a deadline;
- `Fence::outcome` says how a fence ended; a sync file's status is the negative error.

`tools/modelcheck` (`tests/fence.rs`) checks the hand-over between finishing and asking to be told.

| Fence | Finishes by | If the device never answers |
|---|---|---|
| `virtio-gpu` fenced command | `Completer` held with the command; an error answer fails it | `ETIMEDOUT` after 120 s with no answer at all; what the command holds stays the device's. `stop` resets the device, then drops the rest |
| `/dev/sw_sync` | `Completer` on its timeline | Closing the timeline drops them |
| Radeon job | Ring's number in memory | No progress for 2 s: the ring is reset and its jobs count as finished |
| Panthor job | Queue's number in memory | No job finished for 5 s: the group is terminated and its jobs count as finished ([panthor](panthor.md) §4); dead firmware gets a GPU reset, then errors (§7 there) |

Number-style fences have no completer (the device writes the number, and one store finishes many jobs) and do not report failures through `outcome`; a program learns of a lost job from the driver's requests.

Designed, not built: a context token (`FenceSignalCx`) that denies a `Sleepable` between arming and finishing a job, with witness treating "finishing a fence" as a lock class.

## 6. Job submission

Each render driver does its own queuing, dependency waiting and timeouts through `DrmDriver::ioctl_cx`. The interfaces are panthor's, `amdgpu`'s, `i915`'s and `virtio_gpu`'s.

Designed, not built (a common part in `sys/drm`): an entity per queue with DRM priority rules; a job held until its in-fences signal (a fence callback, not a sleeping thread); `RenderDevice::run(job, &mut FenceSignalCx) -> Fence` for the ready job; per-job deadlines with `timed_out` recovering in place and banning the guilty context (`ECANCELED`); no thread hop on the submit path (the ioctl thread rings the doorbell unless a dependency is pending); render drivers `Concurrency::Concurrent`.

## 7. Display (KMS)

### 7.1 Object model

The atomic KMS model: display controllers (CRTCs), planes (primary, overlay, cursor), encoders and connectors, with typed properties. Userland sees DRM object IDs, property IDs and blobs. Legacy ioctls are implemented over atomic commits.

### 7.2 Hardware traits and aggregates

A driver implements the traits in `sys/drm/src/kms.rs`: `CrtcHw` (check, commit, vblank), `PlaneHw` (formats, modifiers, scaling, check, commit, `immediate`), `EncoderHw` (`check(mode)`, `enable`, `disable`), `ConnectorHw` (`detect`, `modes`, `edid`, size). `check` lets a mode a connector cannot carry be refused before anything is switched off. Display hardware may be several drivers: on the Sky1 the display processor waits for the transmitter of its number and registers the card when the output exists ([Sky1 display](sky1-display.md)). A member that detaches takes the card down first, through its gate.

Designed, not built: `PanelHw` and `BacklightHw`, and a synthetic aggregate node that attaches when its members have and builds the object graph from firmware.

### 7.3 Atomic commits

- `check` is pure: `drivers/gpu/common/kms-check` validates generic rules (modes, plane geometry and clipping, routing); a driver's `check` adds hardware limits.
- A nonblocking commit does not make the caller wait: a thread per controller waits for the buffers' fences and programs the hardware (`sys/drm/src/later.rs`). The new state counts at once, and another commit to that controller gets `EBUSY` until the frame shows.
- Each plane has `IN_FENCE_FD` (the descriptor becomes the sync file's fence, waited for up to 10 s; never held in state; reads back -1). `OUT_FENCE_PTR` is not built.
- The hardware is programmed under a sleeping lock (`drm commit`, level 240), so controllers and encoders may ask firmware for clocks and resets (`enable` and `disable` take `Sleepable`). No spin lock is held over them; the vertical blank handler never takes the commit lock.
- Vertical blank, flip-complete and `CRTC_SEQUENCE` events are read from the DRM file. A driver with a frame interrupt calls `Kms::vblank` from its interrupt thread, never the filter, because sending an event locks the watching kqueues. Without one, the core times frames.
- A closing file's cursors and overlays go with the next commit (`Kms::release_file`), so a dead client's cursor does not come back.

### 7.4 Connectors, hot plug and EDID

- A hot-plug interrupt is handled in a thread. It tells devd and libudev-devd with `!system=DRM subsystem=CONNECTOR type=HOTPLUG cdev=dri/card<N> connector=<id>`, as `drm-kmod` does; wlroots takes this as a hot plug.
- `drivers/gpu/common/edid` parses the base block and CTA-861 extensions (and makes the ELD for audio). Monitor data is untrusted: malformed data is an error, never a panic.
- DisplayPort messages, receiver registers and link training are `drivers/gpu/common/displayport`, over a trait for the transmitter (used by the Intel and AMD Southern Islands drivers, and in part by Sky1).
- The connector's `EDID` property reaches programs.

Designed, not built: DisplayPort over USB-C (a Type-C event provider and PHY lane leasing).

### 7.5 Firmware handover

UEFI leaves a display running, and the design keeps it lit.

1. At boot the kernel console draws on the firmware framebuffer (`drivers/gpu/firmware/fb-console`).
2. `gop-kms` (`drivers/gpu/firmware/gop-kms`, driver name `simpledrm`) is a minimal card over that framebuffer: one controller, one plane, one connector, the current mode only. It gives compositors `card0` on any UEFI machine and in QEMU.
3. A native driver for the same output adopts the running state where it can (no reset, read the mode and scan-out address) and retires the firmware card (`drm::retire_firmware_cards`) once its own is registered. If nothing could be shown, the firmware's picture stays.
4. The console moves with it (§7.6).

### 7.6 Kernel console

As FreeBSD's `vt`, a KMS device publishes a console framebuffer and `vt` switches to it, and back if the device detaches. While a DRM master holds the display, `vt` stops drawing (`KD_GRAPHICS`). Panics take the display back: `DrmDriver::panic_restore` runs for every card after the other CPUs are stopped, and takes no lock and waits for nothing. `DrmDriver::last_close` brings the console back when the last client leaves.

### 7.7 Backlight

Designed, not built: FreeBSD's `backlight(9)` devices (`/dev/backlight/backlight<N>`), also a connector property.

## 8. Device files and policy

- Nodes are `root:video` (gid 44), mode 0660.
- The first file to open a card with no master becomes master. `SET_MASTER` and `DROP_MASTER` need the superuser, or that the file was master before in the same process (`EACCES`); `SET_MASTER` is `EBUSY` while another file is master.
- Leases (`MODE_CREATE_LEASE` and the rest) answer `EOPNOTSUPP`.
- Render nodes never set modes and never authenticate.
- Designed (not verified): render node, dma-buf and sync file work in Capsicum mode; jails see nodes only if devfs rules expose them.

## 9. Drivers

| Driver | Hardware | State |
|---|---|---|
| `gop-kms` | Any UEFI machine, QEMU, bhyve | built |
| `virtio-gpu` | QEMU (§10) | 2D and Venus built |
| `linlondp` + `sky1-dp` + PHY | Orange Pi 6 Plus | mode setting built ([Sky1](sky1-display.md)) |
| `panthor` | Orange Pi 6 Plus, Mali-G720 | built ([panthor](panthor.md)) |
| `amdgpu` (RDNA2) | X870E Radeon 610M; Navi 22 not started | built ([Radeon](radeon.md)) |
| `amdgpu` (Southern Islands) | Mac Pro 2013 FirePro D700 | built ([Southern Islands](southern-islands.md)) |
| `i915` | Intel UHD 630 | built ([Intel](intel-uhd630.md)) |
| `nvgpu` | RTX 4070 | identified; video BIOS and firmware read; GSP boot not built ([platforms](../hardware/platforms.md)) |
| `msm` | Adreno 690 and the display processor, Radxa Dragon Q8B | rendering built; the display is firmware's, taken over in its mode ([platforms](../hardware/platforms.md)) |

`drivers/gpu/vgapci` attaches display-class PCI functions and adds the child driver (`drmn`), as FreeBSD's `vgapci` carries `drmn0`. It maps the BARs each family needs (AMD RDNA2: registers, doorbells, video memory; Southern Islands: registers BAR 2, video memory, 40-bit DMA tag, one MSI; Intel: BAR 0 registers and page table) and enables one MSI message (`hw.vgapci.msi`), calling the sink the GPU driver registers.

## 10. virtio-gpu

`drivers/gpu/virtio/gpu` (`virtio_gpu`; virtio 1.2 §5.7; FreeBSD's `virtio_gpu(4)` drives the console only). One scan-out, the first enabled; sizes up to 8192. It works behind an IOMMU.

### 10.1 Display

- Mode setting over copies of guest buffers, a hardware cursor (cursor queue and plane with hot-spot properties), and resizes: the device's configuration change is a hot plug.
- The console draws into a driver-owned framebuffer that a thread has the device copy 25 times a second. With no firmware framebuffer, `vt` starts on it, so messages before attach are not on screen. Only `virtio-vga` retires the firmware card.

### 10.2 3D (Venus and virgl)

`render3d.rs` serves what Mesa's Venus driver asks (`virtgpu_drm.h`): a render node, contexts for the host's capability sets, command streams, host-allocated blob resources mapped into the host-visible region, fenced `EXECBUFFER` with sync files and timeline syncobjs, PRIME of blobs, and the classic `virgl` 3D resources. The control queue has 256 entries (64 starved timeline waits). An unmap is not finished until the host answers, so a map that finds the region full waits for it.

- Stock 15.1 packages have no Venus. Tests use Mesa 26.2.2's driver built in the guest (`tests/graphics/venus/guest-mesa.sh`, one FreeBSD thread-identifier fix).
- wlroots enables explicit sync only on Linux. `tests/graphics/venus/guest-wlroots.sh` carries the patch the port needs; the kernel needs none. Venus clients still use implicit sync (Mesa's choice).
- Classic `virgl` resources cannot cross to the Venus context, because QEMU gives virglrenderer no GBM device; Sway on `WLR_RENDERER=vulkan` uses GBM on Zink.
- `cargo xtask run --venus` and the recipes are in `tests/graphics/README.md`.

Verified in QEMU 11.1.3 on x86_64 and aarch64 (emulated): `vulkaninfo`, compute, Sway on the Vulkan renderer, `vkcube`, glmark2 on Zink. The Vulkan conformance suite (CTS 1.4.7.1, host RADV) has no failures except two calibrated-timestamp cases (FreeBSD has no `CLOCK_MONOTONIC_RAW`).

## 11. Testing and acceptance

**Acceptance capture.** Each step that puts a display up is accepted with stock FreeBSD packages (`sway foot fastfetch glmark2 grim seatd`), no AbyssBSD patches or settings beyond `WLR_RENDERER`: a `grim` screenshot of Sway on the machine under test, showing

1. a `foot` terminal running `fastfetch` (which names FreeBSD, because `uname -s` stays FreeBSD);
2. `glmark2-es2-wayland -b jellyfish:show-fps=true --run-forever`.

The log records glmark2's `GL_RENDERER` and Sway's renderer. `cargo xtask graphics` runs it in QEMU; captures and scripts are in `tests/graphics/`. Scoria is not part of this.

| Step | Work | Exit | State |
|---|---|---|---|
| M-G.1 | `sys/drm` core, `gop-kms`, console handover | capture on `gop-kms` in QEMU and on the reference machines, software rendering | built; reference machines still to check |
| M-G.2 | fences, syncobj, sync files, dma-buf, `virtio-gpu` 2D | igt core tests pass; capture on 2D | met |
| M-G.3 | Venus, DRM format modifiers | `vkcube`, CTS subsets, accelerated capture (Vulkan, Zink) | passes in QEMU on x86_64 and emulated aarch64; a run on KVM hardware and the wlroots patch in the port left |
| M-G.4 | Sky1 display | native mode setting, hot plug, backlight, capture | mode setting and hot plug built; backlight skipped (no panel) |
| M-G.5 | `panthor` | panvk `vkcube`, CTS subset, accelerated capture | **not met with stock packages** ([panthor](panthor.md) §5); ship patched Mesa and libdrm |
| M-G.6 | RDNA2 | parity with `drm-kmod` on X870E and Z690-A, Sway on RADV | 610M runs GLES at parity; Vulkan capture and Z690-A left |

- **Host tests:** `edid`, `kms-check`, the Sky1 and Intel and AMD drivers against register models and captures, `tools/modelcheck` for fences.
- **igt** (`tests/graphics/igt`): on `virtio-gpu` there is no FreeBSD result to compare with, so a run passes if every failure is in `igt/known-failures.txt` (Linux-only behaviour) and each listed case still fails. Where FreeBSD has the driver, per-case comparison with `drm-kmod`.
- **Conformance:** igt for DRM and KMS, Vulkan CTS and dEQP for Mesa.
- **Detach stress:** unbinding a GPU under load leaves no mapping the device can reach; userland sees `ENODEV` and `SIGBUS`.
- A display-changing command on a physical machine runs only after the user agrees to it, one command at a time, never bundled with its pre-check.

## 12. Performance

Components are compared with FreeBSD and `drm-kmod` on the same machine under the [2% component gate](../dev/performance.md): `drm.submit` (submit and latency of empty and small jobs), `drm.bo` (create, map, fault, free), `drm.prime`, `drm.flip` (page-flip latency, compositor frame time), `drm.fence` (wait on signalled and just-signalled fences). Application benchmarks (`vkmark`, `glmark2`) are diagnostics. Tools: `tests/perf/graphics/drmbench.c`.

Where FreeBSD has no driver there is no baseline; results are recorded and do not gate until a rule exists.

Current results are in the per-GPU documents.

## 13. Not built and open

- Common job scheduler, `IoAddressSpace`, `WwMutex`, `FenceSignalCx`, reclaim, pinning, `Contiguous` backing (§4 to §6).
- Leases, `OUT_FENCE_PTR`, backlight, the aggregate node, `kern.abyss.drm.*` per-file and per-device accounting sysctls, runtime GPU frequency scaling (`PerfDomain`), thermal capping.
- Display Stream Compression, MST, VRR, HDR, colour management.
- Video codecs (V4L2 memory-to-memory has no FreeBSD kernel counterpart) and NPUs need their own interface design.
- After a disable, the first `swaymsg output enable` fails on the X870E and the Sky1 display.
- Duplication to remove: the sysctl publication in each driver (`publish_bus_info` exists), the fake mode of a display with no timings (`gop-kms`, `amd/kms`, `virtio-gpu`), first-fit range allocators (`range-alloc` is used by Intel only; `virtio-gpu` `Region`, panthor `VaRange`, AMD `vram.rs`, `nvgpu` `mem::Region` are separate), and per-driver ioctl argument readers. Rings, page-table encoders and firmware loaders are not duplicates.
