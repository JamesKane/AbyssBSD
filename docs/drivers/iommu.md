# IOMMU: DMA translation through the SMMUv3

Status: partly built

DMA translation on arm64 through the SMMUv3 as the IORT describes it: the framework (units, domains,
contexts, IOVA allocation), the `Iommu` backend of `vm::dma`, MSI through translation and the
hardware driver. PCI DMA and MSI translation are built; named components and x86 IOMMUs are not, and
an SMMUv2 is only identified (§8.2, §9).

Behavior reference: sys/arm64/iommu (smmu.c, smmu_acpi.c, iommu.c, iommu_pmap.c), sys/dev/iommu
(busdma_iommu.c, iommu_gas.c), sys/arm64/acpica/acpi_iort.c, gicv3_its.c (`gicv3_iommu_init`). The
hardware references are IHI 0070 (SMMUv3), DEN 0049 E.e (IORT) and IHI 0069 (GICv3).

## 1. Why, and what for

### 1.1 The defect

On the Orange Pi 6 Plus (CIX Sky1), RAM lies below `0x8_0000_0000` plus 2 GiB at `0x80_0000_0000`.
Untranslated PCIe DMA to the high region does not reach it: it lands elsewhere, corrupts memory
silently and can hang the board. Firmware gives no warning (the IORT root complex's memory address
size limit is 0 and the host bridges have no `_DMA`), so neither the direct nor the bounce backend
has a limit to honor. Translation fixes it: IOVAs are low and the SMMUs output 40-bit physical
addresses. A board-specific DMA limit would be a workaround, so there is none.

### 1.2 Goals

- DMA from PCIe devices is translated where an SMMU attaches, so all RAM is usable.
- FreeBSD's device tree and knobs: `smmu0`, `smmu1` under `acpi0`, `%iommu` on both ISAs (§4.2).
- Derived ordering: no translated device starts DMA before its SMMU has settled (§4.3).
- Drivers do not change. Translation lives in the broker and `vm::dma`.
- Confinement: a translated device reaches only what is mapped for it, and a mapping is gone before
  the CPU takes a buffer back (§4.5).
- Performance parity with a FreeBSD that translates too (§10).

### 1.3 Non-goals

Named components (display controllers, NPU, ISP behind `smmu1`) until they have drivers; x86 DMAR
and AMD-Vi, interrupt remapping, SMMUv2, stage 2, ATS, PRI, PASIDs, hotplug and IOMMU groups (§9).

## 2. FreeBSD's design

### 2.1 The pieces

| Piece | Role |
|---|---|
| `smmu` ACPI attachment (smmu_acpi.c) | `identify` adds one child of `acpi0` per IORT SMMUv3 node: memory `0x20000` and IRQs event, PRI, sync, gerror |
| `smmu` hardware (smmu.c) | Stream table, command and event queues, ASIDs, context descriptors, TLBI and sync, errata |
| Framework (arm64 iommu.c) | Unit registry. **One domain per context** |
| I/O page tables (iommu_pmap.c) | VMSAv8-64 stage 1, 4 KiB granule, 48-bit |
| busdma backend (busdma_iommu.c) | `iommu_get_requester` walks bridges; `hw.busdma.*` disables per requester |
| IOVA allocator (iommu_gas.c) | Address-ordered first fit with guard pages, reserved and identity regions, the MSI page |
| MSI (gicv3_its.c) | Maps the page holding `GITS_TRANSLATER` into the device's domain |

A driver's first `bus_get_dma_tag` finds the unit through the IORT, creates the context and domain
and writes the stream table entry; loads allocate IOVA space and map; unloads unmap, TLBI, sync.

### 2.2 Defaults

Stock arm64 `GENERIC` has no `options IOMMU`, so it does not translate. amd64 `GENERIC` has the option
but `hw.dmar.enable` and `hw.amdiommu.enable` default to 0, so x86 runs untranslated too. The
board's comparison FreeBSD is `GENERIC-HMP-IOMMU` with `hw.iommu.dma=1` and
`hw.smmu.bypass_named=0`.

### 2.3 Lessons from the board's FreeBSD port

| Finding | Rule here |
|---|---|
| Queue entry stores were not ordered before the `PROD` write; sleeping in sync waits throttled a NIC | §4.7: store barrier, slot published under the lock, sync waits spin |
| Context references were not counted, so a second lookup freed a live context | §4.4: reference-counted |
| A request inside a host bridge window goes to the device there, not to memory | §4.6: domains reserve the bridge's windows |
| Without RMR, firmware framebuffer scanout faulted; with translation off an enabled SMMU aborted all DMA | §4.9, §4.12 |
| Freeing a domain holding reserved regions asserted | §4.6: a domain drops its reservations |
| busdma_iommu did no cache maintenance | `vm::dma` syncs by the tag's coherency whatever the backend |
| With PCIe relaxed ordering an NVMe completion overtook its data; the late data faulted and was lost | §4.4: clear relaxed ordering on translated functions |
| Mapping DMA pages as Device memory made the NPU ten times slower | §4.7: Normal memory attributes |
| Context descriptors left the table walk non-cacheable on a coherent SMMU | §4.7: write-back walk attributes |
| Reserving a region starting at IOVA 0 looped forever | §4.6: tested |

## 3. The board

### 3.1 What the IORT says

`tests/corpus/acpi/opi6p/iort.dat` (revision 5):

| Node | Facts |
|---|---|
| ITS group | One ITS, id 0 (`0xe050000`; doorbell page `0xe060000`) |
| SMMUv3 id 0 | Base `0xb010000`, coherent. GSIVs event 107, PRI 116, gerror 112, sync 108. ID mapping `0x0–0xffff` → ITS |
| Root complex | Segment 0, coherent, ATS supported, memory address size limit 0. RIDs `0x0–0xffff` → SMMU 0, stream ID = RID |
| SMMUv3 id 1 | Base `0xb1b0000`, coherent. GSIVs 141, 150, 146, 142. No MSIs |
| Named components | `DPU0`–`4` (5 streams each), `AEU0`–`4`, `NPU0`, `ISPM`, `CBD0`, `CBD2`, all on SMMU 1, streams `0x0–0x22`, 40-bit limit |
| RMR | `0x8480_0000` + 8 MiB (firmware framebuffer), Normal non-cacheable, remapping permitted, 10 streams on SMMU 1 (`0x0, 0x1, 0x6, 0x7, 0xc, 0xd, 0x12, 0x13, 0x18, 0x19`) |

All three PCIe host bridges are segment 0 on disjoint bus ranges, so one root-complex node serves
them and RIDs are unique. xHCI, HDA, the DMA-350 and audio are not in the IORT: no SMMU translates
them and they use physical addresses.

### 3.2 What FreeBSD and Linux show

- FreeBSD: `smmu0` and `smmu1` under `acpi0` after `gic0`, `pnpinfo unknown`, three interrupts each
  (no PRI); `smmu1: 10 streams bypassed (reserved memory)`; `relaxed ordering disabled` on NVMe and
  `rge`; `dev.smmu.N.dma: 1`; `%iommu` `rid=0xc100` on every PCI device (amd64 too).
- Linux (ground-truth output only): both SMMUs have 40-bit output, a two-level stream table with a
  32-bit stream ID space (so a linear table is impossible), wired edge-triggered interrupts, strict
  invalidation; HTTU present but overridden.

## 4. The design

### 4.1 Crates and layering

| Crate | Contents | `unsafe` |
|---|---|---|
| `lib/firmware/acpi-tables` (`iort`) | SMMUv3, root complex, named component and RMR nodes; stream and ITS lookups | forbidden |
| `lib/cpu/iommu` | IOVA allocator, SMMUv3 formats (STE, CD, commands, events), IDR decoding, a host model of the SMMU | forbidden |
| `lib/cpu/pt` | Stage-1 SMMU page table format | forbidden |
| `sys/vm::dma` | `Backend::Iommu` and the `IoDomain` trait | yes |
| `sys/bus` | `Iommu` provider, translation record per node, `EdgeKind::Settle` (in `devtree`) | small |
| `sys/iommu` | Units, domains, contexts, IOVA spaces, and the I/O page tables (its `unsafe`: hardware walks them) | yes |
| `drivers/iommu/smmu` | Registers, queues, stream table and CDs, commands, sync, events, errata. In the aarch64 table only | forbidden |
| `kernel/src/its.rs`, `sys/pci` | Compose MSI messages through the function's context | — |

Hardware is in the driver, policy in the framework, and driver crates hold no `unsafe`.

### 4.2 The device tree

- `acpi0` adds one `smmu` child per SMMUv3 IORT node, after the namespace's devices (where FreeBSD's
  identify children go), as `Ident::AcpiChild` (pnpinfo `unknown`). Units follow IORT order, so
  `smmu0` is `0xb010000`.
- Resources: memory `0x20000` and four IRQs (event, PRI, sync, gerror), edge, active high (ACPI
  gives no trigger). They are added only if all four GSIVs route; an SMMU signalling by MSI then
  fails to claim them and its consumers go untranslated.
- A unit the firmware lists but keeps for itself gets no child, its registers are not read, and its
  consumers go untranslated. Nothing in the table marks one, so the platform names it
  (`PlatformSource::kept_smmus`): the SC8280XP's PCIe SMMUv3, which Qualcomm's hypervisor owns.
- Attach claims memory and the event, sync and gerror lines; sync has no handler. Probe accepts
  architecture model 0 only. The announce line is `smmuN: <ARM System Memory Management Unit> on
  acpi0` (no resource list, unlike FreeBSD). Nothing becomes a child of an `smmu`.
- The driver refuses a voluntary detach (`EBUSY`), so `devctl detach smmu0` cannot take the PCI
  tree with it.
- Sysctls: `dev.smmu.N.dma`, and on arm64 `hw.iommu.check_free`, `hw.iommu.relaxed_ordering`,
  `hw.smmu.bypass_named`.
- `%iommu` is `rid=%#x` for every PCI function on both ISAs, translated or not, fixed at attach. The
  RID comes from the requester walk (§4.4), carried down: each PCI bus records what the walk does
  above it (`pci::requester::Upstream`).

### 4.3 Ordering: IORT edges and the `Settle` kind

`acpi0` adds edges with `Origin::Iort`: `smmuN` → each PCI host bridge of a segment whose
root-complex node maps to it (PCI functions are its descendants), and → each named component it
translates. The kind is **Settle** ([model.md](model.md) §6.1): the consumer waits until the SMMU has
attached, failed or been matched by no driver, then attaches anyway. Required would strand the PCI
tree, and the root disk, if the SMMU failed; FreeBSD then runs untranslated, and so does AbyssBSD
(the consumer gets the backend it would have had without an IOMMU). Settle is soft for cycle
breaking. The ITS and GIC are set up before the bus and add no edges.

### 4.4 Units, domains, and contexts

- **Unit**: an attached `smmu` publishes the `bus::iommu::Iommu` provider, whose one method is
  `context(stream, &ContextRequest)`.
- **Translation record**: the ACPI bus records `bus::iommu::Translation` on a node
  (`set_dma_translation`), inherited by descendants: for a host bridge, the root-complex mappings to
  the unit and the bridge's produced memory windows (QEMU maps only buses 0 and 1 through its SMMU);
  for a named component, the SMMU and stream IDs. A RID no mapping covers is untranslated; a device
  two SMMUs claim keeps the first.
- **Requester** (`iommu_get_requester`): a PCIe function is its own; behind a PCIe-to-PCI bridge it
  is (secondary bus, 0, 0); behind a conventional bridge it is the bridge. The stream ID is the RID
  through the mapping. Phantom functions and DMA alias quirks are not handled.
- **One domain per stream**, each with its own ASID, CD, page tables and IOVA space.
- **Context creation**: at the node's first need (`dma_tag` or MSI allocation). The first request for
  a stream decides it: translated when the unit translates, the request wants translation and
  `hw.busdma.pciD.B.S.F` (else `hw.busdma.default`) is not `bounce`; pass-through (STE bypass)
  otherwise. A later request for physical addresses always gets pass-through (a direct tag), leaving
  the stream as it is. A function no driver takes keeps an invalid STE and its DMA aborts.
- **Virtio**: a device without `VIRTIO_F_ACCESS_PLATFORM` uses physical addresses whatever the
  platform does, so `virtio_pci` asks for a pass-through context before setting up MSI-X
  (`offers_access_platform`, then `iommu_context_pass_through`); otherwise it gets a translated one.
- **Lifetime**: domains are reference counted (tags, coherent memory, pools, the unit's context
  table). A context lives as long as its unit, so it survives detach and re-attach. Deleting one with
  its node needs node deletion (not built); `smmu::release_context` does it for tests.
- **Relaxed ordering**: when a PCIe function gets a translated context, a hook clears
  `DEVCTL.RO` and prints `<dev>: relaxed ordering disabled (IOMMU translation)` if it was set.
  `hw.iommu.relaxed_ordering=1` keeps it.

### 4.5 The `Iommu` backend of `vm::dma`

```rust
pub trait IoDomain: Send + Sync {
    fn reach(..);      // first physical address the unit cannot output
    fn map(..);        // physical ranges at one IOVA range, per the constraints; never sleeps
    fn unmap(..) -> Reach; // unmap, invalidate, wait, then free the IOVA range
    fn doorbell(pa);   // bus address of the MSI doorbell page in this domain (§4.8)
}
```

- `DmaTag` gains `Backend::Iommu` with a reference to its domain (so tags are `Clone`). Constraints
  apply to **bus** addresses: `addr_bits` bounds the IOVA, so a translated tag never bounces for
  reach, and memory comes from anywhere below the unit's output range.
- `map` covers the buffer with one page-aligned IOVA range at its page offset, so a scattered buffer
  is one segment. A buffer is mapped in place only if its pieces meet at page boundaries, its pages
  are within reach and its start meets the alignment; otherwise it is bounced, and the bounce pages
  are mapped. A boundary constraint is given to the allocator only if the buffer fits in one boundary
  unit; otherwise segments are split.
- **Rule 2** ([model.md](model.md) §8.4): a buffer that is not `DmaBuf::payload_only` is mapped in
  place only if every range is whole pages; otherwise it is bounced. `PageRun` and `IoBuf`'s lent and
  fresh pages (buffer cache) are payload only. `vtnet` copies transmit frames into a heap buffer,
  which is bounced.
- **Unmap is strict**: PTEs cleared, `CMD_TLBI_NH_VA` per page (or one `CMD_TLBI_NH_ASID` past 512
  pages), one `CMD_SYNC`, then the IOVA range is freed. If the sync is not confirmed the range is
  never reused. There is no deferred invalidation: it would hand the CPU a page the device can still
  reach. Map also issues TLBI and one sync, as `smmu_map`.
- `DmaCoherent` is mapped once and unmapped on drop; `DmaPool` is mapped for its life, so pool-based
  steady state does no IOMMU work.
- `map` and `unmap` never sleep (they run in submission paths and filters). Running out of IOVA or
  table pages is `DmaError::NoMemory`.

### 4.6 IOVA allocation

`lib/cpu/iommu::gas` follows `iommu_gas.c`:

- address-ordered first fit, lowest first, under the tag's limit, with a free-gap augmented tree (an
  AVL tree in an arena that grows with `try_reserve`; `reserve_nodes` grows it ahead of paths that
  must not allocate);
- **a guard page on each side** of every allocation, so IOVA 0 is never handed out (a zeroed
  descriptor faults) and overruns fault;
- alignment and boundary per request (a boundary must be at least a page); an entry may end at the
  top of the space;
- reserved regions never allocated, identity regions mapped at their own address. An identity region
  is clipped where it overlaps identity regions at its ends; one strictly inside is `Busy`. Freeing
  a domain releases both kinds.

The space is 48 bits. A PCI domain reserves its host bridge's `_CRS` memory windows. Lowest-first
keeps IOVAs small, which matters on a root complex of unknown reach. `lib/cpu/pt`'s `map` refuses one
range crossing bit 47, so such a range is entered in two calls.

### 4.7 The hardware

- **Features**: IDR0–IDR5 and IIDR. A missing required feature is a logged attach with translation
  off, not a failed attach. MMU-600 below variant 1 loses SEV (erratum 1076982). Coherency comes
  from IORT COHACC or IDR0.
- **Memory**: stream table, CDs and queues are `DmaCoherent` from the driver's own direct tag.
  Page-table frames come from the unit's direct tag below `1 << OAS`; on a unit with non-coherent
  walks each changed frame is cleaned before the unit is told.
- **Stream table**: two-level when offered and StreamID bits exceed 8, else linear (capped at 2^16
  STEs); level-1 capped at 2^17 descriptors; level-2 tables made when a stream of the span first gets
  an STE. A stream in a span without one faults `C_BAD_STREAMID`.
- **Queues**: capped at 2^12 commands and 2^11 events (FreeBSD takes IDR1's maximum, 24 MiB per
  unit).
- **Initial state**: every STE invalid (abort), except RMR streams and pass-through contexts.
  Abort, not bypass, is the default for a stream nobody claimed.
- **Reset** (in `start`, after the event and gerror handlers are installed): record firmware's CR0
  and GBPA; write CR0 to 0 (queue bases may not be written while enabled); acknowledge leftover global
  errors before starting the command queue; set CR2.E2H only with IDR0.HYP; program; `CFGI_ALL`,
  `TLBI_NSNH_ALL`; enable. A unit found enabled prints a warning. GBPA is never written while the
  unit runs. The provider is published before the node counts as attached.
- **STEs** break before make: a valid entry is first invalidated (`CFGI_STE`, sync), then words 1–7,
  a barrier, word 0, `CFGI_STE`, sync. RMR entries before reset are written directly.
- **Contexts**: stage 1 only, one CD per domain keyed by ASID (ASIDs from a bitmap, 0 never used),
  no substreams, 48-bit T0SZ, 4 KiB granule, IPS from OAS, TTB1 disabled; `S1STALLD` when the stall
  model is stall-and-terminate; `CFGI_CD` with the final `CFGI_STE`. Coherent SMMUs walk write-back
  inner-shareable. MAIR has Normal write-back, Normal non-cacheable and Device-nGnRE. STE `EATS` 0.
- **Mapping attributes**: coherent domains map Normal write-back inner-shareable, non-coherent ones
  Normal non-cacheable outer-shareable. The doorbell is Device-nGnRE. `ToDevice` is read-only;
  `FromDevice` and the doorbell are read-write (stage 1 cannot express write-only). Every leaf has
  AF set, AP[1] (PCIe is unprivileged), execute-never and non-global.
- **Commands**: one queue per unit under a spin lock. A barrier orders each entry before the `PROD`
  update. A sync's slot is chosen, written and published under the lock, which is held until
  completion. Completion is an MSI write to the slot on a coherent SMMU with IDR0.MSI, else polling
  `CONS` (with SEV only if the SMMU has it). The wait spins: the kernel runs no event stream, so
  `WFE` might not wake. One second without completion is an error. Empty intermediate tables are
  kept until the domain is freed.

### 4.8 MSI through the SMMU

A translated function's MSI write goes through its domain like any DMA.

1. `pci::msi::enable_msix`/`enable_msi` take the function's context. For a translated one they map
   the doorbell page (`IoDomain::doorbell` of `MsiPlatform::doorbell`, the ITS's
   `GITS_TRANSLATER`) before touching the function; a failure (`MsiError::Iommu`) leaves it
   unchanged.
2. Connecting a vector composes the message as usual and replaces the address with the IOVA plus the
   offset in the page (`iommu_translate_msi`). The page is already mapped, so this is a lookup under
   the domain's spin lock.
3. A pass-through or absent context keeps the physical address. amd64 has no doorbell translation.

`pci::bus::msix_lines` and `msi_line` ask for the context first, so MSI allocation may create it.
The page is mapped on a domain's first MSI allocation and stays until the domain is freed. `sys/pci`
knows only `IoDomain`, never a unit. The ITS device ID stays the RID through the IORT.

### 4.9 Reserved memory and named components

- **RMR**: before a unit is enabled, each RMR stream gets a bypass STE, so the display controllers
  keep scanning out the firmware framebuffer that the console draws into. The unit prints
  `N streams bypassed (reserved memory)` (also with `hw.iommu.dma=0`).
- **Named components without a driver**: `hw.smmu.bypass_named=0` leaves their streams invalid
  (DMA aborts); 1 bypasses them.
- **Not built — named components with a driver**: a context holding all stream IDs, coherency from
  `_CCA` (non-coherent unless it says otherwise), remappable RMR ranges identity-mapped before the
  streams switch from bypass to translated, and bypass again on free.

### 4.10 Faults and errors

- Events are drained in the event thread. For a stream with a context a line names the device
  (`smmu0: nvme0 (rid 0xc100): translation fault at 0x1234000 (write)`; a virtio device is its
  transport, an unclaimed function its `pci0:…` selector), followed by FreeBSD's lines (`Event … received`,
  `SID`, the eight event words, level-1 descriptor and STE).
- At most five events per stream per second are printed; the rest are counted and summarized. The
  board has been seen (under Linux) to storm the event queue; queue overflow is acknowledged and
  logged once per overflow. Per-stream counts are kept (`smmu::stream_events`), not yet sysctls.
- Gerror prints `SMMU Global Error` and each bit, and is acknowledged. A refused command
  (`CMDQ_ERR`) is replaced with a silent `CMD_SYNC`, logged and acknowledged; every sync and
  queue-space wait checks for it.
- A faulting device is not reset by the SMMU driver; its own driver sees the I/O fail or time out.
- FreeBSD's quirk table (RTL8168 faults at IOVA 0) is not carried.

### 4.11 Shutdown, warm reset, and kexec

The graph quiesces consumers before their SMMU. The SMMU's stop writes CR0 and IRQ_CTRL to 0 and
restores GBPA if it differs from firmware's, so the next boot finds the SMMU as it was found. A panic
does not quiesce; an enabled unit found at attach is reset before programming. A failed reset leaves
the unit disabled and its consumers untranslated.

### 4.12 Knobs

| Name | Default | Meaning |
|---|---|---|
| `hw.iommu.dma` | **1** on arm64 when an SMMU attaches (FreeBSD: 0) | Tunable. With 0, units attach, report `dev.smmu.N.dma: 0`, leave the hardware as firmware left it, and devices get untranslated tags |
| `hw.smmu.bypass_named` | 0 | Named components without a driver: abort (0) or bypass (1) |
| `hw.iommu.relaxed_ordering` | 0 | Keep PCIe relaxed ordering on translated functions |
| `hw.busdma.default`, `hw.busdma.pciD.B.S.F` | unset | `bounce` gives a pass-through context |
| `hw.iommu.check_free` | 0 | Kept for parity |

`hw.iommu.dma` differs from FreeBSD because translation is what makes the board's DMA correct, and a
board setting would be a driver bug ([Deviations](../overview/deviations.md)). amd64 has no
`hw.iommu`.

## 5. Interaction with existing code

- `AttachCx::dma_tag` intersects the node's constraints, then reads the translation record: a
  translating unit and an enabled requester give an `Iommu` tag, else direct or bounce.
- The ITS's own tables are not behind an SMMU and keep direct tags.
- `hw.physmem` remains a FreeBSD tunable; no board needs it.

## 6. Testing in QEMU

QEMU `virt` with `iommu=smmuv3` puts an SMMUv3 in front of the PCIe root complex (the board's shape
without named components or RMRs). `xtask`'s `--iommu` (`cargo xtask run --arch aarch64 --iommu`)
appends it and adds `iommu_platform=on` and `disable-legacy=on` to virtio devices, without which
they bypass it. `-trace 'smmuv3_*'` helps debugging. The plain `aarch64` case stays untranslated.

| Case | Covers |
|---|---|
| `aarch64-smmu` | Translated, MSI-X: storage, network and file-system ktests; `smmu_streams_bypass_and_abort` (QEMU `edu` as an idle device: bypass, `C_BAD_STE`, config abort); `smmu_translates_dma` (translated STEs, relaxed ordering off, IOVA transfers through `edu`, unmap-before-reuse faults, the event's device line, MSI-X entries at the doorbell IOVA) |
| `aarch64-smmu-warm-reset` | A reboot with the SMMU on, both boots translated |
| `aarch64-smmu-panic-dump` | A crash dump under translation |
| `aarch64-multiuser --iommu` | The multi-user scenario behind the SMMU (on FreeBSD hosts) |

## 7. Host testing

- `lib/firmware/acpi-tables::iort` against the board's and QEMU's IORTs: nodes, flags, GSIVs, RID →
  stream and ITS ID, named components, RMR, and malformed tables.
- `lib/cpu/iommu::gas` against a sorted-interval model under random sequences: lowest-first, guards,
  alignment, boundary, limits, reserve from 0, identity regions.
- `lib/cpu/iommu` formats against the specification, and queue wrap.
- **The SMMU model** (`lib/cpu/iommu::model`): registers, CFGI, TLBI and SYNC (both completions),
  stream table and CD walks, a stage-1 walk over `pt::PageTable<Smmu>`, a TLB that honors
  invalidation, and events. It caches STEs, CDs and leaves until invalidated. `cache_invalid_config`
  (default on) makes a driver invalidate after making a structure valid; `cache_faults` (default
  off, the Arm rule) lets one test "no TLBI on map". Unimplemented commands (ATS, PRI, stall, stage 2)
  and forbidden writes are violations. `drivers/iommu/smmu` tests (`tests_dma.rs`) run `vm::dma` over
  the driver over the model in one memory, including strict unmap under random load and MSI writes
  reaching the doorbell.
- `lib/firmware/devtree`: a failed, unmatched or attached supplier releases Settle consumers.

## 8. The boards

### 8.1 Orange Pi 6 Plus

Both SMMU units translate (`dev.smmu.N.dma: 1`): the two NVMe controllers, both `rge` ports and the
PCIe `xhci` run translated on MSI-X with relaxed ordering off; RMR streams stay bypassed; the board
uses all 33.8 GB. Verified with translation on: more than RAM written and checksummed through the
NVMe, `rge` transfers both ways, a USB disk with all RAM in use (the untranslated masters reach high
memory), fsx with a clean `fsck_ffs`, warm resets including the panic reboot, and no SMMU events.
Board access rules are in the [board notes](../hardware/orangepi-6-plus/README.md).

Translation turns silent corruption into faults naming the device, so read the event line first. If an
MSI-X vector does not arrive while DMA works, look for a translation fault at the doorbell IOVA, then
at the ITS device ID.

### 8.2 Radxa Dragon Q8B

`acpi0` adds an `smmuv2` child per SMMUv1 or v2 the IORT lists, except those the platform leaves alone
(`kept_smmus`): the graphics processor's has no power, so an access would reset the machine.
`drivers/iommu/smmuv2` takes an MMU-500 as firmware configured it and adds to that: the streams the
platform description gives a device (`DmaStreams`) get one free context bank with a `sys/iommu` domain
when the device's driver first asks for DMA. A stream is stated as a match register has it, with the
mask of the bits that are not compared in its high half, and the description may name bus addresses
the device cannot use, which its domain never hands out. The IORT's own lists for an SMMUv2 are not taken, because
the hypervisor resets the machine for a write it does not allow
([lessons](../hardware/radxa-dragon-q8b/lessons.md) §1).

- **Writes.** Only `context.rs` can make one, and only to a bank that is off and that no stream uses,
  and to a match register that is not valid. The unit's global configuration, and the banks and
  matches firmware uses, are never written, nor is a bank's `ACTLR`: whether the hypervisor allows that is not
  known. `CBAR` takes one value, `0x0001f300`. All writes are 32 bits wide.
- **Order.** The bank is set up, read back, and its old translations forgotten; then it is turned on;
  then, a stream at a time, `S2CR` and the match last. A register that did not keep its value ends it,
  and the stream goes on faulting as before. Matches are taken only if none in use, and none of the
  same device, meets them under either mask.
- **Physical addresses.** A driver that asks for them gets them with nothing written, and the device's
  streams go on faulting: for the part of a device whose memory does not go through this unit. `msm`
  asks so for the graphics processor and the display, and for translation when the video codec's memory
  is first wanted.
- **Address space.** The unit's 36 bits: the walk starts at level 1, and the domain gives that table's
  address (`Params::input_bits`, `Domain::walk_start`). The bank's number is its ASID.
- **Unmapping** forgets the bank's whole address space (`TLBIASID`, then a sync of at most 10 ms). Its
  users map their buffers once.
- **Faults** end as reads of zero and lost writes (`SCTLR.CFRE` clear), so that a wrong address does not
  bring the device's processor down. `dev.smmuv2.N.state` shows a bank's fault; there is no interrupt
  handler.
- **Users.** The audio DSP, stream `0xc01`, not coherent: its buffers are uncached. The video codec,
  streams `0x2a00` and `0x2a07`, each under the mask `0x400`, coherent, with memory only from
  `0x25800000` up to `0xe0000000`; on the board the hypervisor takes both matches, which go to bank 8.
  `smmuv2N` cannot be detached once it translates a stream. Every other
  stream is as UEFI left it.
- **Tests** run the driver against the captured registers and a hypervisor that refuses every write not
  known to be harmless, with a walk of the real tables (`tests_dma.rs`). On the board
  the DSP reads and writes memory through bank 7, with no fault
  ([capture](../hardware/radxa-dragon-q8b/dumps/freebsd/smmuv2-state-audio.txt)). The bank does not keep
  `SCTLR.ASIDPNE`, and `sCR0` reads `0x00210406` there against `0x00200406` in the first capture, though the
  driver never writes it; what sets bit 16 is not known.

As UEFI leaves the main unit at `0x15000000`
([capture](../hardware/radxa-dragon-q8b/dumps/freebsd/smmuv2-state.txt)):

- 110 context banks, stage 1 only; 162 stream matches, 128 of them reachable; 36-bit input and output
  addresses; coherent walks.
- A stream that matches nothing faults (`sCR0.USFCFG`), and the fault can reset the machine.
- Nine matches are in use, all to context banks whose translation is off (`SCTLR.M` 0), never to
  `S2CR` bypass:

| Stream, mask | Bank | Device |
|---|---|---|
| `0xe0`, `0x4a0` | 0, 1 | UFS |
| `0x4e0`, `0xc0` | 2, 3 | SD card |
| `0x1000`, `0x402` | 4 | Display |
| `0x584`, `0x11` | 5 | Graphics (the IORT's list) |
| `0x820`, `0x860`, `0x800` | 6 (shared) | The three USB controllers |

## 9. Not built

- x86 DMAR and AMD-Vi, interrupt remapping (FreeBSD leaves them off by default on amd64). The
  framework is ISA-neutral so they plug in as units.
- For an SMMUv2: interrupts for faults, streams that pass untranslated, and taking over the streams
  firmware set up.
- Named-component contexts and RMR identity maps (§4.9).
- Stage 2, nesting, passthrough, IOMMU groups, ATS, PRI, PASIDs, substreams, HTTU, the SMMU's own
  MSIs, hotplug, PMCG.

## 10. Performance

The bound is per component against the board's FreeBSD with `GENERIC-HMP-IOMMU` translating
(against stock `GENERIC`, which does not translate, the IOMMU's cost would count against AbyssBSD).
Current board results, AbyssBSD time over FreeBSD's, geometric mean per core class (big, mid,
little, all); the gate is 1.02:

| Component | Ratio |
|---|---|
| `fs.ufs` (NVMe) | 0.499, 0.498, 0.521, 0.504 |
| `fs.tmpfs` | 0.492, 0.464, 0.572, 0.463 |
| `tcp` (`rge`) | 0.517, 0.540, 0.430, 0.513 |
| `udp` | 0.414, 0.412, 0.302, 0.412 |
| `sendfile` | 0.423, 0.377, 0.850, 0.373 |

Reports: `tests/perf/board/results/`. What keeps cost down: pools, one sync per unmap, per-device
domains, spinning syncs.

Known costs not addressed, since nothing misses the gate: an I/O syncs twice, `vtnet` bounces on
transmit, and the low-memory check on allocation. If a later suite shows an SMMU cost, audit the
per-I/O path against FreeBSD's first (map, unmap, syncs, lock hold times), then consider: no TLBI on
map (only if IHI 0070 forbids caching invalid entries), range or ASID invalidation, block mappings
for large coherent allocations, a three-level 39-bit space, per-queue command batching. The command
queue lock, held across sync completion, is the likeliest contention point.
