# Intel UHD Graphics 630

Status: built

A native `i915` in Rust for the Dell OptiPlex 3060: mode setting, OpenGL, Vulkan and video decoding with FreeBSD's Mesa packages. General design: [overview.md](overview.md). Machine facts: [`tests/corpus/opt3060/`](../../tests/corpus/opt3060/README.md). Untested on hardware: a DisplayPort monitor, a second monitor, a dual-mode adaptor, DisplayPort sound.

## 1. Why

It is the only Intel graphics in the lab, generation 9.5 (with 9 close by) is in most Intel desktops and laptops of 2015 to 2020, and FreeBSD drives it with `drm-kmod`, so each step has a comparison.

## 2. The machine

| | Value |
|---|---|
| GPU | `8086:3e91` rev 0, Coffee Lake-S GT2, generation 9.5; chipset H370 (`8086:a304`) |
| Registers | BAR 0, 16 MiB at `0xd0000000`: registers in the lower half, global page table in the upper |
| Aperture | BAR 2, 256 MiB at `0xc0000000` |
| Stolen memory | 32 MiB at `0xbd800000`; the global page table is 8 MiB (4 GiB) |
| Interrupt | one MSI |
| Firmware's display | 1920x1080@60 over HDMI port B: pipe A, plane 1, PLL 1 at 148.5 MHz, display clock 675 MHz, surface at 0; Dell ST2421L |
| Reset | PCI function-level reset, and the engines' own |

**Outputs**, from the Video BIOS Table (version 212) in the graphics OpRegion (8 KiB at `0xb9ff3018`). The table is Intel's copyright and stays out of git (`freebsd/opregion.bin`, ignored).

| Port | What | DDC pin | AUX |
|---|---|---|---|
| B | HDMI only | 1 | none |
| C | DisplayPort, can carry HDMI | 2 | C |
| D | DisplayPort, can carry HDMI | 3 in table; pin 4 on this chipset | D |
| A | eDP (no panel: a leftover that answers nothing) | 3 | A |

Port D's hot-plug line is up although nothing answers, also under FreeBSD. **A hot-plug line is a hint; only an answer is a monitor.**

## 3. Reference and licence

The reference is `drm-kmod`'s `i915` (mirror `~/Projects/OS/forks/drm-kmod.git` at `e90c912900`), read directly; our derived files are MIT with Intel's notice first. Of its 747 files, 13 lack an MIT notice (6 say GPL) and **none is read**; two touch our path and are done without (`display/intel_acpi.c`, `intel_freebsd.c`). Check any file outside `i915` before opening it. Intel's public Programmer's Reference Manuals are the second source; the interface is `include/uapi/drm/i915_drm.h`. Only generation 9.5 is written, with chip differences as data.

## 4. How it differs from the other GPUs

| | This one |
|---|---|
| Firmware files | none required (GuC, HuC off before generation 12; DMC only for deeper idle) |
| Memory | the system's |
| Caches | **engines share the CPU's last-level cache; the display does not look in it** |
| Scheduling | the driver: two contexts per engine ("execlists") |
| Page tables | one global table for display and driver, one four-level table per context |

So scan-out buffers are uncached for the GPU and flushed after the processor writes them (`Placement::SYSTEM_NONCOHERENT`, `sync_for_device`; per buffer). Forgetting it gives thin wrong lines. Scan-out is always in place: any buffer is mapped in the global table and flipped to. The driver is the scheduler, so hangs, time slices and preemption are ours.

## 5. Structure

| Crate | Contents |
|---|---|
| `drivers/gpu/intel/i915` | hardware logic, no kernel, host-tested: registers, Video BIOS Table, clocks and PLLs, watermarks, links, page-table entries, context images, ring commands, workarounds, queue, command checker, sound |
| `drivers/gpu/intel/drmn` | kernel half under `vgapci`: interrupts, card, engines, render node |
| `modules/i915kms` | the module, FreeBSD's name |
| `drivers/gpu/common/displayport` | messages, receiver registers, link training, shared with other transmitters |

`vgapci` knows Intel's vendor ID: BAR 0 registers uncached, page-table half write-combined. The driver names itself `i915`, which Mesa selects on. `drivers/gpu` has no `unsafe`. It builds for aarch64 as a library; the module is x86 only.

## 6. Parts that need care

- **Taking over.** Firmware's surface is in stolen memory, mapped by the global table; the rest of the table is garbage with valid bits set. Keep the live surface's entries and point all others at one scratch page (the page of stolen memory after firmware's picture). The first page of stolen memory is not handed out (erratum).
- **Watermarks.** Planes share an 892-block buffer with up to eight refill levels; wrong values flicker or blank. A pure function of modes, planes, memory latencies and display clock, host-tested. Planes shrink before others grow, one frame apart.
- **Links.** HDMI to 300 MHz (4K30); DisplayPort to 5.4 Gbit/s on four lanes (4K60). A link a monitor lost is trained again (within 1 s).
- **Submission.** Each engine (render, copy, video, video enhancement) has a priority queue and gets up to two contexts; a job's fence is a number the engine writes. Fence dependencies are waited before a job enters the queue ([overview](overview.md) §5.3).
- **Hangs.** A heartbeat at rising priority; a hung engine alone is reset, the guilty context's later jobs fail with `EIO`. If the engine does not come back, the whole GPU is reset.
- **Program safety.** Each context has its own page tables. The generation 9 copy engine lets an unprivileged batch write registers, so copy batches are checked (`i915::checker`) and a shadow copy the engines cannot write is run. A command of unknown length or other than the only right length is refused. About 3.6 µs per job.
- **Workarounds** are data in three lists (chip, engine, context), applied after every reset and read back; failures are logged at attach.

## 7. What is built

### 7.1 Attach and take over

The card replaces firmware's and shows the firmware mode with one plane and the cursor. A mapping lives while a plane holds its buffer; a replaced buffer goes two frames later. Every commit writes back only the buffers it names, with `CLFLUSHOPT`. A plane saying `immediate` (cursor) changes at once. The dirty-framebuffer call writes caches back. `dev.drmn.0.checksum` reads the pipe's checksum.

### 7.2 Modes

Three pipes into any HDMI port, every mode the monitor lists up to 300 MHz (on a possibly-DisplayPort port, the dual-mode adaptor's limit, or 165 MHz). Colour range and packets as `drm-kmod` (television modes, 640x480 aside, are sent limited range). Interlaced modes are refused. Pipes share the display buffer by width; a pipe's part moves only when the target is free. The console uses one pipe and gives way. The display clock is the slowest the modes allow and changes only with all pipes off. A lost or new monitor is announced as in FreeBSD. Hot plug is by interrupt (300-series chipsets); the first interrupt word stops the rest until the worker looks, and lines are polled every 10 s (1 s while waiting). DisplayPort: one link, one monitor (no daisy chains), 8 bits per colour. **DisplayPort and dual-mode adaptors have run on the host only.**

### 7.3 Sound

HDMI and DisplayPort sound goes through `hdaa` (codec `8086:280b`). `i915::sound` gives the codec the monitor's ELD (`edid::eld`) and clock each time a pipe comes on, and ends before it goes off; `dev.drmn.N.sound` shows registers. HDMI tone heard at 1080p and 720p; survives screen off and cable pull. DisplayPort sound is written, not tried.

### 7.4 Engines

`i915`: `engine`, `context`, `commands`, `space`, `workarounds`, `queue` (tested against a simulated engine with 200,000 random steps). Kernel half `drmn/src/engines`.

- The interrupt handler feeds the engine; a thread ends turns (1 ms among equal priority), sends the pulse, frees abandoned contexts.
- Limits: 640 ms for an engine to leave a context; a pulse after 2.5 s with one job; 20 s per job.
- After a hang the faulting job ends `EIO` and its context continues from the default image; three hangs in two minutes shut it out. If four engine resets bring no job to its end, all engines reset; then no more drawing, all jobs `EIO`, display continues.
- Unmapped reads are zero, writes lost. A context not outliving its program is cut off at close (10 ms, then reset). `dev.drmn.0.drop_jobs=1` ends jobs that do not end in 200 ms (tests). `dev.drmn.0.engines` reports; `check_engines=N` hangs on purpose N times.

### 7.5 OpenGL, Vulkan and video

Stock `iris` (Mesa 26.2.2) draws on the render node: Sway and glmark2 run, windowed and full screen, with tiled and compressed scan-out buffers. Stock `anv` runs `vkmark` and Sway on Vulkan; the `i965` VA-API driver decodes H.264 1080p with frames equal to software decode. Captures `accept-x86_64-intel-{iris,anv}-sway.png`.

Refused (Mesa does without): user memory buffers, aperture mappings, secure batches, protected content, performance streams. Buffers marked not needed (`madvise`) are not reclaimed.

### 7.6 Speed and power

Engine clock follows load (350 MHz idle, 1,100 MHz busy, `i915::speed`). Idle engines sleep after 2 ms (`i915::rest`); generation 9 can spoil its saved state, so sleep is entered by hand when nothing is left and state checked at wake.

Against `drm-kmod` with sleep on, geometric mean of frame times 0.962 (glmark2) and 0.995 (vkmark): within the 2% bound. Furthest behind: glmark2 desktop 1.06, jellyfish 1.03. Full screen 1080p (FreeBSD in brackets): build 1,384 (1,129), texture 1,339 (1,136), phong 1,050 (1,055), terrain 78 (78), refract 131 (132), desktop 324 (344), jellyfish 318 (327), score 659 (599). `vkmark` within 2% in every scene.

## 8. Testing

- Host: the hardware crate against a register model, the Dell's captures and hand-computed values (PLL dividers, watermarks, context images, PTEs, fuzzed command checker). QEMU has no such GPU.
- On the Dell: a dark screen is not a lost machine (`ssh` works; a restart returns to FreeBSD). AbyssBSD never writes its internal disk.
- The display's per-pipe checksum compares frames with nobody looking: `tests/graphics/kmscheck.c`, `modescheck.c`, `tilecheck.c`.
- Baseline: `drm-612-kmod` 6.12.110, Mesa 26.2.2, Sway 1.12, igt 1.26 on the Dell's FreeBSD, loaded by hand; its takeover log is `freebsd/drm-kmod/dmesg-load.txt`; our registers are in `abyssbsd/i915-registers.txt` (`dev.drmn.0.registers`; igt's `intel_reg` needs a debug file system).
- igt (`tests/graphics/igt/intel.sh`, 673 subtests, 10 s each; `reopen.c` stands for what we lack): ours 328 pass, 177 skip, 58 fail, 110 time out; `drm-kmod` 287 / 221 / 65 / 100; 602 same result. Known differences: `gem_busy/semaphore` and `gem_exec_fence/{submit,submit3,submit67}` skipped (no semaphores or submit fences); `gem_ctx_persistence/hostile` takes about 12 s; `gem_mmap_offset/{clear,ptrace,bad-extensions}` and `gem_exec_schedule/semaphore-noskip` need what the port or `reopen.c` lacks. Not looked into: `gem_evict_alignment/minor-{interruptible,hang}`, `gem_mmap_offset/{close-race,open-flood}`, `gem_exec_schedule/{smoketest,smoketest-all,preemptive-hang}`, `gem_wait/wait`, `gem_exec_fence/syncobj-channel`.
- `glmark2-drm` ends with "Failed to restore original CRTC: -2" (the last framebuffer's number is told after its program is gone); the console comes back.

## 9. Not planned

Panel self refresh and backlight, frame-buffer compression, DisplayPort daisy chains, copy protection, virtual GPUs, VT-d translation, GuC and HuC, graphics older than generation 9 or newer than 9.5, Xorg's old `intel` driver (`modesetting` works), fence registers and aperture mappings.
