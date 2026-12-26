# Radeon (RDNA2: Raphael, then Navi 22)

Status: partly built

The `amdgpu` driver for RDNA2. The Radeon 610M (Raphael, `1002:164e`) on the X870E drives the display from the monitor's EDID, runs `radeonsi` on a render node and Sway with hardware rendering. The Radeon RX 6750 XT (Navi 22, `1002:73df`, Z690-A) is identified, and started only by hand (§13). Specification: `~/Projects/OS/chinese-wall/specs/amd-rdna2` (sections 01 to 12; every source MIT). General design: [overview.md](overview.md).

Code: `drivers/gpu/amd/amdgpu` (hardware, MIT with AMD's notices), `drivers/gpu/amd/drmn` (kernel half, the module `amdgpu`; "drmn" is the kernel's render driver name), `drivers/gpu/amd/kms` (display card), `drivers/gpu/vgapci`.

## 1. Hardware facts

- `vgapci` maps the register window (BAR5), doorbells (BAR2) and video memory window (BAR0) and adds `drmn`, which reads VRAM size (512 MiB) and the security processor's ready bit and declines a device that answers all ones. Attach writes nothing but turning bus mastering off (firmware leaves it on); it is turned on once the translation hubs are set up.
- IP blocks (discovery table in the last 64 KiB of video memory, read by index registers): GC 10.3.6, SDMA 5.2.6, DMU 3.1.5, PSP/SMU 13.0.5, interrupt handler 5.2.1, host data path 5.2.0, bus interface 7.3.0.
- Video memory is carved from system memory: `DCN_VM_FB_OFFSET` `0x1840`, so it is system physical `0x1840000000`, GPU address `0xF400000000`. BAR0 is a write-combining window onto its first 256 MiB.
- The loader's GOP framebuffer is the first 8,294,400 bytes of it; comparing the loader's base with BAR0 tells whether the picture is this device's.
- Firmware owns video memory from 0 to the end of the GOP surface (9 MiB) and the top 2 MiB (from `0x1fe00000`).
- The firmware's display is pipe 0 only, 1920x1080 in 2200x1125 total, linear ARGB, pitch 7,680, at the start of video memory, encoder in DVI mode; the display microcontroller (DMCUB) runs the platform's firmware (`SCRATCH0` `0x42`). Page tables are off at handover on both hubs. Capture: `tests/corpus/x870e/abyssbsd/raphael-drmn1-memory.txt`.

**Video memory layout** (BAR0 offsets; host test `layout` in `gcring.rs` checks no overlap):

| At | What |
|---|---|
| 0 | firmware's surface (console) |
| 9 to 128 MiB | two scan-out surfaces, mode-set scratch |
| 128 MiB | interrupt ring (64 KiB) and write-back slot, used only if the system-memory one cannot be set up |
| 144 MiB | GART table (2 MiB, physical `0x1849000000`) |
| 160 / 161 MiB | security processor's ring, command and fence buffers / staging buffer |
| 161 to 165 MiB | display firmware image and windows |
| 170 MiB | graphics ring, report words, clear-state buffer |
| 171 MiB | kernel interface queue |
| 172, 173 MiB | test page tables |
| 174 MiB | DMA ring |
| 175 MiB | eight compute rings (128 KiB each) |
| 176 MiB | page-table pools |
| 192 MiB | per-file fence-packet pages (1 MiB a file) |
| 200 MiB | metrics table |
| 224 to 256 MiB | buffer pool (§10) |
| `0x1e000000` | trusted memory zone (10 MiB) |
| `0x1fe00000` | firmware's (top 2 MiB) |

System memory through the GART holds the fence words (`0x3000_0000`, snooped, 64 bytes apart) and the interrupt handler's ring and write-back word (`0x3100_0000`). The spacing matters: a hung graphics job's fence packet, run at queue reset, writes 16 bytes past its address.

## 2. Display and the KMS card

### 2.1 Scan-out

- The card registers only if the firmware's display is running (timing generator on, surface at the start of video memory) and the console's framebuffer is the start of this device's BAR0. `hw.drmn.kms=0` disables it. It registers as `dri/card1` and retires the firmware card.
- CPU path: BAR0 granted by `AttachCx::mmio_bytes_console` (write-combining); writes need the host-data-path flush before the display reads them.
- A flip writes the surface address (high, then low which latches: `HUBPREQ0_DCSURF_PRIMARY_SURFACE_ADDRESS_HIGH` `0xeb2c`, `_ADDRESS` `0xeb28`) and polls flip-pending; 3 to 10 ms, never blanks.
- Buffers laid out as the mode reads them (plane at the corner, pitch = width, offset 0) are **shown in place**; others are copied (forced opaque) into the back one of two video-memory surfaces. A plane smaller than the screen is refused; a frame of another size than the mode is refused.
- **In place** (`scanout.rs`): the display hub's context 0 is a copy of the GART (`DCN_VM_CONTEXT0_CNTL` `0xe864` = 0, start 0, end `0x3ffff`, base `0xe868`/`0xe86c` = table address with VALID, low half last and polled; `HUBPREQ0_DCN_VM_MX_L1_TLB_CNTL` `0xec0c` = `0x19`). A buffer exactly the firmware's surface is mapped into one of two 16 MiB GART slots (`0x2000_0000`, `0x2100_0000`; uncached, not snooped), written back from caches (`DmaMemory::clean`, `clflush`), VMID 0 invalidated, address flipped. The `Gem` is held until the display moved off. Only the firmware's surface size, pitch and 1080p60 qualify.

### 2.2 Vertical blank, console and panic

- Frame-start interrupt (§3); the core's timer is the fallback. Measured 59.998 Hz against 60.000.
- Turning the controller off, or the last client of the card's node closing (`DrmDriver::last_close`; render nodes do not count), scans the console's surface again. `stop` does so for every reason except `Shutdown` and `Reset`, across which the last frame stays.
- `panic_restore` points the display at the firmware's surface with two register writes, no lock, no wait (`dev.drmn.<unit>.panic_restore` tests it).

### 2.3 Modes, monitor and hot plug

- The connector reads EDID over DDC at attach (`Amd::read_sink`) and offers those of seven CTA-861 modes (16, 31, 4, 19, 3, 18, 1: 1080p60/50, 720p60/50, 480p, 576p, 640x480) that EDID lists (pixel clock included), native preferred, else 1080p60; without a usable EDID the whole table. `dev.drmn.<unit>.sink` shows it.
- Hot plug: thread `amd-hpd` reads the sense of HPD0 (`0x14f50` bit 1) every 250 ms and needs four agreeing reads; the line's interrupt (IH client 4, source 9; control `0x14f54`, enable bit 16, ack bit 0, polarity bit 8) wakes it at once, and the handler flips polarity (level-type) and re-arms after a chip reset (`Irq::restart`). A line disconnected at start (unwired) is left alone and the connector stays connected. Unplug forgets the EDID; replug reads it again and **trains the link again** (`Amd::relink_now`: transmitter off, pixel clock, stream setup, front end reconnect, transmitter on; loading display firmware if needed). Without retraining the replugged monitor shows green noise. The other four lines are read once a second and changes logged.
- The notification is sent after the link is trained.
- **Lost-link recovery:** once a second, if the link was healthy since the last mode set, the FIFO (`DIG_FIFO_STATUS` `0x15544`: bit 29 calibrated, bit 0 level error; `0x22099000` healthy) is read; three bad reads retrain, up to three times, then it is logged and left. It restores the working link's saved front-end connection. Test: `dev.drmn.<unit>.link_break`.

## 3. Interrupts, translation hubs, doorbells

- One MSI message. The interrupt handler's ring is 64 KiB (2,048 entries, write-back slot after) in system memory through the GART, snooped; its read pointer is published by doorbell (BAR2 byte `0xbc0`). Entries: client 4 source `0x3c` = frame start (`OTG0_OTG_GLOBAL_SYNC_STATUS` bit 0 enables, bit 4 clears); client `0x14` source 181 = graphics fence; client 8 source 224 = DMA trap. `dev.drmn.<unit>.irq` counts.
- Hubs (`gmc.rs`, order of spec 05 §5.1): both get the GART flat table, AGP off, dummy page, L1 buffer and a read-modify-write of L2 (keeps firmware's ECO bits), context 0 (`0x007ffe01`, L2 `0x00080e01`, L1 `0x00001d59`), fifteen user contexts and the invalidation engines. The graphics hub (GFXHUB) first, then the memory hub (MMHUB, shared with the display), checking the frame counter after each step. GART is 2 MiB (1 GiB of GPU space) plus a dummy page from a 44-bit DMA tag. Invalidation uses engine 17 with the memory hub semaphore.
- Doorbells (`doorbell.rs`): `RCC_DOORBELL_APER_EN`, the handler's range (dword `0x2f0`, 2) and DMA's (RSMU `0x500ef0`) programmed via NBIF index/data (`0x50`/`0x54`, index restored).
- Left as firmware set them, unlike Linux: L1 TLB control `0x501`, fault control 2, AGP window registers.

## 4. Security processor, firmware and power

- **PSP** (13.0.5): the secure OS already runs (`C2PMSG_81` nonzero). The driver creates the ring (MP0 `C2PMSG_64`, `_67`, `_69` to `_71`; 64-byte frames), loads `psp_13_0_5_toc.bin` (offset `0x100`, 1,536 bytes, command `0x20`), sets up the trusted memory zone (`0x05`, flags 2, `0xa00000` bytes at `0xf41e000000`). Every buffer is in video memory. Teardown destroys the zone (command `0x07`) then the ring (`DESTROY_RINGS` `0x00030000`); a chip reset needs it because the security processor survives mode-2 reset.
- **Firmware files** are read by `kernel/src/firmware_files.rs` on a kernel thread (a sysctl writer cannot sleep), found as FreeBSD finds them: for each name LinuxKPI's `request_firmware` tries, the module `<name>.ko` (image between `_binary_<name>_start` and `_end`, `sys/tools/fw_stub.awk`), then `/boot/firmware/<name>`, then `/lib/firmware/<name>`. The modules are FreeBSD's `gpu-firmware-amd-kmod` packages, carried on the medium and installed as `fwget(8)` names them.
- **Engine firmware** (`gcfw.rs`): 12 images in PSP order (SDMA0, CE, PFP, ME, MEC1, MEC2, restore lists CNTL, GPM, SRM, IRAM, DRAM, RLC_G), then autoload, done when `RLC_RLCS_BOOTLOAD_STATUS` is `0xc0000001` and `CP_STAT` 0. Processors stay halted until released. Vendor file sizes are checked (`AMDGPU_FIRMWARE_DIR`).
- **Power firmware** (`smu.rs`): mailbox via `PCIE_INDEX2`/`DATA2` (`0x38`/`0x3c`), flags `0x3b10024`, message `0x3b10508`, response `0x3b10984`, argument `0x3b10988`. Messages: 2 version, 25 interface, 10 graphics reset, 15 clock, 16 features, 11/12/13 driver table (metrics, id 7). No message is needed to run at firmware clocks (600 MHz idle, 2200 loaded). GFXOFF is never allowed.
- **The graphics clock is held at its maximum** (`Amd::smu_hold_graphics_clock`, at engine start and after a chip reset: hard minimum and soft maximum = `MaxGfxClk`). Without it, the first heavy drawing after power-on hung a shader core in about a quarter of boots while firmware moved the clock. Why is not known; FreeBSD's driver does not hold it and hung once in 21 boots. Idle power is unchanged.

## 5. Display microcontroller, HDMI and mode setting

- **The firmware's mode is read, not assumed.** After the boot menu the X870E firmware may scale a 1024x768 picture to 1080p60 (viewport and pitch differ, `DSCL_MODE` 1). A mode set writes the viewport, sets pitch to the mode width and turns scaling off and bypasses it (`modeset::scaled`). "Firmware's mode" (controller off) restores what was found. A commit flips before it sets the mode, so a brief garbled frame shows.
- **DMCUB** (`dmcub.rs`, spec 08 §3.2): stop the platform firmware, hold in reset, PSP loads the image (type 51, 239,392 bytes), program windows 2 to 6, mailboxes and boot options, release (`SCRATCH0` `0x42` to `0x43`). The picture does not blank. PSP writes windows 0 and 1 itself at `0x0n00_0000` (not the `0x6000_0000` of the spec). Commands go through inbox 1 (64-byte slots, read pointer waited for).
- **HDMI** (`hdmi.rs`): audio encoder and endpoint setup (bracketed by clock-gating disable), audio clock, HDMI mode, AVI info frame, packet controls, enable and unmute; the endpoint is written from EDID short audio descriptors, speaker allocation and basic-audio flag. A mode set redoes the audio clock and the three clock-regeneration pairs (`hdmi::acr_values`: the HDMI table's N/CTS for 25.175 to 148.5 MHz, else N 4096/6272/6144, CTS = clock x N / (128 x rate)).
- **Audio order after boot:** `hdmi_audio`, `edid`, `hdmi` (display side), then the tone. Until `hdmi` the pin senses no display. The codec's audio info frame lands in `AFMT_AUDIO_INFO0` (`0x170`), so the display driver does not write it; with a stream running `AFMT_STATUS` reads `0x40000010`. Which clock-regeneration pair hardware picks at 48 kHz is unknown.
- **DDC** (`ddc.rs`, spec 08 §4.7): hardware I2C engine, arbitration and pin hand-over restored on every path, up to four transactions per run. `MICROSECOND_TIME_BASE_DIV` reads `0x00120218` rather than `0x00120264`; try prescale 500, then the platform's value. Test vector: the Dell ST2421L's EDID (`tests/corpus/x870e/abyssbsd/edid-hdmi-a-1.txt`).
- **Mode setting** (`timing.rs`, `modeset.rs`, `Amd::set_mode`): eight timing-generator registers; preflight, plan, stop, apply, start; `snapshot`/`plan_restore` put firmware's values back exactly. Without a clock change (1080p50, 576p) only timing and request fields change. With one: stop packets, blank, stop generator (over HDMI it counts on the transmitter clock), transmitter off (firmware command), new pixel clock (`dmcub::set_pixel_clock`, header `0x10000280`, window 3 holding the video BIOS copy), timing and request registers, start blanked, encoder HDMI mode and stream setup, AVI, packets, transmitter on, **reconnect the encoder front end**, unblank. Both transmitter commands clear the front-end connection (`DIG_FE_CNTL` 0, `DIG_BE_CNTL` bit 8); without the reconnect the monitor shows no signal though all else looks right. `DIG_FE_CNTL` writes read back 0 until the generator runs. A pixel-clock change without the transmitter pair loses the signal until reboot.
- Verified: all seven modes, each returning to 1080p60.
- **Not built:** interlaced modes (DCN 3.1.5 has no converter or field fetch; the card does not offer them); pixel clocks above 148.5 MHz (no display to test; 4K also needs larger surfaces and, above 340 MHz, SCDC scrambling).

## 6. Graphics, DMA and compute engines

- **Graphics** (`gc.rs`, `pm4.rs`, `mqd.rs`, `kiq.rs`): golden settings (22 entries), per-VMID shader memory config, clear-state buffer (949 dwords), processors released (`CP_STAT` is not waited idle).
- **The graphics ring runs only through the kernel interface queue (KIQ):** KIQ is programmed directly on MEC2 pipe 1, then `SET_RESOURCES` and `MAP_QUEUES` map the graphics queue with its descriptor. With ring registers alone the firmware faults at address 0. Doorbells are 64-bit. The write pointer is a **count that never wraps** (ring offset = count mod size); a wrapped pointer stalls at the first wrap.
- **Address spaces** (`vm.rs`, four levels in video memory): the ring switches a VMID's table and flushes by packets (`gmc::ring_vm_flush`). A fetched indirect buffer's page must be mapped executable (a fault sticks until reboot). Top-bit addresses stay sign-extended in packets and are masked for page tables.
- **Flush on the engine that waits:** on the graphics ring the base and invalidation writes are made by the prefetch parser (`WRITE_DATA` engine select 1), because the acknowledgement wait runs there; made by the micro engine, the wait could pass on a stale acknowledgement and hang.
- **A job switches and flushes only when needed:** not when the engine's last job had the same address space and no mapping was changed, removed or reset (`Render::vm_check`).
- **Job:** pipeline sync, address-space flush, `CONTEXT_CONTROL`, frame control, indirect buffers, `RELEASE_MEM` fences, `SWITCH_BUFFER`, padded to 256 dwords. A client's fence word is written by a small indirect buffer in its own address space; fence packets live in the reserved top 4 MiB.
- **DMA engine 0** (`sdma.rs`): reset pulse, ring registers, doorbell, translation, self-test; job = previous fence, address-space switch (invalidation engine 13), buffers ending on 8 dwords, fence and trap.
- **Compute:** eight kernel queues on MEC1 (pipe `n mod 4`, queue `n div 4`, doorbell dword `6 + 2n`), mapped together (mask `0x03030303`). The interface offers slots 0 to 3 only: a job on queue 4 did not finish while queue 0 was busy (cause unknown).
- **Fence interrupts:** `CP_INT_CNTL_RING0` bit 26 (graphics) and `CP_ME1_PIPE0..3_INT_CNTL` (from `0xc214`) bit 26 (compute); waiters sleep with 50 ms (render) or 20 ms (syncobj) fallback.
- **Watchdog** (`Render::hang_check`): idle time is not counted against the next job.

## 7. Render node and Mesa

`dri/renderD<128+N>` speaks `amdgpu` 3.64: `INFO`, `GEM_CREATE/MMAP/VA/OP/METADATA/WAIT_IDLE`, contexts, buffer lists, `CS` (IB, fence, syncobj chunks), `WAIT_CS`, syncobjs ([overview](overview.md) §5.1). The interface is `drmn/src/amd/render.rs`, shared with Southern Islands behind the trait `Chip`; this chip's half is `rdna2/jobs.rs`.

- libdrm on FreeBSD finds the device by `devname` plus `hw.dri.<N>.busid` and `.modesetting`; the context answer's id is its first dword; context query is operation 4; sharing is by PRIME.
- Mesa does not use the compute and DMA rings by default; `tests/graphics/amdrender.c` exercises them.
- **`CS` chunks:** `SYNCOBJ_IN` (4) and `SYNCOBJ_TIMELINE_WAIT` (8) are waited for (no fence: `EINVAL`); `SYNCOBJ_OUT` (5) and `SYNCOBJ_TIMELINE_SIGNAL` (9) take the job's fence (a non-growing point refused before running). Buffer lists (`BO_LIST` or inline `BO_HANDLES`) get the job's fence as a write fence; a job waits for external and other-ring fences on its buffers, not its own ring's.
- A thread `amd-fence` (started on first use, gone after a second idle) wakes fence waiters, with a 50 ms fallback, and looks for a hung ring only on engines a registered fence is on.
- `glmark2` completes and Sway's `gles2` renderer draws with every client's buffer imported.

## 8. Reset, preemption and sharing

- **Ring reset:** a job with no progress for 2 s gets its ring reset and its jobs completed. Graphics: `CP_VMID_RESET`; compute: `UNMAP_QUEUES` with reset; DMA: engine reset (the freeze step is left out, registers unspecified). The guilty context (first unfinished job's) reads as guilty. It and every context with a job behind it on that ring are refused with `ECANCELED` from then on, so that their clients make new ones, as in the reference (`amdgpu_fence_driver_force_completion`); the others go on. All contexts read that a reset happened. `tests/graphics/amdhang.c` checks each engine.
- **Full chip reset** (`reset.rs`), used when a ring reset fails: flag `BIOS_SCRATCH_3` (BAR5 `0x13c`) bit 29; destroy PSP zone and ring; save PCI state, clear bus mastering; SMU message 10 argument 2; restore; poll `RCC_CONFIG_MEMSIZE` (`0xde3`); run the video BIOS `ASIC_Init` (`atom.rs`, image from ACPI `VFCT`, done when scratch 7 bit 9); re-establish interrupts, hubs, PSP, firmware, engines, then display. The display keeps scanning. The contexts end that had an unfinished job on any engine when the rings were taken away; jobs submitted meanwhile wait, and run once the chip is built again (`amdhang` with `chip`). The registers holding top of system memory and video memory location (`gmc::MEMORY_LAYOUT`) are saved and restored, or engines run at a third of speed. The reset itself keeps a waiting job about 0.07 s. A hang costs about 3 s and the next Sway start is full speed.
- **Open:** after a `chip_reset` trigger the graphics runs at half speed (6.5 W against 64 W under load, same reported clocks and registers; not the BIOS initialization or GFXOFF). Suspect a configuration set only at power-on.
- **Preemption:** DMA preemption works; compute and graphics preemption are unverified (the firmware did not write the fence of preempt-without-unmap on an idle compute queue) and nothing preempts a job.
- **Sharing:** render-node buffers export and import with PRIME (`tests/graphics/amdprime.c`).
- User-mode queues need a firmware scheduler this hardware lacks; requests `0x16` to `0x18` are refused.

## 9. HDMI audio stream

The display side is §5. The stream side is `drivers/sound/hda` (see [audio](../devices/audio.md)): the Radeon's controller (`1002:1640`) and codec (ATI `0xaa01`, pins 3, 5, 7, 9, 11, one converter each; pin 3 and converter 2 are endpoint 0). `dev.hdaa.<unit>.tone` (seconds, 1 to 20) plays on a kernel thread; `dev.drmn.<unit>.afmt_probe` logs the display audio registers. Output stream 0 over a two-entry buffer descriptor list, polled with no interrupt (`Controller::play`; dropping `Playback` stops it). The kernel test `hda_controller_codec_and_function_group` plays it on QEMU's `hda-duplex`.

## 10. Performance

Against stock FreeBSD 15.1 with `drm-612-kmod` 6.12 and Mesa 26.2.2 on the same board, same binaries (`tests/perf/graphics/README.md`).

| | AbyssBSD | FreeBSD |
|---|---|---|
| glmark2 score | 11,879 | 10,729 to 10,938 |
| geometric mean of 32 tests (FreeBSD = 1) | 1.082 | 1 |
| `drm.submit.gfx` (ns) | 7,580 | 7,570 |
| `drm.submit.gfx.batch`, per job of 1,000 (ns) | 3,430 | 7,700 |
| `drm.submit.compute` (ns) | 8,096 | 7,575 |
| `drm.submit.compute.batch` (ns) | 33,240 | 7,570 |
| `drm.fence.signalled` (ns) | 119 | 139 |
| `drm.bo.create4k` / `create1m` (ns) | 1,256 / 82,555 | 2,196 / 37,147 |

Behind: `buffer` (map update) 0.97, `shadow` 0.99; `drm.bo.create1m` (pages are made one write fault at a time; FreeBSD makes the buffer whole); `compute.batch` (the previous job's fence polled in system memory).

What the speed rests on:

- fence words and interrupt ring in system memory (reading video memory across the bus costs about 0.7 µs a word);
- buffers asked `AMDGPU_GEM_CREATE_CPU_GTT_USWC` are write-combined (frames) and read by engines with snoop off (both must change together);
- a buffer's pages are allocated as aligned runs up to 2 MiB and mapped with `FRAGMENT`, so the translation cache holds one entry per run;
- a 32 MiB video-memory pool (224 to 256 MiB) serves buffers asked in video memory and marked local (`VM_ALWAYS_VALID`, not shared, not exportable or scanned out). Moving render targets there gains nothing.

## 11. Debug triggers

One-shot sysctls `dev.drmn.<unit>.<name>` (written 1), published unless `hw.drmn.debug=0`: reads (`discover`, `display`, `memory`, `vram`, `gc_probe`, `smu_probe`, `smu_metrics`, `fence_words`, `afmt_probe`, `ddc_probe`, `mode_probe`, `vbios_dump`; `sink` and `irq` always), bring-up pieces (`psp`, `gmc`, `gmc_mm`, `interrupts`, `doorbells`, `dmcub`, `gc_fw`, `gc_ring`, `gc_vm`, `asic_init`), display (`flip`, `mode=<code>`, `hdmi`, `hdmi_off`, `hdmi_audio`, `edid`, `link_reconnect`, `refresh`, `panic_restore`) and disruptive tests (`gc_hang`, `gc_fault`, `gc_preempt`, `sdma_preempt`, `chip_reset`, `chip_reset_no_init`, `smu_gfxoff_allow`, `smu_gfxoff_disallow`). Run one that can hang the machine only after the user agrees, and set `BootNext` first so a reboot does not start Fedora.

## 12. Not built

- Interlaced modes, pixel clocks above 148.5 MHz; a clock action for deadline hints (the engine already runs at top clock); `OUT_FENCE_PTR`.
- Hot plug for connectors other than HDMI-A-1.
- Compute and graphics preemption; wave-kill soft recovery; the DMA freeze step.
- In-place scan-out of other sizes, pitches and modes.
- HDMI sound through the sound engine on the 610M; Vulkan capture; anything on the Navi 22 beyond §13.
- The half speed after a reset; why the clock hold is needed.

Tests: `tests/graphics/amd{render,sync,prime,vram,hang}.c`, `kmsflip.c`; captures `accept-x86_64-amd-*.png`.

## 13. Navi 22

The same generation with a memory of its own (12,272 MiB of GDDR6). It is the same device to the driver (`rdna2::Amd`); `amdgpu/src/rdna2/part.rs` says which chip it is, and `amdgpu/src/navi`, `drmn/src/amd/rdna2/navi.rs` hold what only this one has. At attach the driver reads its discovery table and changes nothing. **Its start then makes it a graphics card with a DisplayPort screen, on which Sway runs (Mesa `radeonsi`); the picture is dark for part of the start. All of this ran on the card.**

| Block | Against the Radeon 610M |
|---|---|
| Graphics, compute, DMA (GC 10.3.2, SDMA 5.2.2, two DMA engines) | same registers |
| Graphics translation hub, interrupt handler, host data path | same registers |
| Multimedia translation hub | its registers are elsewhere, laid out as arrays like the graphics hub's |
| Display (DCN 3.0.0, six pipes and links) | same registers but for the hub (`DCHUBBUB_*`) and where video memory is (`DCN_VM_FB_*`) |
| Security processor (11.0.11) | same mailbox; the driver may have to load its operating system |
| Power firmware (11.0.11) | loaded by the driver; its own mailbox and message numbers |

Register lists come from AMD's headers and are read only if the chip's discovery table gives the segment bases they were computed from. `dev.drmn.<unit>.{bus,host_path,interrupts,security,power,memory_hub,display,graphics}` each log one group; `vbios_dump` logs the video BIOS, `blocks` what the discovery table lists.

As the firmware leaves the card (`tests/corpus/z690a/abyssbsd/navi22-as-found.txt`): the secure OS does not run (`C2PMSG_81` 0), the engines are halted, video memory is at GPU address `0x80_0000_0000`, pipe 0 shows 2560x1440 from its start, and the window onto it (BAR0) is 256 MiB, which FreeBSD's driver resizes to 16 GiB and this one does not. Words beyond the window go through the index registers. The video BIOS asks for the memory's training, whose results are in the last 20 MiB; there is no security processor database, and the chip already holds a result. Its power table has format 16, though AMD's header says 15; size and layout are the same.

**Automatic start** (`Amd::start_card`). Loading `amdgpu` starts the card, on the thread that attaches it. The start turns the firmware's picture off for good, so all that it needs is looked for first. The log says `started after N ms`, or `NOT started, or in part` and why.

| What fails | What is left |
|---|---|
| A firmware file or the video BIOS's power table is missing | the firmware's picture |
| The picture is on HDMI or an unknown output, or its monitor does not answer or has not the mode | the firmware's picture |
| The engines, with the picture still there | the firmware's picture |
| The engines, with the picture gone | a card that shows and does not draw |
| The security processor or power firmware, after the memory's training | a dark screen; the machine goes on |
| The display, with or without a monitor | a render node; a dark screen |

`hw.drmn.kms=0` starts nothing, and leaves the triggers; `devmatch_blocklist=amdgpu` keeps the module from loading. All three were seen on the card (`navi22-reset.txt`): the console on its monitor two seconds after the module attaches, and with a firmware file missing or `hw.drmn.kms=0` the firmware's picture left as it was. With no monitor at the start, the card is made all the same, its output disconnected, and shows on a monitor plugged in later (*Without a monitor*, below).

Each step of the start is a trigger as well, and does the ones before it that were not done:

1. `hubs`: the two translation hubs.
2. `psp`: the training of the GDDR6 memory, if the video BIOS asks for it (`navi/training.rs`; the long one overwrites the first 32 MiB, which are kept and put back), and the secure OS, both only if the bootloader still waits for them; the table of contents; the power firmware; then the trusted memory zone.
3. `gc_fw`: the engines' firmware and the RLC's autoload, then power management. The power table comes from the video BIOS (data tables 15 and 2). Not allowed: switching graphics power off when idle, gating the hub's and video's power, link deep sleep.
4. `engines`: the graphics ring, eight compute rings and one DMA engine, each tested. The register bus is remapped first for the addresses Mesa uses.
5. `render_node`: interrupts, then a graphics card without a display, whose render node programs draw through. `graphics_card` (below) has the display too.

Programs are told what the card has, not what its name promises: `navi/device.rs` reads the compute units and render backends of each shader array, the parts of the cache that are off, the clocks from the power table and the firmware's versions from its files. Their buffers are in video memory: 84 MiB within the window, for those the processor touches, and the rest beyond it, which the DMA engine clears and copies. Each client has 8 MiB for page tables; the driver keeps a copy of the entries, for a read across the bus is slow. A run of 2 MiB of video memory has one entry in the directory and no page table, and up to 8 MiB are mapped as one run. The processor's writes through the window are flushed before each job, and what it has read is dropped after one. A hang is recovered from by a reset of the ring, or of the whole chip if the ring does not come back (below).

After the start the card idles at 500 MHz and 19 W with all 30 power features asked for; graphics, eight compute queues and the DMA engine pass their tests (`tests/corpus/z690a/abyssbsd/navi22-start.txt`). The memory's training turns the display's timing generator off (`OTG0_OTG_CONTROL` `0x1300`, `0x11301` before), its mode and address unchanged.

`glrate` fills 170 Gpixel/s, computes 12.1 TFLOP/s and draws 4.5 G triangles a second. Reads scattered over 256 MiB reach 4.8 Gfetch/s; with page runs of at most 2 MiB (`navi22-render.txt`) they reached 2.07. The power firmware moves the memory's clock with its use: 96 MHz while the card's own cache serves a test, 1124 MHz in reads scattered over 256 MiB.

`memory_place` logs where video memory is, how much the window reaches, and what the training would use; it writes nothing but the index registers. `metrics` logs clocks, power and temperatures; `gc_fault` the hubs' faults. `chip_reset` resets the whole chip ("mode 1", by the power firmware or else the security processor), runs the video BIOS's initialisation and starts the engines again; the memory's contents are lost. Without a graphics card the display then stays dark. The second DMA engine is not driven.

**Display** (`navi/{outputs,link,pipe,clocks}.rs`, `drmn/src/amd/rdna2/navi_display.rs`). The way there is differs from the Radeon 610M's, which is HDMI: here the monitor is on a DisplayPort output, so the driver trains the link itself, with the code the D700 uses (`common/displayport`).

- *Outputs:* the video BIOS's data table 22 lists the connectors with their encoder blocks, table 12 the pins. This card has two DisplayPort outputs (blocks 4 and 0, plug lines 5 and 0, side channels 5 and 3) and two HDMI ones (blocks 2 and 3), which are listed and not driven.
- *Pipe:* the first of each part. Its registers are read before the memory's training stops it, and every mode starts from those values; the fetch times are worked out for the hub's reference clock, 50 MHz. The pixel clock is a ratio of the 730 MHz reference and needs no firmware command.
- *Clocks:* the power firmware is asked for the least frequency of each through the display's own mailbox (`0x58a28`), then the dividers are set. The memory's clock is held at its highest while a display is on, for the pipe cannot do without memory for the 404 µs a change takes.
- *Wires:* commands to the display microcontroller initialise, turn on, drive and turn off a transmitter. Its firmware is loaded first, with the video BIOS from the `VFCT` table.

Triggers, each logging what it did: `display_state` (reads only), `display_fw` (the microcontroller), `display_sink` (asks the monitors), `display_pipe` (clocks and timing, blank), `display_on` (the console on the monitor the firmware used, in the firmware's mode; needs `psp`, `gc_fw` and `display_fw` before it) and `display_off`. The plane is shown from a vertical blank: in the middle of a frame the pipe runs dry once. A blank pipe reports that it runs dry, a shown one does not.

On the card (`navi22-display.txt`) the console came back at 2560x1440 and 60.000 Hz over four lanes of 2.7 Gbit/s, and again after each of three times off, in 0.35 s. With the memory's clock held the idle card takes about 42 W, against 19 W with the display dark. No other mode, output or monitor was tried.

**The graphics card** (`drmn/src/amd/rdna2/navi_card.rs`; what the automatic start makes; by hand, trigger `graphics_card`) has one screen and the render node in one, in place of the firmware framebuffer's card.

- *Modes:* the monitor's, no bigger than the firmware's picture, within the pipe's clock, carried by the link, and with rows that are a multiple of 256 bytes. What is wanted is kept apart from what runs (`si/modes.rs`, shared with the D700), and the console comes back in the firmware's mode. In a mode with shorter lines the pipe starts a frame, and fetches its first lines, more lines ahead: as long as in the firmware's mode.
- *Frames:* a program's buffer is shown where it is in video memory if it is in rows; the plane offers no other layout, and refuses a tiled or compressed buffer. One in system memory is copied to one of two surfaces before the 48 MiB mark, which takes 14 ms at 2560x1440: too long for the fast modes. So a large buffer that may be shared goes past the window when the window is full. Buffers within the window have 84 MiB. The frame's start interrupt stays on. `dev.drmn.<unit>.events` counts the frames, and how often the pipe was found to have run out of pixels.
- *Plugs:* the DisplayPort outputs' lines interrupt, and a thread looks every second as well. A monitor that comes back, on either output, gets the picture again, and programs are told. A mode that does not come up is tried four times.
- *Without a monitor (`navi22-late-monitor.txt`):* if the firmware showed nothing, or runs the pipe with nothing plugged in anywhere, there are no values of its own to start from. The driver then powers the first pipe as after a reset and writes the values built in for it (`navi/fresh.rs`): what this card's firmware sets for 2560x1440 at 60 Hz, and what the reference writes where the capture has nothing; a register of which neither tells keeps its own value. No mode is set and no clock is held until a monitor comes. The first one's preferred mode, no bigger than 2560x1440, becomes the console's, as the firmware's mode is otherwise; a larger monitor gets a smaller mode, and a later monitor without that mode shows the console's corner. The console moves to the card, unless it draws on another one, whose screen is left alone. Only the DisplayPort outputs count here too. What the firmware leaves in the pipe without a monitor has not been captured: `display_state` logs it.
- *Sound (`amdgpu/src/sound.rs`, `navi/sound.rs`):* a monitor that says it plays has sound with every mode, over DisplayPort. Before the pixels start, the encoder takes the audio endpoint of its number (or the first that the board wires), the endpoint is told what the monitor plays, and the endpoints' 24 MHz clock is set as a ratio of the 730 MHz reference. Once they run, the endpoint announces the monitor, which `hdaa` sees at the pin within 250 ms, and samples go between the pixels. The sound ends before the pixels do, and when the monitor is pulled out. `display_sound` logs each output's state; `m` to `n` is as 512 times the sample rate to the link's clock, so it shows whether the clock is right: 2988 to 32768 for 48 kHz at 270 MHz (2982.6 exactly). Heard on the card's console, each channel on its side; not tried across mode sets and chip resets.
- If only the display fails to start, there is a render node without it.
- *Reset of the whole chip* (`rdna2/reset.rs`), by the trigger or after a ring that does not come back: the firmware files are read first, and nothing is touched if one is missing. The picture is turned off, and nobody gets to video memory until the chip is up. The clients' page tables are then written again from the driver's copies, and every context ends, for what was in its buffers is lost. The display loses what the firmware set up, so the driver reads those registers when the screen starts and writes them back (`navi/kept.rs`), after the first pipe has its power again; then it sets the mode that is wanted. If the chip does not come back, jobs are refused and the screen stays dark until a restart or a later reset brings it. On the card (`navi22-reset.txt`) the console is back after 2.3 s. New programs draw, copy and compute after it. **Open, in Mesa 26.2.2:** a program that lives through such a reset, as Sway does, hangs the ring once with its first new shaders; Sway's screen is black meanwhile, and stays so until something new is drawn. Mesa copies a new shader's code to video memory with a helper context of its own (`si_get_aux_context`), which ended with the reset like every context there was. Mesa learns that only when that context next submits (`amdgpu_ctx_query_reset_status` with `full_reset_only`), so the first copy is refused and the engine runs what was there. With `AMD_DEBUG=nodmashaders`, which does without the copy, there is no hang, and Sway has its desktop back at once. `tests/graphics/gl_lost.c` shows it. A patch for Mesa is in the `mesa-bugs` repository (001); with it, on this card, there is no hang and Sway's desktop is back at once. The installer's medium carries it (`tools/mesa`, `mesa-libs`), and that package passes on this card too; FreeBSD's packages do not have it. The Mac Pro's contexts go on after its reset, so it does not show there. In that test's 64 MiB buffer nothing was lost, but the reference counts video memory as lost after this reset, and has no gentler one for this chip.

On the card (`navi22-card.txt`, kernel of 2026-12-25): all ten modes of the monitor, 640x480 to 2560x1440 at 144 Hz, each set in about 0.1 s, the pipe never dry. Sway shows a new picture in every frame at 60, 120 and 144 Hz, and jellyfish in a window draws 28,000 frames a second. A start without a monitor, and the monitor brought later by a KVM switch: picture, console and sound, the mode set in 77 ms. Not tried: a cable pulled, the second DisplayPort output, detaching the driver.
