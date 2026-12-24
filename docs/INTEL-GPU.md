# Intel UHD Graphics 630: a driver for the Dell OptiPlex 3060

Status: **accepted** by the owner on 2026-12-23 as recommended in §10, to stage U4, and built to U6. **All stages are done** (2026-12-24) but for U2's checks
that need somebody at the Dell (§7): DisplayPort has run on the host only. The general design is
[GRAPHICS.md](GRAPHICS.md); this is what this GPU adds. Machine facts are in
[`tests/corpus/opt3060/`](../tests/corpus/opt3060/README.md).

**In short:** a native `i915` in Rust, in seven stages. The first keeps the firmware's picture and only looks;
the display comes next, then OpenGL and Vulkan with FreeBSD's own Mesa packages. This is a simpler GPU to start
than either Radeon: no firmware files, no video memory of its own, and caches it shares with the processor.
The two hard parts are the display's memory settings (watermarks) and recovering an engine that hangs.

## 1. Why

- The Dell shows only the firmware's framebuffer: one mode, one monitor, no page flips, all drawing by the processor.
- It is the only Intel graphics in the lab. The same generation ("9.5", with 9 close by) is in most Intel
  desktops and laptops sold from 2015 to 2020, which [ADR-0023](adr/0023-hardware-scope-consumer-decade.md) puts in
  scope.
- FreeBSD drives this GPU with `drm-kmod`, so every stage has something to be compared with.

## 2. The machine

| | Measured | Source |
|---|---|---|
| GPU | `8086:3e91` rev 0, Coffee Lake-S GT2, display and graphics generation 9.5; chipset H370 (`8086:a304`, "Cannon Point") | `pciconf` |
| Registers | BAR 0, 16 MiB at `0xd0000000`: registers in the lower half, the global page table in the upper | `pciconf`; the reference for the split |
| Aperture | BAR 2, 256 MiB at `0xc0000000`: a window through the global page table | `pciconf` |
| Memory taken by firmware | 32 MiB at `0xbd800000` ("stolen"), outside the memory map's usable ranges; the global page table is 8 MiB, which maps 4 GiB | configuration registers `0x50` and `0x5c` |
| Interrupt | One MSI message | `pciconf` |
| Firmware's display | 1920x1080 at 60 Hz over **HDMI, port B**: pipe A, plane 1, PLL 1 at 148.5 MHz, display clock 675 MHz, the surface at address 0. The monitor is a Dell ST2421L | U0 and `drm-kmod`, which agree |
| Reset | PCI function-level reset, and the engines' own | `pciconf`; the reference |

**Outputs**, from the firmware's Video BIOS Table (version 212), read on 2026-12-23 from the graphics OpRegion
(8 KiB at `0xb9ff3018`).
The table is Intel's copyright, so the capture stays out of git, as the other GPUs' video BIOSes do
(`freebsd/opregion.bin`, ignored); host tests use the entries below:

| Port | What | DDC pin | AUX channel |
|---|---|---|---|
| B | HDMI only | 1 | none |
| C | DisplayPort, which can also carry HDMI | 2 | C |
| D | DisplayPort, which can also carry HDMI | 3 in the table; pin 4 on this chipset | D |
| A | An internal panel (eDP). The case has none, so this is expected to be a leftover that answers nothing | 3 | A |

The survey lists DisplayPort and HDMI sockets. Port D's hot-plug line is up although nothing answers on it, to us or to
FreeBSD's driver (every AUX request times out). So a hot-plug line is a hint, and only an answer is a monitor. Port A answers nothing
either, as expected.

## 3. Reference and licence

- **The reference is `drm-kmod`'s `i915`**, read directly as the D700's is (GRAPHICS.md §18.1): our mirror
  `~/Projects/OS/forks/drm-kmod.git` at `e90c912900`. CLAUDE.md allows MIT sources. Our files derived from it are
  MIT, with Intel's notice first.
- **Checked on 2026-12-23:** a header search over all 747 files under `drivers/gpu/drm/i915` finds 13 with no MIT
  notice. Six of those say GPL (`.gitignore` and five self-test headers). **None of the 13 is read**; two of them
  touch our path, and we do without: `display/intel_acpi.c` and `intel_freebsd.c`. A file outside `i915` (the DRM core and
  its helpers) is checked on its own before it is opened.
- Intel's public Programmer's Reference Manuals for this generation are the second source, for what registers mean.
- The user interface is `include/uapi/drm/i915_drm.h` (MIT) and what Mesa uses of it.

The reference is 331,566 lines for every generation since 2004, self-tests aside. We write generation 9.5 only, with the
differences between chips as data, so that generation 9 (Skylake) and the other 9.5 chips are later additions and not a rewrite.

## 4. How it differs from the GPUs we have

| | Radeon (§16) | Mali and Linlon (§15, §17) | This one |
|---|---|---|---|
| Firmware files | Many, through a security processor | One, required | **None required.** The reference leaves the GuC and HuC off before generation 12. The display's `DMC` only allows deeper idle states |
| Memory | Carved out | The system's | The system's |
| Caches | Snoops | Does not snoop | **The engines share the processor's last-level cache; the display does not look in it** |
| Who schedules | Rings and firmware | Firmware | The driver: two contexts at a time per engine ("execlists") |
| Page tables | Two hubs | Per address space | One global table for the display and the driver, and a four-level one per context |
| Display and engines | Two blocks, one device | Two devices | Two blocks, one device |

Three consequences:

1. **Buffers to be scanned out are uncached for the GPU and flushed after the processor writes them.** The core has
   the hook (`sync_for_device`), and `Placement::SYSTEM_NONCOHERENT`. The need is per buffer: the others stay cached and coherent.
   Forgetting it gives thin wrong lines on the screen, not a crash, so a test looks for it (§8).
2. **Scan-out is in place, always.** Any buffer is mapped in the global table and flipped to. There is no copy, unlike
   `amd/kms`, so the card implements `CrtcHw`, `PlaneHw`, `EncoderHw` and `ConnectorHw` directly, as `linlondp` does.
3. **The driver is the scheduler**, so hangs, time slices and preemption are ours to handle.

## 5. Structure

| Crate | Contents |
|---|---|
| `drivers/gpu/intel/i915` | The hardware, with no kernel in it, host-tested: registers, Video BIOS Table, clocks and PLLs, watermarks, link sequences, page-table entries, context images, ring commands, workaround lists, the command checker |
| `drivers/gpu/intel/drmn` | The kernel half: attach under `vgapci`, interrupts, the card, engines, the render node |
| `modules/i915kms` | The module, with FreeBSD's name. Its load conditions are those of `amdgpu` |
| `drivers/gpu/common/dp` | **Moved** out of `sky1-dp-tx`: DisplayPort's AUX messages, receiver registers and link training, over a trait for the transmitter. This is the second user that GRAPHICS.md §19.1 waits for. Sky1's own simulator tests guard the move |

- `vgapci` learns Intel's vendor ID: it maps BAR 0 (registers uncached, the page-table half write-combined) and adds `drmn`,
  as it does for AMD. The driver names itself `i915` to userland, because Mesa selects on it.
- `drivers/gpu` stays free of `unsafe`. Flushing buffer pages from the processor's cache is a kernel service; x86 has
  the instruction in `arch/x86_64`, and the DMA layer gets a call for it if it has none.
- Buffer objects, dma-buf, syncobjs, timelines, sync files, events and the atomic core are used as they are. The first two items of
  GRAPHICS.md §19.3 that this driver would otherwise copy a fifth time (publishing the DRM identity, the range allocator) are done
  first.
- It builds for `aarch64` with the rest of the tree as a library; the module is x86 only.

## 6. The parts that need care

**Taking over the display.** The firmware's surface is in stolen memory, mapped by the global table. **The rest of the table is
not empty but garbage:** firmware fills the first 32 MiB (stolen memory, in order), and after that U0 found whatever the memory held at power-on, with
many entries marked valid that point at random addresses. So before the driver uses the table it keeps the entries of the live surface and
points all others at one scratch page, as the reference does. Nothing may be trusted because it is "valid". The console keeps drawing where it does. The
driver hands out no first page of stolen memory (a documented erratum), though firmware's surface starts there.

**Watermarks.** Each plane gets a share of one 892-block buffer and up to eight levels that say how early to refill it. Wrong
values give flicker or a black screen under load. They are a pure function of modes, planes, memory latencies (asked of the
power controller) and the display clock, so they are written as one and tested on the host. Planes shrink before others grow, one
frame apart.

**Links.** HDMI to 300 MHz here, so 4K at 30 Hz; DisplayPort at up to 5.4 Gbit/s on four lanes, so 4K at 60 Hz. The
port's drive levels are tables. A DisplayPort monitor that goes away and comes back (a KVM switch does this) needs its link trained again, so
hot-plug handling belongs to mode setting and not to a later polish.

**Submission.** Each engine (render, copy, video, video enhancement) has a queue in priority order. The driver gives the
engine up to two contexts, and gets an interrupt with a status buffer when one switches. A job's fence is a number the
engine writes in memory, as the Radeon's is, so GRAPHICS.md §5.3's rules for such fences apply. Waiting for other fences happens before a
job enters the queue.

**Hangs.** A heartbeat job at rising priority goes to a busy engine. If it does not finish, the engine alone is reset, the guilty
context is marked and its later jobs fail with `EIO`, and the others go on. If the engine does not come back, the whole GPU is
reset. This is built with submission and tested with deliberate hangs, before Sway runs on it.

**Safety from programs.** Each context has its own page tables, so a program reaches only its own buffers. One known hole is in
the hardware: on generation 9 the copy engine lets an unprivileged program write registers. The reference
checks every copy batch against a list and runs a shadow copy that the program cannot change. We do the same **before** the copy engine is
offered to programs. The render engine's list of registers a program may write is the reference's.

**Workarounds.** The errata for this chip are data in three lists (chip, engine, context), applied after every reset and read
back. A list that does not read back is logged at attach.

**Sleep states.** The render engines' deep idle state (RC6) and clock scaling save power and give the top clock. They come last (U6), but until
clock scaling is on the GPU stays at whatever clock firmware left, so no speed is compared before then.

## 7. Stages

Each stage leaves the machine better than before, is committed when green, and can be the last one.

| Stage | Work | Exit | Size |
|---|---|---|---|
| **U0. Look** | Attach and map; parse the Video BIOS Table; read-only dump of the display, page table and engine state; capture it for the corpus | **Done 2026-12-23.** Host: the table parses to §2's ports. Dell: the mode, clocks, PLL and buffer blocks read as `drm-kmod` reads them; the picture is untouched (by its registers; nobody looked at the screen); five unloads and loads | S |
| **U1. Take over** | Global page table, the card on firmware's mode, flips in place, cursor, vertical-blank interrupt, console handover and back | Sway (software drawing) with page flips; unloading or a panic brings the console back. **Done 2026-12-23** (below) | M |
| **U2. Modes** | The shared DisplayPort library; EDID; display clock, power wells, PLLs, HDMI and DisplayPort links; watermarks; hot-plug; two monitors | Every mode the monitor lists comes up; unplug and replug; `modetest` answers as on FreeBSD | L |
| **U3. Engines** | Contexts, address spaces, submission, fences, resets, workarounds; render and copy engines, driver-internal jobs only | A copy and a fill checked byte by byte on both engines; 1,000 deliberate hangs recovered. **Done 2026-12-23** (below) | L |
| **U4. OpenGL** | The render node and the requests `iris` makes; the copy engine's checker; igt's submission subset | **GRAPHICS.md §14's acceptance capture**: Sway and jellyfish on `iris`, stock packages. **Done 2026-12-24** (below) | L |
| **U5. Vulkan and video** | What `anv` needs beyond it; the video engines for `libva` | Sway on Vulkan over `anv`; one H.264 clip decoded as on FreeBSD. **Done 2026-12-24** (below) | M |
| **U6. Speed and power** | Clock scaling, RC6; the comparison with `drm-kmod` (GRAPHICS.md §12) | Within ADR-0014's 2%. **Done 2026-12-24** (below) | M |

**U1, as it is.** The card replaces firmware's (`gop-kms`) and shows the mode firmware set, with one plane and the
cursor. The scratch page is the page of stolen memory after firmware's picture. A mapping lives as long as a plane holds its
buffer, and a replaced buffer goes two frames later. Checked on the Dell with `tests/graphics/kmscheck.c`, which compares the pipe's checksum
(`dev.drmn.0.checksum`): 600 flips at 60.00 Hz, the longest 16.68 ms; 100 fresh buffers of noise, each reaching the display whole; the cursor
against the same cursor drawn into the picture, at six places; no underrun. The desktop and stock Sway (pixman) flip on it;
five unloads and loads, one unload under a running client; a panic under Sway restarted the machine by itself. That the console is
back on the *screen* after a panic is known from the host tests only: no checksum can be read then.

What it turned up in the shared code, for every display driver:

- A program that died left its cursor in the committed state, and the next program's first flip put it on the screen again. A closing file's cursors and overlays
  now go with the next commit (`Kms::release_file`).
- Every commit wrote all shown buffers back from the processor's caches, a cursor move the whole screen: 2.9 ms. Now only those the
  request names, with `CLFLUSHOPT`: 6 µs for a move, 0.5 ms for a 1920x1080 flip.
- The older cursor calls waited for a frame each. A plane that says so (`PlaneHw::immediate`) now changes at once, as in FreeBSD.
- The dirty-framebuffer call did not write the caches back.

**U2, as far as it is.** Three pipes, each into any HDMI port, in every mode the monitor lists up to 300 MHz (on a port that could
also be DisplayPort, what the dual-mode adaptor says it takes, or 165 MHz). The colour range and the packets follow `drm-kmod`: a television's
modes, 640x480 aside, are sent in the limited range and say so. So the first client's mode set is a real one, even at firmware's mode.
Checked on the Dell with `tests/graphics/modescheck.c`: all 20 progressive modes of its DELL ST2421L, each at its own rate, slept
and woken with the same checksum, no underrun; set in 16 to 38 ms. After a client that is killed in another mode, a worker thread sets the
console's; a panic in 1280x720 saved its log and restarted the machine. The mode list has what `drm-kmod` lists for the same monitor (rates at
1000/1001 included), but for the interlaced modes, which the display core refuses. The connectors are the same five, in the same order.
A monitor that comes or goes is announced as in FreeBSD.

**DisplayPort has run on the host only:** nobody has plugged such a monitor into the Dell yet, and dual-mode adaptors are in the same state. What is the
same for every transmitter (a sink's own data, messages on the side channel, the choice of a link, training) is in
`drivers/gpu/common/displayport`; the Orange Pi's driver uses its first and third part, and keeps its own messages and training until the
board is free to test others. One link, one monitor: no daisy chains. 8 bits a colour. A link that a monitor lost is trained anew within a second.

The display core can now ask an encoder whether it can send a mode (`EncoderHw::check`), so a mode that a connector cannot carry is refused
before anything is switched off.

**Several pipes** share the display buffer by width, as in `drm-kmod`: a pipe's part moves only when what it moves to is free, one frame at a time.
The console has one pipe; a client that takes that pipe's port for another makes it give way. The display clock is the slowest that
the modes allow (337.5 MHz on the Dell for all of HDMI; firmware ran it at 675), and changes while every pipe is off. On the Dell a second pipe into an empty HDMI port
went on and off 40 times beside the first, which missed no frame, had no underrun and kept its checksum.

**Hot-plug** comes by interrupt, for the 300 series of chipsets. A port's first word stops all of them until the worker has looked, so a line that
chatters cannot take the machine; the lines are still looked at every ten seconds, and each second while a monitor is waited for.
On the Dell the HDMI cable was pulled for ten seconds under the desktop with a tone playing (2026-12-24): the pipe and
its sound went off within half a second and came back on within a second of the cable, picture and tone both, with no
underrun or fault. A pull shorter than that was not tried.

Left in U2, for somebody at the Dell: a DisplayPort monitor, a second real one and an adaptor.

HDMI and DisplayPort sound goes through `hdaa` (the GPU's codec is `8086:280b`). `i915::sound` tells the codec what the
monitor takes, made from its identification (`edid::eld`), and gives the sound its clock, each time a pipe comes on
and over firmware's own link at attach; it ends before the pipe goes off. The data go through the hardware's buffer,
where `hdaa` reads them; the present `i915` of Linux and OpenBSD no longer fills it. `dev.drmn.N.sound` shows the
registers. On the OptiPlex 3060 (2026-12-24) sound goes out over HDMI at 1080p and 720p and comes back after the screen
was off, by the registers. With `debug.bootverbose=1`, `pcm` logs at each start what the codec has: the pin is
unmuted and powered, its packets go out and it holds the monitor's data. The tone was heard at the
ST2421L's audio output. Stock's was not
listened to with the headphones in the right jack. DisplayPort sound is written and not tried: the Dell has had no DisplayPort monitor yet.

**U3, as it is.** All four engines take jobs, so far the driver's own. The pure half is in `i915`: `engine` (start, submit, reset), `context`
(the image), `commands` (a job in the ring), `space` (page tables), `workarounds`, and `queue`, which decides what an engine runs and is tested
against a simulated engine with 200,000 random steps. The kernel half is `drmn/src/engines`.

- The interrupt handler gives the engine its next contexts by itself. A thread ends turns (1 ms, while contexts of equal priority wait),
  sends the pulse, and frees contexts that were left behind.
- The limits are `drm-kmod`'s: 640 ms for an engine to leave a context, a pulse after 2.5 s with one job, 20 s for one job at all.
- After a hang the job at fault ends with `EIO` and its context goes on from the default image; three hangs in two minutes shut it out.
  Other contexts lose nothing. If four resets of an engine bring no job to its end, all engines are reset; if that does not help, there is
  no more drawing, every job ends with `EIO`, and the display goes on.
- What nobody mapped reads as zero, and writes there are lost.
- The engines sleep when idle (U6).
- A context that is not to outlive its program is cut off as soon as it closes: the engine has 10 ms to leave it, then it is reset.
- `dev.drmn.0.drop_jobs=1` ends all jobs that do not end by themselves in 200 ms, for tests that leave endless ones.

`dev.drmn.0.engines` tells what they did, and `dev.drmn.0.check_engines=N` checks them with N hangs. On the Dell: copies and fills compared
word by word on all four engines, from the ring and from a program's batch, and whole pages on the copy engine; a job beside an endless one waits
1.0 to 1.3 ms; 1,000 hangs in 33 s (with shortened limits), a fifth of them bad commands, a third with nobody waiting, 40 of them made to reset everything.
Every hang was found, told to the job at fault alone, and its context went on. Beside 600 more hangs `kmscheck` drew at 60 Hz with no underrun, the longest flip 23 ms instead of 16.4. The
module goes while hangs are under way, and comes back.

**U4, as it is.** Stock `iris` (Mesa 26.2.2) draws on the render node: Sway and glmark2 run, windowed and full screen, with tiled and
compressed buffers on the display (`tilecheck` finds the same checksum for all four layouts). The acceptance
capture is `tests/graphics/accept-x86_64-intel-iris-sway.png`.

- **igt** (`tests/graphics/igt/intel.sh`, 673 subtests, 10 s each; `reopen.c` stands in for what FreeBSD and we do not have). On `drm-kmod`: 287 pass, 221 are skipped,
  65 fail, 100 run out of time. Ours (2026-12-24, all of them): 328 pass, 177 are skipped, 58 fail, 110 run out of time; 602 have the same result.
  What the runs found and is fixed: priority goes along a whole chain of waiting jobs; a checked batch does not wait for a job that waits
  for it; buffers marked as not needed are refused; the request for a display controller's pipe; errors of queries and mappings; and the
  engine's queue walked every place it ever had with interrupts off, so a program with tens of thousands of contexts slowed down
  all jobs after it, and probably the network card's interrupt with them (its once-a-second check found frames waiting; not seen since).
  Known to differ:
  - `drm-kmod` passes, we do not: `gem_busy/semaphore` and `gem_exec_fence/{submit,submit3,submit67}` are skipped (we use no semaphores and
    no submit fences, and say so); `gem_ctx_persistence/hostile` passes in about 12 s, over the limit of 10.
  - User memory is refused. `gem_mmap_offset/{clear,ptrace,bad-extensions}` and `gem_exec_schedule/semaphore-noskip` ask for what
    igt's port or `reopen.c` does not have.
  - Not looked into: tests that `drm-kmod` skips or fails and that run out of time here, `gem_evict_alignment/minor-{interruptible,hang}` (which use up the
    memory), `gem_mmap_offset/{close-race,open-flood}`, `gem_exec_schedule/{smoketest,smoketest-all,preemptive-hang}`,
    `gem_wait/wait` and `gem_exec_fence/syncobj-channel`.
- `glmark2-drm` says "Failed to restore original CRTC: -2" as it ends, which it does not on `drm-kmod`: a display controller tells the number of
  its last framebuffer after the program that made it has gone. The console comes back by itself.

- Refused, because Mesa does without: user memory as a buffer, mappings through the aperture, secure batches, protected content, performance streams.
- The copy engine lets a batch write any register, so its batches are read first (`i915::checker`) and what runs is a copy that the engines can
  not write. The reference takes the length of an unknown command from its lowest byte; here such a command is refused, as is a length
  other than the only right one. A checked job costs 3.6 microseconds.
- When memory runs out, buffers a program marked as not needed are not taken back (`madvise`); `drm-kmod` does that.
- The engines' clock follows their load (`i915::speed`, part of U6): 350 MHz idle, 1,100 MHz busy.
- On the Dell, full screen at 1920x1080, frames a second, `drm-kmod` on the same day in brackets (2026-12-24, means of two runs): build 1,384 (1,129),
  texture 1,339 (1,136), phong 1,050 (1,055), terrain 78 (78), refract 131 (132), desktop 324 (344), jellyfish 318 (327); score 659 (599).

**U5, as it is.** Stock `anv` runs `vkmark` without a display on the Dell within 2% of `drm-kmod` in every scene, some faster: cube 11,806 (11,868),
desktop 1,966 (1,916), effect2d blur 1,691 (1,716); score 7,065 (7,026). A job of a ring used to wait for the one before it
in the same ring, which cost 16%. The i965 driver for VA-API decodes 10 s of H.264 at 1920x1080: all 300 frames equal the processor's own.
Sway draws with Vulkan (`tests/graphics/accept-x86_64-intel-anv-sway.png`).

**U6, as it is.** Idle engines go to sleep after 2 ms (`i915::rest`): over 10 s without work the hardware counted 10.0 s asleep. Generation 9 can spoil
its saved state, so sleep is entered by hand when nothing is left to do, and the state is checked at waking. 
Against `drm-kmod` with sleep on, the geometric mean of the frame times is 0.962 for glmark2 and 0.995 for vkmark, so the 2% are met.
The scenes furthest behind are glmark2's desktop (1.06) and jellyfish (1.03).

**Other machines.** On 2026-12-24 this branch together with `main` ran on the Orange Pi 6 Plus: every device attached as before, each group of cores
reached the clocks asked for, and the Mali GPU ran jobs, faults, 40 power cycles and Sway at the old speed (jellyfish 5,130 to 5,440 frames a second). The merged
branch (4e0b76ff) ran on the X870E the same day: its log differs from `main`'s only by the new `acpi_wmi`, all 24 CPUs have `hwpstate_amd`, the Radeon draws at the old
speed (7,802 frames a second, 7,762 after a forced chip reset), and the network card came back from three detaches.

## 8. Testing

- **Host tests first.** QEMU has no such GPU. The hardware crate runs against a register model, the Dell's captures, and
  values computed by hand from the manuals: PLL dividers for every standard mode, watermarks for one to three monitors, context
  images, page-table entries, the command checker (fuzzed, since programs feed it).
- **On the Dell**, through the stick, one boot per try as with the other drivers. A dark screen is not a
  lost machine: `ssh` still works, and a plain restart returns to FreeBSD. Its internal disk is never written from AbyssBSD.
- **Flushes:** the driver reads back the display's own checksum of each frame (it has one per pipe) and compares it for the same picture
  drawn through cached and uncached mappings. The same checksum lets igt's display tests run with nobody looking.
- **The baseline** (2026-12-23): `drm-612-kmod` 6.12.110, Mesa 26.2.2, Sway 1.12 and igt 1.26 are on the Dell's own FreeBSD, loaded by hand
  and not at boot. Its verbose log of taking the display over is `freebsd/drm-kmod/dmesg-load.txt`. igt's `intel_reg` does not work there (it wants a
  debug file system), so register values come from our `dev.drmn.0.registers` (`abyssbsd/i915-registers.txt`).
- **Against FreeBSD:** `modetest`, igt and the benchmarks on `drm-kmod` on the same machine.
- **Detach under load**, as GRAPHICS.md §11 asks.

## 9. Not planned

Panel features (self refresh, backlight), frame-buffer compression, DisplayPort daisy chains, copy protection, virtual GPUs,
translation by the IOMMU (we have no VT-d driver), the GuC and HuC, graphics
older than generation 9 or newer than 9.5, and Xorg's old `intel` driver (Xorg's `modesetting` driver works through U4).
Fence registers and mappings through the aperture are left out too: Mesa does not need them for this generation as its source shows and U4 confirmed.

## 10. Decisions (owner, 2026-12-23: all as recommended)

| # | Question | Recommendation, accepted |
|---|---|---|
| 1 | **Order: modes before acceleration?** The other way gives a fast desktop sooner, at firmware's one mode | **Modes first (as in §7).** Without U2 a monitor that is switched away can come back dark, and that would spoil every later test |
| 2 | **How far?** U0 to U2 give a proper display; U4 the accelerated desktop; U5 and U6 the rest | **Commit to U4**, and decide on U5 and U6 then |
| 3 | **May `drm-612-kmod`, Mesa, Sway and igt be installed on the Dell's own FreeBSD?** They write its internal disk, from FreeBSD | **Yes.** Without it there is no baseline, and register values from a working driver are the best help with a dark screen |
| 4 | **Is this the next work, against the rest of Release 2?** AMD's Vulkan capture and parity (G6) are still open on the X870E | The owner's call. U0 is small and read-only, so it can go ahead either way |
