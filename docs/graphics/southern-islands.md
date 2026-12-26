# Southern Islands: the Mac Pro 2013's two FirePro D700

Status: partly built

The `amdgpu` driver for Tahiti XT (Graphics Core Next 1.0, `1002:6798`): `2:0:0` (subsystem `106b:0128`, no display) and `6:0:0` (`106b:0127`, the monitor). The driver starts both at load, draws and shows on one card, sets modes and resets a hung GPU. The machine track is [the Mac Pro](../hardware/macpro.md). General design: [overview.md](overview.md).

Code: `drivers/gpu/amd/amdgpu/src/si` (hardware, MIT with AMD's notices), `drivers/gpu/amd/drmn/src/amd/si` (kernel half).

## 1. Reference and licence

The reference is AMD's driver as the `https://github.com/JamesKane/AbyssBSD` fork runs it: `drm-kmod` (mirror `~/Projects/OS/forks/drm-kmod.git`) at `e90c912900` (branch `sysfbdrm`), `drivers/gpu/drm/amd`, stock plus four changes. It is read directly (MIT). `drm/radeon` is not the reference, except where noted for order. The Southern Islands list of sections in `~/Projects/OS/chinese-wall/specs/amd-southern-islands` and the Mac Pro thermal specification (sections 03, 05 to 07) are the best map.

Check each file's licence first. Of 2,375 files in `amd/`, 2,364 are MIT. `GPL-2.0 OR MIT`, used as MIT: `amdgpu_preempt_mgr.c`, `amdgpu_res_cursor.h`, `amdgpu_vm_pt.c`, `amdgpu_vm_tlb_fence.c`, `amdkfd/kfd_svm.h`. **Not read:** `amdgpu_vkms.{h,c}`, `amdgpu_freebsd.c`, `amdgpu_trace_freebsd.h`, `display/amdgpu_dm/amdgpu_dm_trace_freebsd.h`, `include/asic_reg/dcn/dcn_4_1_0_sh_mask.h`. None is on the path. Files of the DRM core or `ttm` are checked one by one.

## 2. Differences from RDNA2

| | Raphael ([radeon](radeon.md)) | Tahiti |
|---|---|---|
| Registers | BAR 5 | **BAR 2** (256 KiB); video memory BAR 0 (256 MiB window) |
| Discovery | IP table | PCI ID |
| Firmware loading | security processor | the driver, block by block |
| Video BIOS | `atomfirmware` | legacy ATOM tables, same interpreter |
| Display | DCN 3.1 and microcontroller | DCE 6.0 |
| Power management | firmware's | the driver builds the system management controller's (SMC) state tables |
| DMA | SDMA 5 | two older engines |

## 3. Behaviour the machine needs

| Fork change | Requirement |
|---|---|
| Virtual voltage IDs are replaced only after every table holding them is parsed | only `PowerPlay::resolve` yields millivolts |
| No display-clock voltage floor | `si::policy` (but see §12.4 for the display's own requirement) |
| While the machine's power limit is on, each GPU holds its lowest state (the D700's BIOS has no thermal state: the 300 MHz battery state) | fed by `asmc` |
| A limit already on when power management starts is applied | the limit is a state, not an edge |
| A video decoder firmware that fails validation (the monitor GPU's, every boot) leaves the device up | video decoder not built |

## 4. Attach, video BIOS and power data

- `vgapci` gives a Southern Islands GPU BAR 2, BAR 0, a 40-bit DMA tag and one MSI. `drmn` reads memory size (all ones: no answer; zero: not initialised), the leakage register and the BIOS from ACPI `VFCT`, and turns bus mastering off (Apple's firmware leaves it on). `gop-kms` keeps the display until the driver makes its card.
- `VFCT` blocks are picked by the function's own bus (both GPUs are `0:0` of `6798`), with the first other as fallback.
- `si::voltage` runs `SetVoltage` (table 67, rev 3) for IDs `0xff01` to `0xff04`; an ID with no voltage refuses the table (the GPU keeps boot clocks). Leakage registers read `0x2ad2` (bus 2) and `0x2d12` (bus 6), giving 893/1062 and 881/1043 mV. The BIOS's leakage objects (modes `0x10`, `0x11`) list five bins that agree.
- `si::powerplay` (table format 6): states, levels, clock-to-voltage tables, limits (129 W, containment from 87 W, 20% overdrive), leakage voltage rows, phase-shedding limit, fan table, voltage timings; the boot state takes `FirmwareInfo`'s clocks (450/150 MHz, 881 mV). Tables asking for what the D700 lacks are refused. All three voltages are set through pins (core: 16 steps, 800 to 1156 mV). Performance state: 300/150, 450/1370, then 650 and 850 MHz at virtual IDs.
- Outputs: both BIOSes list six DisplayPort connectors (hot-plug pins 1 to 6, AUX `0x92`, `0x93`, `0x90`, `0x91`, `0x94`, `0x95`); the monitor is on the sixth of bus 6. Both GPUs have 6144 MiB, memory module index 2, 32 compute units and all eight render backends; macOS shows a 27 MHz reference clock, engine 450 to 850 MHz and memory 150 to 1370 MHz.
- Firmware files (not in the repository; AMD's from `drm-kmod-firmware`), in `/lib/firmware/amdgpu/`: `tahiti_{smc,mc,pfp,me,ce,rlc}.bin`. `tahiti_smc.bin` SHA-256 `6fa1ebd7df9eabfe5764e3f4f1791bfb87a0c9ba970698680bf276b71e5cfa51`, `tahiti_mc.bin` `d33b357cce7af8eabea0fa22197131e7a337fd4201a8cff96ad288cd882af533`. The containers' CRC field is not a CRC-32 and is not checked.

## 5. System management controller and policy

- `si::smc`: the controller's memory through an index/data pair only `Controller` touches; bounded big-endian access, reset, clock, firmware load, messages (100 ms), halt (says whether it stopped), resume, level forcing, firmware header at `0x10000`. An access must lie in the 128 KiB and header addresses are checked. Each GPU's one owner holds a sleepable lock.
- `si::policy::plan(table, voltage steps, displays, heat)` is pure. Cool: performance state. Hot: the thermal state, on the D700 the 300 MHz battery state, lowest level only. The reference's adjustment rules apply. No battery rules or video clocks. Displays unknown keep the memory clock fixed (not reachable from the driver's calls).
- With a monitor: its memory stays at 1370 MHz unless the display's blank allows a change.

## 6. Tables

`si::tables` (layouts of `sislands_smc.h`, packed big-endian; offsets printed from the C compiler: a level is 148 bytes, the state table 3012), `si::state`, `si::clocks`, `si::arbitration`, `si::memory_registers`, `si::estimation`, `si::fixed` (32.32 arithmetic of `drm_fixed.h`).

- A level's voltage is the first step at or above it. Standard voltages are the leakage table row matching the core voltage row (a voltage with no row takes the next row up).
- Power limits 129,000, 87,000 and 69,000 mW. Overdrive, phase shedding, serial regulators and the platform power manager are left out.
- Clocks come from `ComputeMemoryEnginePLL` (60) and `ComputeMemoryClockParam` (70), which only calculate; spread spectrum from `ASIC_InternalSS_Info` (both clocks are spread on the D700, so "run without spread spectrum" does not apply); the 256-entry engine clock table.
- A memory timing set writes hardware: `DynamicMemorySettings` (63) programs the live timing registers, which the driver reads back. So the arbiter moves to its second register set first (`switch_to_second_registers`); keep that order.
- The memory register table comes from `VRAM_Info` 2.1 for the module `BIOS_SCRATCH_4` names.
- State table bytes 0 to 3 are `00 55 0b 02` (`0a` in byte 2 on bus 6): internal thermal protection, system flags `0x55` (battery-power pin, GDDR5, regulator-hot, configurable regulator-hot pin), highest-voltage step, extra flags. The regulator-hot pin is 6. The ultra-low-voltage state copies the initial state; the ACPI state's level is 800 mV with no clocks.
- Every table the controller gets at start and first switch is byte-identical to the machine's trace.
- `si::activity`, `si::golden_tables` and `si::graphics_tables` are generated from the reference. To print layouts again, compile a C file that defines `u8` and `u32`, includes `stdbool.h` then `sislands_smc.h`, and prints `sizeof`/`offsetof`, with `gcc -w -I <kmod/drm>/drivers/gpu/drm/amd/pm/legacy-dpm`.

## 7. When to switch

`si::dpm`: `set_up`; `Design::prepare` (everything that can fail without hardware); `enable` (voltage control, memory register table, timers, firmware, every table, counters, delays, controller start, throttling, thermal controller with fan table); then changes. A fan of zero maximum duty loads no fan table and sends no `StartFanControl`.

One call per thing that changes: `Design::displays_changed`, `platform_limit_changed`, `gpu_heat_changed`. The library keeps the last displays and heat, so one does not clear another. On each change: plan (an impossible plan sends nothing), tell the controller of the displays, send nothing more if the planned levels equal the running ones, else switch and allow all levels, or only the lowest when hot. After a failed switch the running levels count as unknown. The first update after `enable` always switches.

`Heads` is the controllers on (a bit each), the first one's blank and the display engine's clock; a controller belongs only with a mode set. Said to be on when it is not, it stops the power controller, which waits for a blank to change the memory's clock in, and power management is given up. Where nothing runs yet, as after a reset, the clock alone is said first, for its voltage, and the controller once it is on. With displays on, only the first controller's index is written (the reference's watermark write is skipped by its own bug, followed as it behaves).

Order after `enable`: displays (first switch), a limit already on, then `renew_thermal_range` once.

## 8. Before power management

The reference does this before power management; the driver does what matters and skips the rest (the capture shows power management reads none of the skipped registers).

| Step | Decision |
|---|---|
| `asic_init` only if memory size 0 | skip (unposted GPU refused) |
| `BIOS_SCRATCH_2/6` flags, PCIe read request size, `pcie_gen3_enable`, `program_aspm` | skip, and require an 8 GT/s link |
| Revision from `CC_DRM_ID_STRAPS` | done |
| Golden registers (170 patches) | done (`si::golden`) |
| Memory maps, GART, interrupt ring, graphics and DMA setup | engine bring-up (§10) |
| Memory controller microcode | done (`si::memory_engine`) |
| Run list controller | not needed for power management (`radeon` loads it after starting it) |

- **Golden settings:** an entry that clears every bit writes without reading; others read, clear and set **unmasked**, as the reference does for chips of this age (two entries set bits they do not clear). Order matters for `GRBM_GFX_INDEX` selection and the two PCIe index pairs.
- **Memory engine** (`gmc_v6_0_mc_load_microcode`): if not running, reset, write 36 settings and 7,808 words, start, wait up to 100 ms per channel for training. Stricter than the reference: every refusal before the first write (memory wanting another file, `MC_SEQ_MISC0` top byte `0x58`; all-ones reads); a running engine must report training done; failed training is an error. Loading retrains memory and nothing undoes that. Firmware leaves the engine stopped and the link at 8 GT/s.
- **Survey:** `drmn` logs at attach the registers power management starts from (`si survey <bus>: ...`), the revision and memory type, and the golden settings not yet made (`si golden <bus>: <register> <now> <would be>`, 41 previewed; about 32 on a cold boot). `0x52c` holds 28 bits against 32 written and is always listed. Compare a cold-boot log with the capture:

```sh
AMDGPU_SI_CAPTURE_DIR=<capture>/freebsd3 AMDGPU_SI_SURVEY_LOG=<messages> \
    cargo test -p amdgpu a_logged_survey -- --nocapture
```

## 9. Shutting power management down

`Design::disable` is `si_dpm_disable` in the same order: fan mode and minimum back and `StopFanControl`; voltage response, thermal protection, containment, activity accounting off; spread spectrum off; `ResetToDefaults`, controller reset and clock stopped; arbiter back to its first registers. Every step is tried whatever failed before; failures are returned afterwards. It does not restore firmware's state (deep-sleep clock, thermal controller, fan tachometer, timers, display gaps, arbiter gating stay), so **power off after a run**. A start that fails between the arbiter switch and controller start is left as it is (the second registers hold copies). Tested on the model only: no capture has a shutdown.

## 10. Engines

`si::engines`: checks, ten steps in the reference's order, ring tests, fence and interrupt, and turning everything off. `si::trial`: page tables, indirect buffers and faults. All up or all off: a failed step, a failed trial or the driver's stop turns off DMA engines, command processor, interrupts, translation and last bus mastering (on only from step 5).

- **Address map:** video memory `0xf4_0000_0000`, the driver's 1 GiB system window `0xff_0000_0000`; faults go to a dummy page and may interrupt.
- **Process space:** 256 GiB; directory 512 KiB, page tables 8 KiB (4 MiB each). Directory entries hold the memory controller address of a table; page entries hold the video memory **offset**.
- Three command rings (one graphics) and two DMA rings. The graphics block wait for quiet runs its full tenth of a second once the run list controller runs, as the reference's; `idle_interrupts` says.
- **The run list controller is left running when turning off**: stopping it, or reading `RLC_STAT`, after a fault can hang the card and reset the Mac (cause unknown).

### 10.1 Automatic start

Loading `amdgpu` starts each GPU in turn (about 330 ms and 620 ms): engines (ten steps), power management (all five), clock gating, then the card for programs, replacing the firmware's card if this GPU has the picture. No waits, no survey log. The log says `engines: started after N ms` or `NOT started`.

| What fails | What is left |
|---|---|
| A check refuses, or a firmware file is missing | nothing written: firmware's picture |
| An engine step | engines off; firmware's picture |
| Power management refuses before writing | GPU used at firmware clocks |
| Power management fails after starting | shut down, engines off, no GPU for programs |
| No card can be made | both off; firmware's picture |

- If the machine hangs, do not load the module: `hw.drmn.kms=0` identifies only (triggers then apply), `devmatch_blocklist=amdgpu` or `boot_safe=YES` keeps `devmatch` from loading. One start only: `nextboot -k kernel.test -e devmatch_blocklist=none`.
- After a warm restart the "as at power on" checks refuse a GPU the firmware did not reset.

### 10.2 Clock gating

The golden settings enable clock gating of the whole graphics block, which the reference turns off again on this chip. Without that step an idle GPU holds level 3. `Up::gate_clocks` (`gfx_v6_0_set_clockgating_state`, `si_dma_set_clockgating_state`) is run once, after power management and before programs; left out after a fault (it reads the run list controller).

### 10.3 Power management on running engines

With the engines up, power management runs steps 3 to 5 only (they made the golden settings and loaded the memory engine). Jobs already given are waited for (10 s) before a switch and before shutdown. Programs hold the GPU's turn while a render node exists, so power management has its own turn and watches heat meanwhile. It stops before the engines. Programs are told 300 to 850 MHz (memory 150 to 1370).

## 11. Render node and memory

- The interface is `drmn`'s shared `amdgpu` 3.64 ([radeon](radeon.md) §7), this chip's half in `si/render.rs`; `si::frame` writes a job around a program's commands and checks them; `si::device` describes the GPU.
- Each program has its own address space (15 at a time). A job switches the ring if the last ran another's or a mapping changed. Completion is a word in the program's page (4,096 slots).
- **A ring making no progress for 10 s** takes the GPU off the bus, counts jobs done, and recovers (§14). A program's fault alone stops nothing; the first 32 are logged.
- **Video memory** (`drmn/src/amd/vram.rs`): *near* (the 256 MiB processor window; on the monitor GPU buffers are 64 to 200 MiB) and *far* (256 MiB to the end, the other 5.75 GiB). Tiled textures the processor never touches go far; what the processor needs goes near or to system memory; untold, program-private large buffers (over 1/16 of near) go far.
  - A far buffer cannot be mapped (`Gem::new_hidden`: `EPERM`). `GEM_MMAP` moves it to near, else system memory; a never-touched buffer is refused. While moving, the program's new jobs wait. A program-private buffer counts as used from the start.
  - New far buffers are cleared by a DMA engine (not interruptible); copies to system memory by the DMA engine through 512 driver page slots (16 MiB in 4.4 ms).
  - One run per buffer, at most a quarter of its pool; nothing is evicted; page tables (24 MiB) map about 8 GiB across all programs.
  - A picture over 16 MiB (3840x2160) has no room for copy surfaces and makes no card.
- **Sharing:** on a card (`Chip::DISCRETE`) a buffer goes where Mesa asks. On the monitor GPU shared buffers stay in video memory (`shares_in_place`; another card gets `EOPNOTSUPP`). On the other GPU sharing moves the buffer to cached system memory (copied only if used; refused with `EBUSY` if mapped or with a second handle) for `gop-kms` to show.
- A link `renderD128` to the other node and `AMD_DEBUG=notiling` are needed only to show the non-monitor GPU's frames through `gop-kms` (wlroots uses the display card's render node; no modifiers on this generation).

## 12. Display

### 12.1 Takeover

`si::scanout::adopt` (read-only) takes firmware's picture if one controller alone is on, showing unscaled rows of 32-bit pixels from the corner, surface wholly in video memory. `show` puts another surface, in rows or tiles; `restore` puts everything back with no wait or lock. Rows are shown with firmware's own `GRPH_CONTROL` value (`0x0a10800a`). The engines start under the picture without touching the display block beyond four golden settings. Frames are shown where they are (system-memory buffers in rows are copied); a buffer the display would show wrongly is refused at check.

### 12.2 Heat, the power limit and the display probe

- A thread per running GPU looks every second (`asmc`'s listener only wakes it): hot from **120 °C** until below **90 °C**; a change of the limit re-evaluates, so a limit lifted from a warm GPU (90 °C or more) leaves it held back; a sensor reading all ones is hot. Heat is said before the limit. A failed switch shuts power management down.
- The display probe (`si::display`, read-only) finds controllers on and the first one's blank by timing frames (the pixel clock is in no register): two runs of eight, the shorter, agreeing to 0.5%; an unmeasurable blank is 0, which holds the top memory clock. On the monitor GPU: controller 5, 461 µs (11 µs over the 450 µs that allows memory clock changes).

### 12.3 Monitors, vertical blank and plugging

- `si::outputs` takes connectors from the BIOS; AUX messages use `ProcessAuxChannelTransaction` under `drivers/gpu/common/displayport`. It reads receiver abilities, the link and EDID with up to three extensions (writing only the I2C offset). `dev.drmn.N.si_monitors`, `si_look=1`.
- The monitor is asked before the card is made; the running mode is found by matching the controller's totals; with no single holding link the card is always connected, timed at 60.
- Frames are told by the vertical blank interrupt (only while a program waits); **a flip is complete when the controller says it took it** (its own interrupt, after the blank's). A hung GPU times frames again.
- A plug interrupt wakes a thread that settles 300 ms, asks again and tells programs; pins are also read every second.

### 12.4 Mode setting

`si::modeset` follows `dce_v6_0_crtc_mode_set` and `dce_v6_0_encoder_mode_set`: controller held, blanked, stopped; pixel clock, timing, surface; wires off and monitor asleep; controller on; link trained by the shared library; picture on. Eleven BIOS command tables write; other versions offer only the firmware's mode.

- Offered modes: all the monitor's up to 600 MHz pixel clock and no bigger than firmware's, if power management runs; else only those no more demanding than firmware's. Firmware's stays preferred.
- Display engine clock: 500 MHz if it leaves 15% over the pixel clock, else 600 (set only when needed, with the controller stopped). At 600 every level holds at least 900 mV; power is told before and after. The 918 mV step is told as its share between table rows (887 mV on bus 2), or the controller throttles under load.
- Watermarks and priority as `dce_v6_0_program_watermarks`, per mode set, for highest and lowest clocks; two buffers.
- The colour path is set to pass pixels unchanged (firmware sends YCbCr); frames of another size than the mode are refused; a link that fails is retried four times.
- A program quitting shows the console at once (in a smaller mode its corner) and the plug thread then sets firmware's mode. A panic shows the console in whatever mode runs.
- Plugged: if the link no longer holds, or the monitor or output differs, the mode is set again.

On the Mac: 60, 100, 120 and 144 Hz set first try in 36 to 53 ms, four lanes at top rate, steady.

### 12.5 Sound

A monitor that says it plays has sound over DisplayPort (`amdgpu/src/sound.rs`, shared with Navi 22, and `si/sound.rs`, after `dce_v6_0_afmt_setmode`): with each mode once its link is trained, and beside the firmware's picture once the card is made. It ends before the picture goes, and when the monitor is pulled out. The other endpoints are silenced. The sound driver sees the monitor at the pin.

- **The clock.** The endpoints want 24 MHz as a ratio of the links' reference clock. The reference takes the BIOS's display engine clock, raised to 600 MHz or more. This GPU's links run from another: the BIOS's own pixel clock ratio gives 499.05 MHz, at either display engine clock (`0x47f8fce0`/`0x94ba7e50` for 241.5 MHz, on the machine and by its tables). The driver works it out from that ratio at every start.
- The reference's offset of the sixth endpoint (`0x179d`) is one short of its register header (`0x179e`), which is used here.
- `si_sound=1` logs each output's state; `m` to `n` is as 512 times the sample rate to the link's clock: 1492 to 32768 for 48 kHz at 540 MHz (1491.3 exactly).
- Heard on the machine: beside the firmware's picture, under Sway at 60 and 144 Hz, going on by itself across a mode set that halves the link's rate, and at the console after Sway. Each channel is on its side. Not yet tried: after a plug is pulled, and after a chip reset.

## 13. Triggers

For `hw.drmn.kms=0` and recovery testing (published unless `hw.drmn.debug=0`; a display refusal protects the live picture unless allowed). Nothing runs at attach in this mode.

| sysctl `dev.drmn.N.` | |
|---|---|
| `si_power` | `0` checks only; `1` to `5`: golden, memory engine, set up, enable, first switch |
| `si_allow_display` | allow a run on a GPU showing a picture (default 0) |
| `si_shutdown`, `si_state` | disable power management; state |
| `si_engines` | `0` checks; `1` to `10`: golden, address space, memory engine, translation, interrupts, graphics block, run list controller, graphics ring, compute rings, DMA rings |
| `si_engines_try` | `1` work in a process space, checked by CPU; `2` also a deliberate fault first |
| `si_engines_stop`, `si_engines_state` | everything off; state |
| `si_render` | `1` a render node on engines brought up by `si_engines=10`; `0` takes it away |
| `si_reset` | `1` reset a GPU no program has; `2` and start it again |
| `si_card` | the display alone as a card (`0` restores) |
| `si_monitors`, `si_look` | monitors; look again |

**Checks before the first write:** initialised by firmware; GDDR5; no all-ones; memory engine stopped and run list controller off (as at power on; a warm restart leaves the engine running); link 8 GT/s; interrupt enables off; no display controller on (unless allowed); `memory_engine::check`; no controller running (never stop one we did not start); BIOS and firmware parse and everything prepares. One writing run per power-on; after a refusal another is allowed. Each step is logged and waited on for a second before it is made (the screen terminal draws later); a run logs the survey again, and the level and temperature (`0x1e6` bits 4 to 7, `0x1c5` bits 9 to 17). The driver's stop waits for a run (30 s) and shuts down what it left.

Procedure on a cold boot for a new change: compare the survey, `si_power=0` on both GPUs (bus 2 passes; bus 6 reports controller 5 and refuses with `DisplaysOn`), then one step per power-on on bus 2, then `si_shutdown`, then power off. Do not warm-boot into FreeBSD or macOS after a run, and never `shutdown -r` the Mac (it goes to macOS).

## 14. Reset and recovery

The reference has no ring or soft reset: the whole chip is reset by PCI configuration space (`si_gpu_pci_config_reset`), the BIOS re-initialises it (`asic_init`), everything restarts. `amdgpu::si::reset`:

- Power management is shut down first (`Design::disable_for_reset`); the reset does not reach the SMC, so the reset also holds a controller still running.
- The engines are not stopped first (stopping the run list controller after a fault hangs the card).
- After reset the configuration space is checked and restored before any register read (an unanswered read can reset the Mac).
- **The memory module number is carried over:** the BIOS images say module 0 and have timings only for modules 1 and 2; with module 0 the init table programs module 2's 2,000 MHz timings. The reset reads `BIOS_SCRATCH_4` (2) and patches its image copy.
- ATOM tables' ports (`SET_ATI_PORT`) are reached by the image's own programs (`atom_iio_execute`); an unknown port stops the table; a loop is given up after 20 s with the table, offset and register.
- Reset and `ASIC_Init` take 5 ms, the start 0.4 s. Jobs hung on a never-arriving word or an endless shader were recovered by hand without a power cycle.

**The render node recovers in place:** on a 10 s hang a thread resets, restarts engines and power management while requests wait. Node, files, buffers and address spaces stay: page tables are rewritten from kept copies; job numbers continue; the driver's own copies and clears are redone. What contexts lose follows the reference. Up to 1,024 page table entries of each client are compared with their copies, and the log says how many differ; one that does means that video memory was lost (the reference looks at 64 bytes of its own table).

- **Kept:** a context that had an unfinished job is refused `ECANCELED` from then on, with the reset flag, and guilt if its job was the first unfinished. The others go on, and are told only that there was a reset.
- **Lost:** every earlier context is refused, and told so.

This matters to Mesa. A compositor makes a new renderer after a reset, but the screen behind it keeps helper contexts, one of which uploads shaders. Mesa replaces such a context only if a submission of its was already refused; an idle one that the driver had ended would have its next upload refused, unnoticed, and the new renderer would run shaders that are not there.

A program with video memory mapped can touch it during the reset.

**A picture is turned off before the reset and set again after it** (`Screen::leave`, `Screen::come_back`), as the reference's display suspend and resume.

- Before: the thread that watches the plugs ends, the side channels' turn is kept, a gate keeps everyone off the display's registers and memory (what is to be shown is still recorded), and the text console is held (`Manager::console_hold`). The output, then the controller, are turned off by the BIOS's tables; a controller still on is turned off by its registers. With one on, the reset is refused. The power controller is told that there is no display before it is shut down: it changes the memory's clock in a display's blank, and would wait for one that never comes.
- While it is off, frames are timed instead of told by interrupt, and mode sets wait.
- After: video memory must be at the same address. The plugs' sense is turned on, the BIOS's transmitter table initialises every output's wires, and the generator is started for the display engine at 500 MHz (`modeset::start`, the reference's `dce_v6_0_hw_init`). The console draws again, all of it, and the wanted mode is set by the usual path, which now writes all of the controller's surface state, none of which outlives a reset.
- A program's last frame may show what the reset left of it until the next one.
- If the engines do not start again but the GPU was reset, the picture still comes back, for the console. If the reset itself fails, the screen stays dark and the console is held; `ssh` and the log remain.
- A GPU whose monitor's mode cannot be set is given up as it is, with its picture.

On the Mac, bus 2, both a job that waits for ever and an endless shader are recovered from: programs go on 0.4 s after the GPU is given up (the reset itself takes 5 ms), the guilty context is refused, a new context can use buffers mapped before the hang, and drawing speed on both GPUs is unchanged. A program that draws beside the hung one is told that another's work caused a reset. On bus 6, with the text console shown, programs go on 0.65 s after the GPU is given up and the 2560x1440 mode is set again in 87 ms; the screen is dark for under five seconds.

Under Sway, with jellyfish running, programs go on after 0.51 s and the mode is set in 19 ms. Sway's context had unfinished work, so it makes a new renderer and goes on drawing; the jellyfish ends itself, as Mesa has programs do that do not ask to be told of resets, and a new one runs at 5,853 FPS. An idle context goes on. At 144 Hz it is the same: that mode is set again in 20 ms, power management goes on, and the new jellyfish runs at 5,994 FPS.

Video memory survived every one of these resets: all of a 16 MiB buffer's 262,144 words looked at, and all page table entries, up to 3,020.

A fault is logged with the client whose address space it was in, its contexts and last jobs, and what is mapped at the address and on both sides of it.

## 15. Performance

On the Mac, monitor GPU (`tests/graphics/glrate/glrate.c`, OpenGL 4.1 off screen at 2560x1440, median of three 3 s runs), AbyssBSD with Mesa 26.2.2 against macOS 12.7.6. This is not the FreeBSD comparison the parity rule asks for; that is still to be done.

| Test | macOS | AbyssBSD |
|---|---|---|
| fill, Gpixel/s | 26.82 | 26.89 |
| blend, Gpixel/s (8 B) | 13.18 | 25.14 |
| arithmetic, GFLOP/s | 2,551 | 2,529 |
| samples, Gsample/s | 66.1 | 107.5 |
| scattered reads 64 / 256 MiB, Gfetch/s | 2.19 / 2.16 | 2.19 / 2.16 |
| copy, GB/s | 100.3 | 107.8 |
| geometry, Mtriangle/s | 1,277 | 1,444 |
| draws, Mdraw/s | 1.41 | 2.79 |

Geometric mean 1.23, nothing over 1% behind (the heavy mix, one minute, 22.78 then 21.86 frames/s, drop not looked into). jellyfish 800x600: 6,889 FPS on the one card (llvmpipe 212; the other D700 through `gop-kms` 565). The largest page-table run is **8 MiB** (not the reference's 2 MiB): Mesa sizes small-buffer pools by it; larger runs only hold more of the window. Arithmetic is held at 650 MHz by the 129 W limit.

## 16. Testing

- Host tests replay the machine's FreeBSD register traces in lockstep (`si::replay_tests`, `early_tests`, `engine_tests`): every access must be the next, reads served, writes equal. Exceptions are listed in the tests (muted firmware words, the video BIOS timing table's own accesses, two sensor reads). Controller, engine and reset paths are also run against models (`dpm_tests`, `disable_tests`, `engines_model_tests`, `bring_up_tests`). `drmn`'s half has no model: QEMU has no Tahiti.
- Captures and real ROMs stay outside the repository (`../AbyssBSD-Rust-notes/macpro-capture-2026-11-29/`, `../abyss-swift-vm`), named by `AMDGPU_SI_CAPTURE_DIR`, `AMDGPU_SI_VBIOS_DIR`, `AMDGPU_SI_FIRMWARE_DIR`.
- On the machine: `tests/graphics/amd{render,far,hang}_si.c`, `gl_still.c`, `gl_hang.c`, `glrate/`.

## 17. Not built and open

- If Mesa's shader-upload context itself has unfinished work at a reset, it ends, and the upload after it is lost as described in §14. The reference has the same gap.
- Video decoder (UVD 3.1) and encoder; planning for the video state.
- The thermal interrupts reach the ring but are only counted.
- Running a start that fails, and a warm restart, on the machine.
- Why stopping the run list controller after a fault hangs the card.
- The FreeBSD stock comparison (needs a spare drive).
