# Panthor: the Mali GPU on the Sky1

Status: partly built

The driver for the Immortalis-G720 (`CIXH5000`) on the Orange Pi 6 Plus: `drivers/gpu/arm/panthor/{hw,driver}`, the module `panthor`. It is written from the clean-room specification `~/Projects/OS/chinese-wall/specs/panthor` (section 11 covers the Sky1). No permissive driver exists: FreeBSD's base has no Mali driver, and the board's FreeBSD runs a drm-kmod port that is not read.

## 1. Hardware and platform facts

| Fact | Value |
|---|---|
| `GPU_ID` | `0xC8700008`: architecture 12.8, revision 7, product major 0, version 0.0, status 8 |
| Features | `L2_FEATURES` `0x8130306`, `TILER_FEATURES` `0x809`, `MEM_FEATURES` `0x301`, `MMU_FEATURES` `0x2830` (48-bit GPU VA, 40-bit PA), `AS_PRESENT` `0xff` |
| Cores | `shader_present` `0x550555` (all ten), one L2 slice, one tiler; core clock 900 MHz |
| Firmware | `arm/mali/arch12.8/mali_csffw.bin`, interface **3.13.0** (below 4.0, so the older endpoint-request and halt layouts; the driver keys on the version read) |
| Command stream | 8 groups of 8 streams, 128 work registers; 8 CSG slots, 7 address spaces for groups |
| SMMU | The GPU has no IORT entry: it is not behind the SMMU; its own MMU walks physical addresses up to 40 bits |
| Coherency | `_CCA` is 1, which is wrong for sharing with the display (spec 11 §11.7), so CPU-side memory is treated as non-coherent; protocol ACE-Lite |
| Power | `GPUP` (`CIXH5001`) holds one power resource whose `_ON` sets RCSU `PGCTRL` bits 2 to 12 and runs SRAM memory repair (`DMRP`); the domain is SCMI domain 21 on Trusted Firmware's SMC agent (shared memory `0x84380000`, no AML) |
| Clocks, resets | `gpu_clk_core` (31), `gpu_clk_stacks` (32), `gpu_clk_200M` (272), `gpu_clk_400M` (30); `gpu_reset` (9), `gpu_rcsu_reset` (119) |

The `pbha` data extension's `int_id_override` pairs pack into the `SYSC_ALLOC` words. The image (Arm's, redistributable) is not in the repository; copy it from the board's FreeBSD to `/boot/firmware/arm/mali/arch12.8/`.

## 2. Structure and bring-up

- `panthor/hw`: register map, identification, soft reset, L2 power, cache flushes, interrupt blocks, Sky1 harvesting and system-cache values, image parser, page tables, rings, firmware interfaces. Host-tested against a model; `PANTHOR_FIRMWARE` names the real image for tests.
- `panthor/driver`: ACPI glue, MCU boot, interrupts (a filter that masks, a thread that handles), VMs, groups, ioctls, power.
- `sky1_pd0` serves the SCMI power-domain agent (no ACPI device; the platform description names it and `acpi0` adds it). `sky1_gpupwr0` serves `GPUP`. The GPU's kbase-only references (`protected-memory-allocator`, `physical-memory-group-manager`, `tzgt`) are optional edges.
- Power-on order (data in the Sky1 platform description): SCMI domain, the four clocks, `GPUP`'s power resource, `gpu_reset` pulsed 20 µs, `PGCTRL` bit 0, then the GPU. Off is the reverse. The RCSU is mapped shared with firmware.
- **`GPUP`'s `_STA` reads on with `_ON` never run.** Run `_ON` whatever `_STA` says and check `_STA` after (`PGCTRL` is `0x3e77000` before, `0x3e77ffc` after).
- **Never pulse `gpu_rcsu_reset`:** it clears what `_ON` set and the next access ends in an SError.
- The GPU is identified at attach (`panthor0`, with FreeBSD's description and lines). The MCU boots on the render node's first request, or `dev.panthor.0.mcu_boot=1`, never at attach, so a failing boot cannot keep the installed kernel from booting. `dev.panthor.0.mcu` reports state.

## 3. Firmware

- The image parser (8 sections, 1 protected one skipped), non-coherent page tables and attribute words; sections in non-coherent DMA memory within 40 bits; address space slot 0; `MCU_CONTROL` auto.
- Interface discovery, global configuration and ping (every 12 s as a watchdog). The system-cache words and the coherency protocol are programmed first.
- **Detach and shutdown** stop a running MCU before its memory goes: mask the JOB block, ask the firmware to halt, `MCU_CONTROL` 0 and seen 0, flush caches, unbind slot 0, L2 down, then always a soft reset. If the reset fails the memory is kept, not freed. A failed boot after slot 0 is bound does the same.
- A crash skips detach, so slot 0 stays bound across a warm reset. Whether another system then initializes the GPU is untested.

## 4. Jobs, address spaces and scheduling

- Per-file VMs with their own address-space slots and kernel ranges; binds use the lock, flush, unlock sequence (spec 04 §4.4). Ring instructions and the 16-instruction kernel job around a user stream; the queue's sync object is the job's fence. Tiler heaps with out-of-memory growth. File cleanup is deferred to the driver's thread.
- **Scheduling.** A group takes a free CSG slot when it first has work and keeps it while running. With no slot free it takes that of a resident group with nothing in flight (longest unused), which is suspended to its suspend buffer and resumed later; with all busy its jobs wait in its rings. Priorities: low and medium for anyone, high and realtime for a privileged caller; each resident group gets its own CSG priority.
- **Turns** (`panthor/hw/src/plan.rs`, spec 07 §7.6; `Hw::turns`). While two groups or more have work the driver's thread ends a turn every 10 ms: the group the firmware preferred goes behind its equals, and if more have work than fit, the last on a slot is suspended for the one that has waited longest. A group with nothing in flight stays ahead of its equals, so work that comes now and then does not wait. Nothing ticks while fewer than two have work.
- **A share for lower priorities** (ours; the specification's order is strict): a group that could not run for 100 ms goes ahead of all but realtime ones for one turn, at most every 100 ms, so it costs the others a tenth at most. On the Orange Pi (`pt_job 1 share GROUPS LOW`) up to 12 endless medium groups get shares within a tenth of each other, 20 within about a quarter, and a low one beside eight gets a sixth of what each of them does.
- **A busy group that does not suspend within 2 ms** keeps its slot until it does, and other work goes on: it is not worth a reset, which would take every group's work. Its own time limit ends it.
- **A fault is stopped before the core lock is taken.** The MMU thread first disables the faulting slot (spec 04 §4.9.1), because a request may hold the lock while waiting on the firmware the fault stopped. Then the VM is marked faulted (re-enabled before next use) and every queue of its groups fatal.
- **A failed job still completes:** a fatal queue's sync object is written to its last job number with an error, so waiters return.
- **A job may run for 5 s** (`panthor/hw/src/watch.rs`, spec 07 §7.10.3). A queue's clock starts when it gets work and again with each job that finishes. While any job is in flight the driver's thread looks once a second, and terminates a group whose time is up, so at 5 to 6 s: its jobs finish with an error, its state says timed out, and it takes no more work. The firmware's progress timeout ends a group the same way, but a stream that loops counts as progress there.
- **Only a group that could run is blamed.** The GPU runs the streams of four groups at once (measured: `pt_job 1 limit 3` and `4`), the highest CSG priorities first. A clock runs only in the turns its group could run in: with a slot, and without four groups before it, or one of a higher user priority, that have work in flight. Firmware that does not answer a ping gets the reset of §7, and no group the blame.
- **Memory is never freed while mapped for the GPU:** partly replaced mappings, a destroyed VM's heaps and buffers from failed group or heap creation are retired with their VM. `mem::update` unlocks even when the flush fails; a latched cache-flush completion is cleared, not refused.

## 5. Userland

- All of panthor's 1.6 user interface (`uapi.rs`, from Collabora's MIT header): device queries, VMs and binds, buffers and mmap offsets, groups, submits with sync operations, group state, tiler heaps, the flush-ID page.
- `hw.dri.<unit>.busid` (`platform:panthor`) is published, but **FreeBSD 15.1's stock libdrm describes only PCI devices**, so stock Mesa cannot find this GPU (`failed to retrieve device information`); through komeda's card it falls back to llvmpipe. Stock FreeBSD would not get hardware GL here either.
- Test harness: `tests/graphics/panthor/libdrm-platform/build.sh` builds libdrm 2.4.134 with a platform-device patch (MIT) into `/root/harness/libdrm`, used only through `LD_LIBRARY_PATH`. **Ruling: ship patched Mesa and libdrm packages**, with the patches to go upstream.
- With it, GL runs (`Mali-G720 MC10 (Panfrost)`, OpenGL ES 3.1, Mesa 26.2.2) and the Sway capture passes (`accept-aarch64-panthor-sway.png`, komeda scanning out linear buffers).
- Mesa 26.2.2 in the packages has `panfrost` but no panvk. panvk builds on the board with one include fix and runs.

## 6. Power

`bus::powered` ([driver model](../drivers/model.md)): 50 ms after the last job the driver suspends groups, halts and stops the firmware, and the supplies go down. The next request powers up, resets and reloads the firmware. Registers are reached only through a hold on power. `dev.panthor.0.power` says whether it is on and how often it was off.

| A job after | Mean of 49 | Worst |
|---|---|---|
| 0 ms idle | 20 µs | 24 µs |
| 20 ms idle | 23 µs | 27 µs |
| 150 ms idle (off) | 1,300 µs | 1,462 µs |

The firmware's own shader power-off timer is set to half an hour (10 ms made the firmware die now and then). Power saved is not measured: the board has no sensor we know of, and `PGCTRL` keeps bit 0 across the cycle, so whether the GPU's supply is really cut needs a meter.

## 7. Recovery when the firmware dies

- **Detected by** an unexpected MCU status change (interrupt), a group request or address-space command unanswered, a stream's unrecoverable error, or the ping.
- **Response** (driver thread): reset the GPU first (it may still write); the groups on the firmware are lost (jobs finish with an error, state reads timed out and innocent); reload firmware; suspended groups continue; submissions meanwhile wait.
- A GPU that does not reset keeps its power, every job fails, nothing it was given is freed, and at detach the framework keeps the instance. A kernel test covers this with RAM registers (`a_gpu_that_does_not_stop_is_kept`).
- **Stopping always ends in a reset** (detach, power off): an unbound firmware address space does not stop shader cores working for a group.
- A group whose start was not answered keeps its slot until the reset.
- Test hook: `dev.panthor.0.test_hang` stops the MCU behind the driver (`pt_job N hang KIND`). Release takes 10.9 ms by interrupt, 5.3 s without it: the firmware is asked when the job's time is up, or every 12 s.

## 8. Measured

On the Orange Pi, same Mesa 26.2.2; FreeBSD 16-CURRENT runs a sibling project's port of Linux 7.0's panthor with frequency scaling, komeda, drm-kmod and a patched libdrm. AbyssBSD stays at 900 MHz. One run each, untuned.

| | AbyssBSD | FreeBSD | time ratio |
|---|---|---|---|
| jellyfish 800x600, unpinned | 5,155 FPS | 2,544 | 0.49 |
| jellyfish, big cores | 5,144 | 2,363 | 0.46 |
| `gl_frames`, ms per frame | 0.070 | 0.284 | 0.25 |
| `gl_frames` with upload | 0.233 | 0.682 | 0.34 |

FreeBSD's scaling holds 72 to 216 MHz on light work, so the `gl_frames` rows say less about the kernel. `gl_frames` is flat over 3,000 frames. Script: `tests/graphics/panthor/compare.sh`.

Tests: `tests/graphics/panthor/pt_job.c` (raw ioctls; with `fault` a stream at an unmapped address, with `limit` jobs that never end, with `share` groups that count their turns), `gles_probe.c`, `gl_frames.c`, `many-clients.sh`, `run-sway-panthor.sh`. The first boot that powers the GPU is announced beforehand: a hang costs a power cycle.

## 9. Not built and open

- Protected mode is not built.
- User address spaces use spec 04's generic non-coherent `AS_MEMATTR`; spec 11 §11.7's vendor rule maps GPU memory non-cacheable. To decide.
- Stock-package exit not met; a possible reboot under Sway; witness violations; grant leaks at reboot.
