# Release 2 backlog

- Status: **Rulings recorded** (2026-12-18): Q1 to Q30 all answered ([§1](#1-decisions)); the order and sizes are still proposals. Rulings go in
  [§1](#1-decisions-the-owner-has-to-make) first, then in [RELEASE2.md](RELEASE2.md) and the ADRs.
- Built from three harvests made on the day v2 became the go-forward tree:
  1. **Kernel ancestor** (AbyssBSD-Rust): `docs/` of v2 (RELEASE2, ROADMAP, ZFS-Z2..Z5, MODULES, AUDIO, GRAPHICS,
     INSTALLER, MACPRO, SWAP, PHASE11, compat-deviations, BASELINE-15.2, ...), the project memory notes
     (handoffs, open items), and the branches not merged to `main`.
  2. **Desktop successor** (Otorongo, `desktop/otorongo/docs/`): HANDOFF, ROADMAP, PHASE1..7, API-COVERAGE, PORTS,
     the `phase4-s7-*` notes.
  3. **Desktop ancestor** (ADE, the archived `../AbyssBSD` monorepo): `desktop/docs/BACKLOG.md`, PHASE17/19/20/21,
     INSTALLER-STRATEGY, PROPOSAL-LIVE-SSH, `docs/UPSTREAMING.md`, `MIGRATION.md`, `ports/`, `firmware/`, `kmod/`.
     ADE is deprecated ([ADR-0041](adr/0041-otorongo-is-the-desktop.md)), so only what outlives it was carried; the
     rest is in [§13](#13-not-carried-from-ade).
- Scope reminders: Release 2 is as [RELEASE2.md](RELEASE2.md) says, **as amended by ADR-0041** (Otorongo is the
  desktop, the installer is built in v2, Scoria is deferred, ADE is gone). RELEASE2 §3, §5 and §13, INSTALLER.md,
  DESKTOP.md and ROADMAP M-D still describe the old plan (item H1).
- Sizes: **S** a day or less, **M** a few days, **L** a week or more. They are guesses from the source notes.
- "Board" means the Orange Pi 6 Plus, which is **lent to VectraOS: ask before running anything on it**. Items that
  need a machine the owner has to hand over are marked **hw**.
- Sources: `R2` = RELEASE2.md, `mem:` = project memory note, `OT` = `desktop/otorongo/docs/`, `ADE` = old
  monorepo `desktop/docs/`, `CD` = compat-deviations.md. Line numbers come from the harvest and may be a few lines off.
- **Facts that shape the order:**
  - Otorongo has **never run on the AbyssBSD kernel**. It is built and tested on Linux and in the FreeBSD 15.x
    `otorongo-ci` jail only. Swift 6 on our syscall surface is the largest unknown on the desktop side.
  - There is **no swift6 package for FreeBSD aarch64**. Either Otorongo is amd64 only in Release 2, or someone builds
    the toolchain.
  - The installer (not started in v2) hangs on three open rulings: login screen, installer toolkit, and the aarch64
    question.
  - ZFS is nearly closed; of the networking set, FUSE is left; pkgbase and RV64 have
    not started.

## 1. Decisions

Grouped by what each one unblocks. Where a harvest recommended an answer it is given in *italics*; none is taken.

### 1.1 Ruled by the owner (2026-12-18)

| # | Question | Ruling | Consequence for the backlog |
|---|---|---|---|
| Q1 | Login screen | **Otorongo's own** (`loginwindow` and greeter). `ly` is out | D7 is the one login; G12 (Sway profile) needs a login that is not `ly`: Sway's session is chosen from Otorongo's greeter, or it starts from a console |
| Q2 | Installer toolkit | **Otorongo's AppKit** | I1 depends on D1, D3 and D6 on the live medium. A text fallback is not ruled; I9's console report stays (it runs when nothing can draw) |
| Q3 | Architectures | **amd64 and arm64** both | D2 becomes required, not optional. The harvest found **no record that the Swift tree was ever built or tested on aarch64** (no swift6 aarch64 package exists). Treat as not done: build swift6 for aarch64, then run the tree in an aarch64 VM, then amd64 and aarch64 guests of our own kernel (D4). The installer exit stays "both architectures" |
| Q4 | Swift runtime | **A runtime that does not depend on `lang/swift6`** (the 85 MB runtime with shared-library kits) | D8a is the build item: package the runtime and the kits for both architectures; Otorongo's ports drop the `lang/swift6` run dependency; the toolchain stays a build-time dependency only |
| Q5 | Desktop choices | **Otorongo, Sway, or none** | RELEASE2 §3 and the installer offer these three (H1) |
| Q6 | Desktop exit evidence | **Metal on both the X870E and the Orange Pi 6 Plus** | D5 runs on both machines; the board is lent out, so it needs Q23 |
| Q7 | RV64 | **May move to Release 2.x** | R1 to R4 leave Release 2 (kept here as the 2.x list); R2 §6 and the order in §14 change accordingly. Not yet a firm cut: it stays if the board and QEMU work come early |
| Q8 | M-G.5 exit | **Ship patched packages** (libdrm, and Mesa where needed) | G5's exit is judged with our patched ports; add the patched Mesa and libdrm ports to P9's upstreaming list |

New work from these rulings: **D2a** (swift6 for aarch64: toolchain build from ports or source, a package, and CI for it), **D8a** (runtime
package for both architectures), **G16** (patched Mesa and libdrm ports: carry, test and document each patch).

### 1.2 Ruled by the owner: scope (2026-12-18)

| # | Ruling | Consequence |
|---|---|---|
| Q9 | Spotlight, Fast User Switching, printing, PDF: **all after 1.0** | Stay in §6.6 |
| Q10 | Wi-Fi, Bluetooth, printing, camera, S3 suspend: **none in Release 2** | The Network pane has no join flow; Sleep is absent from the desktop; ADE's S3 findings stay as notes |
| Q11 | Energy Saver: **omit the pane** | Drop ADE P14.8 from the carry list; return when idle states and a battery driver exist |
| Q12 | **Disk Utility, System Profiler, Console, Network Utility, Key Caps, Stickies, Grab, and Accessibility (Universal Access pane)** ship with Otorongo 1.0 | New items D42 to D44 |
| Q13 | Qt window-to-process mapping: **later** | Qt apps have no menu bar in R2 (document it); stays in §6.6 |
| Q14 | Media engines (Iris, CIX VPU, FastRPC and QNN): **all after Release 2** | No V4L2 codec layer; the ffmpeg V4L2 and Mesa freedreno ports are not carried; M1's media items move out |
| Q15 | Windows games (Wine and the NT personality): **Release 3 or beyond** | No Wine or games work in Release 2. D25's Wayland protocols stay in on their own merits (tearing control, shortcuts inhibit, icons, security context) |
| Q16 | **Confine ordinary foreign apps in jails: yes, in Release 2** | New item D45; reopens part of ADE's jail design (launcher, per-app grants), without the agent product |
| Q17 | Installer software groups: **mechanism now, apps later**; keep the 1.5 GB target and 3.0 GB hard limit | I13 is the mechanism only (groups as data, offline, complete defaults) |

### 1.3 Ruled by the owner: release engineering and machines (2026-12-18)

| # | Ruling | Consequence |
|---|---|---|
| Q18 | Package signing: **the owner holds the offline key; GitHub Releases hosts the repository** | P5 is unblocked: `signing_command` with an offline RSA key; the owner chooses the key backup |
| Q19 | Firmware: **plain-file package with licence files; the Radxa Iris firmware is left out** | I12 as written; loader-loaded blobs, no FreeBSD module Makefiles |
| Q20 | Real installs: **the X870E second NVMe (by serial) only.** The Dell is **not** approved | I15 narrows to the X870E; M3's real install waits for a later go |
| Q21 | Mac Pro: **parked until after the desktop and installer** | M2 and G10 move behind §14 steps 2 and 3 |
| Q22 | Z690-A as the build server: **accepted, in scheduled windows** | M6, G6 and A2 run in agreed windows; CI pauses then |
| Q23 | Orange Pi: **ask per session** | Every board item (G3, G5, A1, M4, D5) asks first |
| Q24 | Private stock-FreeBSD findings: **the owner reports them**; drafts stay in `~/.cache/b2/private` | Nothing for the backlog |
| Q25 | Radxa Dragon Q8B: **best effort; the upstream series is not submitted now**; check the archive for Q8B work that exists only on the Mac | New item M8 |
| Q26 | ZFS gate at 1.017 against 1.02: **accepted; the phase-end run decides** | Z1 stays a diagnostic, not a blocker |
| Q27 | Pushing, tags, deleting forks and rehearsal copies, archiving: **the owner does it later**. I commit only | Never push |
| Q28 | ADR-0040: **mark superseded** by ADR-0041 and MIGRATION-V2 | New item H10 |
| Q29 | Per-application volume: **yes, via per-channel volume on the sound engine** | A8 is in scope; the Sound pane keeps the Jaguar layout (one output volume) |
| Q30 | ADE's 17 Rust-port bugs against Otorongo's imported modules: **yes, as a small audit** | D40 is in scope |

New items from these rulings:

| # | Item | Size |
|---|---|---|
| D42 | Otorongo apps: Disk Utility (uses the installer's disk model and ZFS), System Profiler (shows the probe reports, I9). **System Profiler started 2026-12-20:** About This Computer's More Info… opens it (Applications/Utilities, `com.otorongo.systemprofiler`); two tabs read live (System Profile: hardware, software, network; Devices and Volumes: device tree, PCI, disks, volumes); composed, no reference (`desktop/otorongo/refcheck/systemprofiler-composed.md`). Left: its other tabs, the I9 report as a source, an icon, Disk Utility | M each |
| D43 | Otorongo apps: Console, Network Utility (a tab of the Network pane), Key Caps, Stickies, Grab; an archive opener in the file manager over `bsdtar` | S each |
| D44 | Accessibility: a Universal Access pane, a keyboard-only audit, reduced motion; ADE's contrast-refusal rule for themes. A screen reader is not ruled in | L |
| D45 | Jail confinement of foreign apps: a launcher that runs a `pkg`-installed app in a jail, per-app grants, the portal and bridge reachable from inside. Design from ADE PRODUCT §5.4 without the agent product; needs an ADR | L |
| M8 | Check the archive for Q8B branches that exist only on the Mac (`q8b-upstream`, `radxa-dragon-q8b-dt`, uncommitted `linux/delay.h` and `iopoll.h`); back them up now | S |
| H10 | Mark ADR-0040 and ONE-REPOSITORY §1 superseded | S |

### 1.4 Ruled by the owner: driver teardown, cache types, model checking (2026-12-23)

From a review of the driver model against a sibling design (documents only). The document corrections it
found are made (the witness's builds, the gate's ordering argument in DRIVER-MODEL.md §9.2, GRAPHICS.md
§4.2 and §5.3, Sv39 on RV64 in ADR-0017).

| # | Ruling | Consequence |
|---|---|---|
| Q31 | A device that will not confirm it stopped: **its memory is stranded until reboot**, counted and logged | X17. What `panthor` and the IOMMU already do becomes the rule for every driver |
| Q32 | A cache type per page frame: **yes, if it costs no more than 2%** on the graphics benchmarks | X18, measured against the present scheme before it is committed |
| Q33 | The in-house model checker the roadmap names: **build it** | X19; X17, X20 and the gate are its first models |

New items from these rulings:

| # | Item | Size |
|---|---|---|
| X17 | **Freeing DMA memory needs proof that the device stopped: built 2026-12-23** (DRIVER-MODEL.md §8.4, §10.2), with proofs for PCI, virtio and IOMMU-translated memory, and `nvme` as the first driver relieved of its own. The same day: `panthor`, `hdac`'s streams and `virtio-gpu`'s late answers follow the shared rule in place of their own; graphics buffers whose IOMMU unmapping is not confirmed are kept (`vm::dma::Lent`); no hook for SoC blocks, with the reasons (DRIVER-MODEL.md §8.4). A review found `panthor` calling the GPU stopped while a job could still write, buffers freed though a failed mapping may have left them mapped, and `virtio-gpu` freeing the console's framebuffer at detach: fixed. Passed on the Orange Pi the same day: 37 forced firmware hangs, about 175 power cycles, 12 clients, Sway with glmark2 at 5,180 to 5,252 frames per second, `panthor` detached asleep, under a client and right after a hang, `hdac` detached while playing. Not run there: detaching `linlondp`, and any device that really does not stop. **The four gaps left were closed the same day**, tested on the host and in QEMU: a stream buffer goes back only by `unmap`, and a driver's `stop` asks first whether the device has stopped (`StopCx::has_stopped`; `ahci`, `nvme`, `virtio-blk`, `virtio-net`, `rge`, `xhci`); `drmn` lets a Radeon master the bus only once its translation hubs are set up, and `vgapci` no longer does; a kept child's grants are not logged as its bus's bug; a PCI function that does not answer has stopped if the port above says that its slot is empty or its link down. On the Orange Pi that evening: `xhci` with a keyboard and a mouse, `rge` idle and receiving, and `panthor` detached and attached again three times each, and 200 MB each way intact after it. 12 boots passed; in the 13th round the board went silent after stock FreeBSD's restart. After the power cycle the loader found `/boot/nextboot.conf` still switched on, which it switches off before it starts a kernel, so ours had not started: most likely the board's known jam on a restart from FreeBSD, though no serial line shows it. In one of the 12, `smmu1` gave `Failed to sync` twice and `komeda1` did not attach: found and fixed 2026-12-24 (GRAPHICS.md §15.6, item 12). The Mac Pro ran it on 2026-12-24: `bge` detached and attached again three times on each port, 1 GB each way intact after it. Its firmware leaves bus mastering on for both GPUs, which the driver had taken to be off: since that day `drmn` turns it off when it attaches to an AMD GPU, seen on both. The X870E ran the same kernel that day: its firmware too leaves bus mastering on for the Radeon; `drmn` turned it off, set up both translation hubs and turned it on again; `glmark2` ran, a forced chip reset under it finished and drawing was as fast after it (7,828 frames per second against 7,755), and `rge` was attached again three times. The program that was drawing ended with signal 6, its context being lost; the desktop went on. Resetting with bus mastering off works on the Dell and the X870E (2026-12-23: `re` and `rge` attached again three times each, `ahci`, `hdac` and `xhci` at boot); `bge` on the Mac Pro and `igc` on the build server 2026-12-24, three times each, 1 GB each way intact; no hardware run is left | S-M |
| X18 | **The cache type belongs to the page frame: built and measured 2026-12-23** (GRAPHICS.md §4.2), as FreeBSD's `pmap_page_set_memattr` keeps it. Write-combined buffers are made of frames from a pool of blocks whose direct map entries are write-combined too, so no write-back alias remains. On the X870E glmark2 runs at 0.999 of the speed before (Q32: at most 2% slower). **Passed on the Orange Pi 2026-12-23**: the two `mm::combining` tests on its 12 cores (the live split of the direct map with all of them using it), then `panthor` under load: jobs and contained faults, 12 clients at once, Sway with glmark2 at 5,226 frames/s (5,155 in November). Not explained: compute submission 5 to 10% slower on one of two X870E boots | S |
| X19 | **Model checker** for lock-free code: **built 2026-12-23** (`tools/modelcheck`, BUILD-AND-TEST.md), with `bus::gate` as its first model. Load buffering is not explored. X17's rule turned out to be one state under one lock, which plain tests cover. X20's completer is its second model | S |
| X20 | **One fence completer: done 2026-12-23** (`drm::fence`, GRAPHICS.md §5.3): the right to finish a fence is a value, used up by finishing, and dropping it fails the fence. `virtio-gpu` and `sw_sync` use it, `virtio-gpu`'s fences have a deadline (they had none), sync files report failures, and `tools/modelcheck` has its model. The Radeon's and `panthor`'s fences stay numbers in memory. `panthor`'s half was done the same day: firmware that dies or stops answering gets the GPU reset, then its jobs fail (GRAPHICS.md §17 step 7), run on the Orange Pi | S |
| X21 | **Register access depends on power: built and in use 2026-12-23** (`bus::powered`, DRIVER-MODEL.md §8.5): a driver that lets its device sleep reaches registers only through a hold on its power; a change that failed part-way has a name; the order of the supplies is data in the platform description. `panthor` is the first to use it: its GPU is off after 50 ms without a job and back in 1.3 ms, run on the Orange Pi (GRAPHICS.md §17 step 6). Open: the power saved, which the board's temperatures do not show; it needs a meter | S-M |
| X22 | **The ISA seam and the `kernel` crate as real boundaries**, before Phase 12 adds a third architecture. Today the seam is link-time hooks and two crates that mirror each other's names, declared nowhere, and `kernel/` (about 95,000 lines) holds services, processes and exec among them, any of which may name an architecture. In order: (1) list what `kernel/` uses of the `arch` crates by concern (page tables, traps, interrupts, timers, CPU start, user state); (2) declare each group as a small contract both crates are compiled against, in place of ARCHITECTURE.md §3's single `Arch` trait; (3) move the process and thread lifecycle to a crate tested on the host, the process an enum (`Embryo`, `Running`, `Zombie`; ENGINEERING.md); (4) FreeBSD's formats (`kinfo_proc`, sysctl encodings) stay at the edge as functions over that state. **Step 1 done 2026-12-24: [ISA-SEAM.md](ISA-SEAM.md)**, which proposes to start step 2 with the page tables. **The first contract of step 2, `hal::mmu::Paging`, done the same day** (ISA-SEAM.md §7): 48 `target_arch` conditions fewer. **The second, `hal::frame::UserFrame` (the trap frame), done the same day** (§8): 28 fewer, and two single-step defects found and fixed. **The third, `UserTrap` (traps from user mode), done the same day** (§9): 8 fewer, and the signals, codes and addresses that differed from FreeBSD fixed. **The fourth, `UserMemory` and `FpUnit` (user memory and floating point), done 2026-12-25** (§10): 15 fewer, and arm64's tagged addresses, which did not work, do. **The fifth, `Clock` and `Controller` (timers and interrupt controllers), done the same day** (§11): 62 fewer, and amd64's clock no longer runs backwards between CPUs. **The sixth and last, `Starter` (CPU start), done the same day** (§12): 11 fewer, and amd64 no longer resets a running CPU that the firmware lists twice. Left: steps 3 and 4. Steps 1 and 2 are the preparation; each later step only if the one before paid for itself | L, in steps |

## 2. Housekeeping first (documents and branches)

These cost little and stop the next planner being misled.

**Done 2026-12-18 (all ten).** H1: RELEASE2.md, ADR index, DESKTOP.md, INSTALLER.md, ROADMAP M-D and
ONE-REPOSITORY carry the ADR-0041 changes (INSTALLER.md's login and Scoria sections are marked
superseded, not rewritten: the installer's design restarts under I1 and I2). H2: four rows. H3: the
sound-hardware commit is in `main`; the `gctl-mbr` and region-handler documentation commits were written
against a ROADMAP that has since been restructured, and their other files already carry the content, so they
were dropped. H4: `cargo xtask loc` is in `main` and places the v2 layout (it now counts Swift; a count of
the whole tree runs clean). H5: 14 branches deleted (all patches in `main`, or the two scratch merge
branches that held only a merge commit), and `spike/boundary` and `spike/modules` kept as the tags
`archive/spike-boundary` and `archive/spike-modules`. H6, H8: ENGINEERING.md §8 and §9. H7:
`desktop/otorongo/docs/ADE-LESSONS.md` (16 lessons, each with a check to run). H9: SUPPORTED-HARDWARE.md has the
probe-report evidence form and a Dell row. H10: ADR-0040 superseded.

| # | Item | Source | Size |
|---|---|---|---|
| H1 | **Rewrite for ADR-0041**: RELEASE2 §1 list, §3 "The desktops", §5 "The installer", §13 decisions 1 to 3; INSTALLER.md (ADE references); DESKTOP.md; ROADMAP M-D (still Scoria); ONE-REPOSITORY rows 4 to 8. RELEASE2 never mentions Otorongo; add a desktop exit (proposal: "an install boots to a login screen, logs in, runs the file manager, text editor, terminal and Firefox") | OT harvest A1 | S |
| H2 | Stale rows in compat-deviations: `hidraw.ko`, `hms`, `snd_dummy` "no loadable modules"; USB isochronous and ALTINTERFACE now built; sound deviations (`/dev/sound` devd events, `follow_default`) possibly superseded by A3's native interface. Check each | CD:148-168, 296-298 | S |
| H3 | Land or drop the unique docs commits on three branches: `docs/sound-hardware-status` (de416cfa), `gctl-mbr` (9f22f078, "as built"), `worktree-agent-a7f006…` (6104ebbb, region handlers, RTC, PD) | kernel harvest | S |
| H4 | Land `xtask-loc` (`cargo xtask loc`: lines of code by component and origin, 2a7cb3e2), the only real unmerged code | branch | S |
| H5 | Delete the 14 branches already landed under other hashes (`amd-compute-queues`, `amd-mode-order`, `fix-layers-busy`, `geom-nest-fix`, `qemu-crash-docs`, `usb-order`, `worktree-agent-a5b…`, `a5d…`); inspect `amd-hw-test` and `pi-hw-test` (merge commits, ambiguous scratch) before deleting; archive `spike/boundary` and `spike/modules` (results adopted in `main`) | kernel harvest | S |
| H6 | Add a contributing paragraph: `Signed-off-by` is the author's only; check each project's AI-assistance policy before submitting upstream (dri-devel, Mesa, FreeBSD) | ADE UPSTREAMING | S |
| H7 | Put the ADE lessons that bind Otorongo into `desktop/otorongo/docs/`: the 10 to 15 entries of ADE HANDOFF §2 about Wayland, DRM, menus, popup placement, clipboard, drag and drop, `wl_proxy_destroy` leaks (§2.57), `xdg_toplevel.activated` (§2.59), and `set_mode` before the initial commit crashing wlroots. The other 120 entries are ADE history | ADE HO §2 | M |
| H8 | Record two working rules in ENGINEERING.md: "a test that has never failed has not been shown to test anything" (break the code, see the suite notice) and "a model of the work is not the work" (run it) | ADE HO §5 | S |
| H9 | Hardware-support matrix as a deliverable: per-machine rows in HARDWARE.md fed by the probe reports of I9 | ADE PRODUCT §4.5 | S |

## 3. Graphics (M-G)

Reference: [GRAPHICS.md](GRAPHICS.md) §14, R2 §1.

| # | Item | Source | Size | Blocker |
|---|---|---|---|---|
| G1 | M-G.1 exit: check the exit list on both reference machines | R2 §1 | S | machines |
| G2 | M-G.3 (Venus): the run on KVM hardware; explicit-sync needs a wlroots patch for the port; two calibrated-timestamp conformance failures (no `CLOCK_MONOTONIC_RAW`; decide whether the kernel adds the clock or Mesa's test is skipped) | R2 §1 | S | hardware, board or x86 KVM host |
| G3 | M-G.4 leftovers: backlight skipped; the link relight path "never seen to run"; two translation faults after a Sway restart | R2 §1 | S-M | board |
| G4 | **Radeon ring hang under Sway on the X870E**: mostly fixed 2026-12-22 (the address-space flush was asked for by one engine and waited for by another; GRAPHICS.md §16): The hang was the first heavy drawing after power-on while the power firmware changed the graphics clock (21 boots in 49); the driver now holds the clock at the clocks table's maximum (0 in 24; FreeBSD's `amdgpu` on the machine: 1 in 21), the watchdog no longer counts idle time against a job, and a hang is recovered by a whole-chip reset as the reference does. Left: why a clock change under the first load hangs a shader core (the hold is a measured cure, not an explanation; it costs no idle power here, to be measured on a laptop), and what a client sees after the reset under a real desktop | mem:radeon-ring-hang-2026-12-13 | M-L | X870E access |
| G5 | M-G.5 (Mali, panthor): exit not met with stock packages (Q8: ship patched packages, see G16). Open: rotate the busy group on the 10 ms tick, strict-priority starvation, a possible reboot under Sway, witness violations, grant leaks at reboot | R2 §1 | M | board, Q8 |
| G6 | M-G.6 (RDNA2): Vulkan capture, parity with drm-kmod, Z690-A (Navi 22) bring-up | R2 §1, GRAPHICS §16.10 | L | Z690-A = build server (Q22) |
| G7 | X870E: the first `swaymsg output enable` after a disable fails (amd and the Sky1 display driver) | mem:x870e-gpu-fixes | S | |
| G8 | AMD: fence interrupts instead of polling; compute and DMA rings (R4.8); SCDC; modes beyond the 1080p60 watermark model; interlaced and above 148.5 MHz; hotplug on other connectors; scan-out of non-firmware buffers; compute preemption and wave-kill recovery | mem:mg-amd-x870e-radeon-progress | L | |
| G9 | GPU unload: revoke open DRM files (`kldunload` refuses with EBUSY); the Linlon display driver's load leaks a 7 MiB console framebuffer; no unplug response with it unloaded | MODULES §7.5 | M | |
| G10 | **Mac Pro D700 (Southern Islands) driver**, stages S2c to S5 of GRAPHICS §18 (power tables, start and switch, display engine 6, rings, video decode). Host tests only so far; check the `macpro-si` worktree state in v2 | mem:macpro-si-gpu-worktree | L | Q21 |
| G11 | Syncobj timelines with `SYNCOBJ_EVENTFD`, atomic async flips, variable refresh rate. Timelines exist for Venus; the rest unchecked | ROADMAP M-D | M | |
| G12 | Sway profile: configuration files in the repository, login, exit test on the X870E against FreeBSD 15.1/15.2 | R2 §3 | M | Q1, Q5, G6, A4 |
| G13 | Compositor-side lessons for the DRM backend: render on the GPU that owns the display (a two-GPU test on the Mac Pro); fall back to implicit sync when the backend has no timelines (legacy modesetting GPUs) | ADE BL §3b | S | |
| G14 | **Late flip completions bench** (`metal-bench.sh c2` and its adversaries) as a gate on native `amdgpu` on the X870E and Z690-A. ADE traced 0.25 to 2.4 s late completions under load to the LinuxKPI task queues; v2's drivers are native, so run the bench, not the investigation | ADE BL §6 | M | G6 |
| G16 | **Patched Mesa and libdrm ports** (Q8): carry, test and document each patch; the `libdrm` render-node patch (P9) and panvk-capable Mesa for the board; check licences of every patch | Q8 | M | G5 |
| G15 | Qualcomm display and GPU (`msm`) are not in §1 of RELEASE2; decide with Q25 | R2 §9 | L | Q25 |

## 4. OpenZFS (M-Z)

Z2 to Z5 are merged to `main` (unpushed). `fs.zfs` geometric mean 1.017.

| # | Item | Source | Size |
|---|---|---|---|
| Z1 | Speed left: `fsync` 1.27 (an extra completion hop, `modules/zfs/src/os/disk.rs`), create 1.24, `seq_read.warm` 1.20, extract 1.11, readdir and `rand_read` 1.13, unlink 1.10. Z3 leftovers that belong to speed: stack HMAC state, key schedules, `kmem_cache` retention, scatter lists | ZFS-Z5 §3 | M |
| Z2 | ~~**Scheduler panic** "thread vdev_validate already on a list (state Dead)"~~ **Fixed 2026-12-21**: a race in `finish_switch`, which read the outgoing thread's state after letting other CPUs run it | ZFS-Z5 §3 | done |
| Z3 | One unexplained X870E reset on the first unmount or export of `abzhw` after a large copy; not reproduced | mem:zfs-z4-handoff | S-M |
| Z4 | aarch64 has only the kld run for the Z5 changes; no pjdfstest or full CI after Z5 (belongs to the phase-end run, V1) | mem:zfs-z5-handoff | S |
| Z5 | Z3 open: stale snapshot name after rename; cipher key schedules and HMAC state not wiped; `zfs.mount_snapshot` jail parameter; ETXTBSY on `..` xattr set; K4 GEOM topology lock for volumes (deadlock risk; status unclear) | mem:zfs-z2-handoff, ZFS-Z3 | S-M |
| Z6 | Z2 leftovers: over-quota put leaves pages dirty; sync put completing at log commit; `dmu_write_pages` coalescing; empty `zpool list` pipe; read-only export EBUSY race; `hardlink_check_uid`; mount-point rename EBUSY against EXDEV; `stack.rs` `Ioctl(u32)` warning; ACL `who=0`; extended-attribute 16 MiB cap; last-reference drop on the sync thread | mem:zfs-z2-handoff | M (together) |
| Z7 | Unsafe-review records exist only for `spl/mem.rs` and the scheduler list; reviews so far are by agents, not a human | mem:zfs-z5-handoff | M |
| Z8 | The loader cannot write ZFS: `nextboot` uses the `NEXTBOOT` file on the ESP as a substitute (deviation). Remove when the loader reads and writes ZFS | CD "nextboot" | M |
| Z9 | ZFS as real root on the Dell and the X870E (two boots passed on the X870E) | mem:dell-drivers | S (Q20) |
| Z10 | Installer layouts: ZFS, then encrypted (needs GELI, N4), boot environments | R2 §5 | L (I3) |

## 5. Sound

Done through A5. See [AUDIO.md](AUDIO.md).

| # | Item | Source | Size | Blocker |
|---|---|---|---|---|
| A1 | **A6**: `sky1-audio` driver and DisplayPort sound on the board; raw MIDI with a USB MIDI class driver (test with a USB MIDI keyboard on the X870E) | AUDIO §11, R2 §4 | L | board |
| A2 | A4 leftovers: Z690-A Realtek codec and jacks; digital outputs over DP and HDMI (via G6); idle power (runtime power management); HD Audio interrupts (we poll every 4 ms); fixed 48 kHz 16-bit stereo; channel matrix; `polling` sysctl; pindump; the 512-byte ring against our 16 KiB polled buffer | AUDIO A4, CD:299 | M-L | G6, Q22 |
| A3 | A5 leftovers: capture latency compensation, UAC `bDelay`, feature-unit mixer, 24-bit, rate changes on request, UAC2 | mem:a5-uaudio-sblaster-goal | M | |
| A4 | **`mac_priority`**: unprivileged real-time threads, for the compositor and desktop audio. The MAC framework is not built. ADE also found no `RLIMIT_RTTIME` equivalent: decide a real-time CPU budget (needs an ADR) | AUDIO C8, ADE BL §6 | M | |
| A5 | `snd` benchmarks: mix, record and CPU per audio second need a paced device (bhyve HDA with a host back end: owner decision); `snd.ctl` 1.179 unexplained; confirm the `snd.open` and `snd.write` wins | AUDIO A2 | M | owner |
| A6 | Mac Pro audio: the CS4208 codec's GPIO0 gates the speaker amplifier (must be driven high); the headphone jack is a separate device; twelve HDMI audio outputs have no sink. Add to the HD Audio quirk table and AUDIO.md | ADE BL §3b item 8 | S | Q21 |
| A7 | Sound pane (Otorongo): Jaguar layout with three tabs, device table, one output volume and Mute, test tone; list only outputs with a connected sink | ADE PHASE20 P20.4 | M | D-track |
| A8 | Per-application volume (Q29); NVIDIA HDMI audio needs a display driver for the card; capture content check in QEMU | AUDIO | S-L | |
| A9 | Desktop sound: Otorongo uses `sound(4)` and `mixer(3)`; no system sounds are documented as built | OT PERSONALITY-BRIDGE | M | A4 |

## 6. Desktop: Otorongo

Required for Release 2 (derived from ADR-0041 and RELEASE2's exits, since RELEASE2 does not name Otorongo).

### 6.1 Running on AbyssBSD (the large unknowns)

| # | Item | Source | Size | Blocker |
|---|---|---|---|---|
| D1 | **Swift 6 toolchain and runtime on AbyssBSD**: FreeBSD's `lang/swift6` is a FreeBSD-userland binary; check the syscalls Swift, Foundation and libdispatch use against our ABI. The first thing to try. **Spike done on amd64 2026-12-18** (`docs/SWIFT-SPIKE.md`): Swift 6.4 runs; battery and nine Otorongo packages pass; one kernel bug found and fixed (pty node revoked by name); aarch64 and `integration` left | OT PORTS:41-46 | M | |
| D2 | **aarch64 (required, Q3)**: no swift6 package exists and the Swift tree has no recorded aarch64 build or test. Build swift6 for aarch64, run the tree in an aarch64 VM, then in our own aarch64 guest (D4) | OT HANDOFF:30 | L | Q3 ruled |
| D2a | swift6 for aarch64 as a package (toolchain from ports or source) with CI, so the build is repeatable | Q3 | L | M1 and M2 done 2026-12-19 (cross-built runtime, Foundation, XCTest and swift-testing run on aarch64 AbyssBSD in QEMU); M4: all 12 packages cross-build and run on aarch64 AbyssBSD in QEMU, 8 fully green; on the Orange Pi 6 Plus all pass after the debug-build time budgets of five test packages were raised, except `WorkspaceTests` (2 issues, open); M3 done 2026-12-19 (cross-built compiler, driver, clang and lld run in the aarch64 guest and compile and run programs, Foundation and concurrency included); M5 done 2026-12-19 (pinned sources and sysroot checksum, `build-all.sh` run from empty, guest smoke test passes); CI wired and the toolchain packaged as `swift-aarch64` (pkg(8)) 2026-12-19: tag `swift/<name>` builds, packs, installs it in an aarch64 guest and keeps tar and package. **D2a done**; follow-ups not in its scope: hosting and signing a package repository, SwiftPM/`libSwiftScan`/macros inside the guest, launching the four sample apps, upstream bug reports (Foundation run-loop-source description crash, swift-build `SwiftCompilerPlugin`): `docs/SWIFT-AARCH64.md` |
| D8a | **D8a done 2026-12-19**: `swift-runtime` package for amd64 (6.4.0) and aarch64 (6.4.4), `tools/swift-cross/make-runtime-pkg.sh`, kept by CI, proven alone (no toolchain) in an aarch64 guest and an amd64 chroot; Otorongo's kits are shared libraries on both architectures (`.dynamic` products, one set in `lib/otorongo`, registered with ldconfig); `x11/otorongo` and `devel/otorongo-devel` run-depend on the runtime, not `lang/swift6`, and their programs name no path into the toolchain. The ports stage, pass `check-plist` and `stage-qa` and package (against a ports checkout, in the CI jail, not poudriere); the headless session runs from the staged tree. The kits for aarch64 are the `otorongo-kits` package (cross-built, `make-kits-pkg.sh`), proven in the aarch64 guest with only it and `swift-runtime` installed. Left: the desktop's ports build on aarch64 (needs SwiftPM in the guest), FoundationNetworking and FoundationXML. `docs/SWIFT-AARCH64.md`, `desktop/otorongo/docs/PORTS.md` | OT PORTS:41-46, spikes/G-static-linking.md | M | D1 |
| D3 | **D3 done 2026-12-19**: WindowServer runs on our DRM (virtio-gpu, pixman renderer), with input through evdev and libinput and a seat from seatd, started by the rc script on VT 9, in QEMU guests of our kernel on **amd64 and aarch64**; a VT switch away and back (rc `loginwindow --activate-vt`, Ctrl-Alt-F1 through the compositor, `tools/smoke/vt-session.sh`) keeps every window and output (outputs released and retaken by name, layer surfaces parked; headless tests). Defects fixed on the way: the console did not return to the display after a VT switch (kernel, `529bf189`), the rc script's `su` and `daemon` handling, the renderer fallback to pixman. Results: `desktop/otorongo/docs/d3/{SESSION,AMD64,AARCH64}.md`. Left: the virtio tablet is rejected by libinput ("touchpad sanity checks"; use a mouse or the USB tablet), the menu-bar clock (`sendmsg: Bad file descriptor`), monitor unplug and a second display, the lock screen with a re-announced output, a run on real hardware (D5), GPU rendering on virtio-gpu 3D, Finder's resource bundle name on aarch64 (`.resources`) | OT PHASE2:1000, ADE PHASE16 | L | G-track |
| D4 | **D4 done 2026-12-19**: the ports build (`tools/ci/build-ports.sh -p -d -i`: swift-runtime, otorongo-foreign, otorongo, otorongo-devel; stage, check-plist, stage-qa, package; 11.6 minutes) ran in an amd64 guest of our kernel, then all 21 smokes passed on a clean install of the packages (no `.build` directory), including `vt-session.sh` on the real DRM card, the foreign-application smokes and the Firefox policy. On aarch64 the smokes ran against the cross-built install: all 21 applicable smokes pass (`xwayland-qt.sh` after the `_NET_WM_PID` fix, re-run 2026-12-20), `sdk-client.sh` is not applicable (no native compiler SDK there; ruled not applicable by the owner 2026-12-20). Defects fixed: descriptors closed before their last use (`.raw` of an `OwnedFD`), applications outliving the compositor, `otorongo-bundle` copy failing with EPERM as non-root, Appearance's resource bundle lookup (also closes D3's Finder item and the menu-bar clock), `_NET_WM_PID` read for Xwayland windows, `OTO_SMOKE_SLOW` for emulated CPUs. Results: `desktop/otorongo/docs/d4/{AMD64,AARCH64}.md`. Left: owner ruling on PAM login for an ordinary user (`loginwindow` cannot read `master.passwd`; needs a privileged helper or a root `loginwindow`), a guest swap setting (the `x11/otorongo` build needs 10 GiB of swap, `docs/SWAP.md`), a native ports build on aarch64, ESR's second policy copy | OT PHASE7:86-94 | M | D1, D3 |
| D5 | **Metal run**: Firefox and GTK on DRM, C1 and C2 on metal, a VT switch, the Jaguar checklist from an installed package. Was planned on FreeBSD hardware; now needs an AbyssBSD machine (Q6). **Partial 2026-12-20: Orange Pi 6 Plus on stock FreeBSD 16: all 21 applicable smokes pass headless (`desktop/otorongo/docs/d5/ORANGE-PI.md`); the stock kernel's komeda/seatd resets the board, not Otorongo. On AbyssBSD (kernel and loader of main, EFI entry Boot000C): all 21 smokes pass, the session runs on the real display (komeda, pixman), VT switch away and back passes, PAM greeter login as an ordinary user through otorongo_authd passes, Firefox and GTK ran on the DRM session, headless C2 holds on the board (`desktop/otorongo/docs/d5/ABYSSBSD-METAL.md`). The black screen was the kernel's vertical-blank time on the platform counter (2336 s ahead of `CLOCK_MONOTONIC` on the board; fixed `6d761071`): the session now draws on VT 1 and VT 9, the VT switch keeps the windows, Firefox and GTK draw in it, the rc script gives VT 1 back on stop (`df413b69`), owner watching. Tearing (flips completed before komeda latched them) fixed `7f015e05`; YouTube video in Firefox in the session plays clean (owner). panthor GLES measured as in November (`compare.sh`): jellyfish 5,469 FPS (5,155 then), no regression (the 4,000 seen was a larger window). Open: a screenshot (no screencopy), C1 and C2 on the DRM output (no harness mode; C1 not built for aarch64), the Jaguar checklist by a person** **X870E 2026-12-22 (`desktop/otorongo/docs/d5/X870E.md`): from the live stick with the packaged desktop, on the Radeon with GLES: smokes, C1 (1 missed of 900) and C2 (0 of 1,024) on the HDMI output, VT switch, Firefox and GTK, and a GPU reset under the session (`d32db54d`) pass. On the installed system, with the owner: greeter login, log out and in, Lock Screen, F9, minimise, the Dock, the padlock and Remote Login, Restart from the menu, and video in Firefox on the Radeon pass, after fixes (`2e4324d2`, `4ff1c667`, `8a5510f2`, `6582d7a2`, `58133f2d`). Done on this machine** | OT PHASE2, PHASE7 S8 | M | Q6, owner at the machine |
| D6 | **Defect: `WindowServerCoreTests` crashed (signal 11)**: fixed 2026-12-19. Two suites that bring up wlroots (`XWaylandTests`, `SkeletonTests`) ran outside the serialized `Wlroots` suite and overlapped its sessions; wlroots keeps process-wide state. Test-only; the compositor is not at fault. 0 crashes in 100 runs on AbyssBSD (was about 1 in 10; 1 in 2 in the FreeBSD jail). See `desktop/otorongo/docs/HANDOFF.md` | OT HANDOFF:268 | M | done |

### 6.2 Installed-system integration

| # | Item | Source | Size |
|---|---|---|---|
| D7 | Login: wire the choice of Q1. The greeter logs in only the user whose session it is; switching accounts needs a root `loginwindow` that sets uid and gid, which an installed multi-user system needs (Restart and Shut Down act only in a root `loginwindow`) | OT PHASE6 S3 | M |
| D8 | rc scripts `otorongo_session`, `otorongo_settings_helper` and `etc/pam.d/otorongo` have never run (no root in the jail): test in a clean AbyssBSD guest ; D4 2026-12-19: **Mostly done in D4 2026-12-19**: `otorongo_session` and `otorongo_settings_helper` run from rc in guests (amd64, aarch64), `etc/pam.d/otorongo` is the file consulted; PAM login works as root; **as an ordinary user it works since 2026-12-20 through the new root helper `otorongo_authd`** (`auth-helper`, `desktop/otorongo/docs/AUTH-HELPER.md`): `greeter.sh` with a real password as `oto` in the amd64 guest passes, a wrong one is refused and logged, rc start/stop clean (`docs/d4/amd64/pam-helper.log`); aarch64 not run | OT PORTS:98-104 | S |
| D9 | Settings: "saved, not applied" (key repeat, pointer speed, display options, Universal Access: the seat and compositor must read them; recheck, later work may have fixed it); panes run inside the shell process; `openPane` unwired; Sharing (`setSharing`, Remote Login reverts); no NTP plan | OT PHASE6 S2 | M |
| D10 | The settings helper refuses a non-admin and the refusal must be visible; in the live installer session the user is not in `wheel`. System Preferences must open from the live session | ADE BL §3b item 8 | S |
| D11 | **Setup Assistant** at the first login of a new account (welcome, network, keyboard, account); the installer hands over the state it continues | ADE PHASE16 P16.7 | M |
| D12 | **Fixed-feature power button**: devctl event for the ACPI fixed-feature button (FreeBSD reports only control-method buttons; seen on the 2013 Mac Pro). The desktop's Restart and Shut Down cannot work without it. Confirm it exists in our ACPI and add a kernel test | ADE BL §6 | S |
| D13 | `dev.cpu.N` core-type sysctl (performance or efficiency, big or little) so userland does not probe cache topology | ADE BL §6 | S |
| D14 | Game controllers: DualSense and Xbox One/Series HID, with evdev force feedback (`EV_FF`). Not in v2's docs | ADE P19 §4 | L |

### 6.3 Packaging

| # | Item | Source | Size | Blocker |
|---|---|---|---|---|
| D15 | `pkg install` of the desktop in a clean second jail passes the smokes (poudriere; inter-port dependencies are missing from unprivileged packages). PHASE7 exit box 3 | OT HANDOFF:11, PORTS:128 | M | owner: root on the build host |
| D16 | Release tag and `make makesum` (`distinfo`); the overlay has none; the GitHub tag is a placeholder at 0.7.0 | OT HANDOFF:13 | S | owner |
| D17 | Foreign-app smokes (Firefox policy, GIMP, Qt, XWayland) need `pkg install xmessage kcalc` as root; Firefox never read the shipped `policies.json`: verify; ESR needs a second copy Owner note 2026-12-20: on the Orange Pi under AbyssBSD, Firefox drew its own chrome, not the Otorongo Aqua theme; revisit the browser later (possibly WebKit with our own skin). | OT PHASE7:34,89 | M | owner |
| D18 | `.desktop` to `.app` post-install hook (a `@postexec` waits for it). ADE's answer to where `/Applications` lives outside `PREFIX`: a `pkg` trigger | OT HANDOFF:20, ADE P17.2 | M |
| D19 | Ports: `icon-theme.cache` not generated; `libdrm`, `libinput`, `libseat` missing from `LIB_DEPENDS`; the whole `otorongo-appkit` release build fails (`wc-runloop-probe` uses `@testable import`) | OT PORTS:142-149 | S |
| D20 | PHASE7 exit boxes still unticked: staged install without `.build` (reported done), `otorongo-bundle` replacing the six `make-*-app.sh` (wrappers remain), samples, leftovers. Reconcile the checklist with the progress log | OT PHASE7:86-94 | S |
| D21 | Runtime closure names no libglib, libX11 or libxcb (ADE's `ldd`-of-every-binary check); ports options off for wlroots X11, libinput `LIBWACOM`, seatd `BASU`, xkbcommon X11. Reconcile with Otorongo's opt-in XWayland lean | ADE BL §7 T.4-T.5 | M |
| D22 | GTK glue confined to `otorongo-foreign` and one protocol module (a grep rule) | ADE BL §7 T.6 | S |

### 6.4 Compositor and shell lessons carried from ADE

| # | Item | Source | Size |
|---|---|---|---|
| D23 | **No disk I/O or lock waits on the compositor's main loop**: ADE's `fsync` of a settings file stalled flips 16 to 900 ms. Audit the WindowServer (fontconfig, `unlink`, config writes) and add "the main thread never sleeps on a vnode" to the C2 bench; a killed compositor loses queued writes | ADE BL §3b item 10 | S |
| D24 | A window that starts fullscreen gets the display: ignore `unset_maximized` when not maximised; do not re-place a fullscreen or maximised window on map (`firefox --kiosk` repro) | ADE BL F.1 | S |
| D25 | **Wayland protocols ADE served and Otorongo lacks** (grep-checked): `wp-tearing-control-v1`, `keyboard-shortcuts-inhibit-v1` (with a reserved escape chord), `xdg-toplevel-icon-v1`, `security-context-v1`, `pointer-gestures`. `security-context` is how a privileged protocol is granted per client; `wlr-data-control` should go only to granted clients | ADE P19 §3, §6 | M |
| D26 | Variable refresh, tearing and direct scan-out of a fullscreen client; the VRR switch in the Displays pane | ADE P19.4 | M |
| D27 | One **conformance matrix** with a live test per protocol row (subsurfaces, minimised 1 Hz clock, fractional scale, viewporter, presentation time, xdg-shell v6 `suspended`, text-input-v3 with input-method-v2, pointer constraints, cursor shape) and independent clients (GTK sample, Qt `kcalc`, Firefox). Method: "name the object a client receives through a global; if nothing constructs one, the global is furniture" | ADE BL §1-2, HO §5 | M |
| D28 | Display topology: multi-output, drag and snap, mirroring, display off, `wlr-output-management`; display sleep and idle inhibit behaviour (sleep after N minutes, wake on input, 1 Hz clock for hidden clients) | ADE P14.7, U.9 | L |
| D29 | D-Bus bridge: keep the seven security rules (peer uid, only services reachable, no client-to-client routing) and a `check-no-bus` build check as tests; GTK menus and Qt dbusmenu follow `org.gtk.Menus.Changed` and `LayoutUpdated` (hold a `Start` on every group); one dialog at a time in the portal; `Request.Close` mid-dialog | ADE BL §1, §2, §5 | M |
| D30 | Allocation counter as a test for the frame contract (ADE: preallocation sufficed, 15 µs worst frame against 2 ms) | ADE PLAN risk 4 | S |
| D31 | Software Update and Install Software panes over an update helper (depends on I10) | ADE P17.8-9 | L |

### 6.5 Defects and debt

| # | Item | Source | Size |
|---|---|---|---|
| D32 | Flaky tests: `PasteboardServerTests.takesTheSelectionThereIsAndKeepsItWhenItsOwnerGoes` (2 of 40 runs; **may be a real data-loss bug**), `WireMenuCallsTests`, AppKit menu-bar and clock tests; two tests at 0.96 to 0.99 s against the one-second rule | OT HANDOFF:140-150, 274 | S-M |
| D33 | Harness hygiene: hung stale `xctest` processes; a failed session test hangs `swift test` (the fake window server left running) | OT HANDOFF:28 | S |
| D34 | `NSAffineTransform.set()` drops the backing scale: on a 2x display later drawing is in pixels; screens report 1024x768 until a configure carries bounds. Matters on real HiDPI displays | OT HANDOFF:255 | S-M |
| D35 | AppKit ABI: the library-evolution check covers CoreGraphics only; the SDK's swiftinterface build pins `--build-system native` | OT HANDOFF:253 | M |
| D36 | `NSScrollView` with a document view before a frame crashes in `visibleRect`; `NSSlider` `limitValue` applied twice (may be fixed since); `NSImage` and `NSBezierPath` drawing are main-actor here, unlike Apple's headers | OT PHASE6:161, HANDOFF:258 | S |
| D37 | Text: bidirectional gaps (word segmentation, joining across lines, RTL cursor rectangles, per-script font choice, layout switching); selection writing direction in the ruler | OT PHASE6:300-312 | M |
| D38 | Duplicate `RunLoopWatch` and `DescriptorWatch`; `@safe` and `@unsafe` audit not built for `integration`, `samples`, `devtools` | OT AUDIT-UNSAFE | S |
| D39 | Portal FileChooser: SaveFiles `NotSupported`, no choices, filter or parent window; `oto-filechooser` must be on `PATH` | OT PHASE5:497 | S-M |
| D40 | Rust-port bug list against imported modules (Q30); Aqua save panel with name field and New Folder, Empty Trash sheet, Terminal and Text Edit real-session boxes: confirm each closed by Otorongo's phase 5 | ADE BL §5, OT PHASE5 | M |
| D41 | Open questions with proposals still unaccepted: bootstrapd channel-authority rule for the bridge, `gtkmenu` for `geany`, `DBUS_SESSION_BUS_ADDRESS` for every session process, the notification, portal and Qt decisions; trademark and names (Finder, Dock, Aqua) before any public release; licence mixing (BSD-2-Clause tree, MIT-derived files) | OT HANDOFF, NAMES, ROADMAP:92 | S |

### 6.6 Later, not Release 2 (recorded)

The macOS personality foundation (Phase 8 of Otorongo, depends on [macos-personality-design.md](macos-personality-design.md)); PDF
and printing; Spotlight; Fast User Switching; input-method and CJK composition; AppleScript; the 74 AppKit types marked "partial" and the absent
ones (`NSComboBox`, `NSMatrix`, `NSStatusItem`, `NSBitmapImageRep`, `NSNib`, Auto Layout and the post-10.2 API, by design); Text Edit, Terminal,
Finder column-view and Services gaps; a GPU `CoreGraphics` backend; per-version themes; notification extras; XWayland on FreeBSD; a Mac run for the
open two-SDK items; Jaguar reference sources for composed screens. Details: OT harvest §D.

## 7. Installer, live medium and delivery

Built in v2 ([ADR-0041](adr/0041-otorongo-is-the-desktop.md)). Nothing exists yet in the tree; `cargo xtask install` (T2) and the USB stick
(T1, T3) are the test side.

| # | Item | Source | Size | Blocker |
|---|---|---|---|---|
| I1 | **The installer**: interface, root service, live medium recipe; amd64, then aarch64. **Started 2026-12-20:** design restarted in INSTALLER.md §5 (in `installer/`, a SwiftPM package; engine and boot test first, steps I.4a to I.4e in §8) | R2 §5, INSTALLER.md | L | Q1, Q2, Q3 |
| I2 | Design rules to adopt from ADE (add to INSTALLER.md §5): the plan is a value with a golden step list; a safety predicate; the root service refuses what the interface allowed; **a test that installs and boots what it installed** (login on serial, `uname -v` says AbyssBSD) | ADE IS §0, §2 | M | |
| I3 | Layouts: UFS, then ZFS, then encrypted; scripted install tested in QEMU on both architectures plus the X870E NVMe (the RELEASE2 §5 exit) | R2 §5 | L | N4, Z10 |
| I4 | Plan validation rules, as test cases: hostname RFC 1123; keymap is a name not a path; time zone with no `..` or leading `/`; account names by `pw`'s rule plus backquote; full names with no `:` or control characters; pool names refuse `mirror`, `raidz`, `draid`, `spare`, `log` prefixes and over-long names, all before `gpart` | ADE BL §5 | S | |
| I5 | Disk identity: carry the **serial and size**, not only the device name; refuse a disk holding a pool or data; only the media disk may be written; GPT labels unique on the machine (refuse or change the prefix if `abyssefi`, `abyssswap` or `abyssroot` exists) | ADE IS §1.2, §1.5 | S | |
| I6 | Boot files: `fstab` by GPT label; `CMDLINE` on the ESP; optional UEFI boot entry; kernel, modules and `linker.hints` installed as one set from one build; the disk probe must not fail on a machine without ZFS (`zfs.ko` is a module now) | ADE IS §1.2-1.4, BL §5 | M | |
| I7 | Live medium: **read-only root plus tmpfs** (read-write is wrong for a shipped stick); a development-only key-only `sshd` that is **absent by default** (marker file `/etc/abyss-live-ssh`; test that a published image has no listening socket or key); keyboard layout shown by name and applied at once | ADE BL §5, PROPOSAL-LIVE-SSH | S | |
| I8 | Offline install: nothing fetched during install; `dlopen`ed libraries (Mesa driver, glvnd vendor chain) are the trap; a "no network" install test | ADE P21 §4 | S | |
| I9 | **Probe on the live medium** (ADE's Fathom): measure boot path, modules bound, display, input, disks, network (link, DHCP), audio, power, CPU and memory before installing; exercise the negative case of every probe; a text report on the console when nothing can draw; saved to the stick; gates the install ("no GPU", "no installable disk", "no network device"); feeds H9 and `tests/corpus` | ADE PRODUCT §6.4 | M | |
| I10 | Updates: a boot environment clone, `pkg` upgrade, migrations run once (`NNNN-name`), one-shot boot with `nextboot`, **confirm at the login screen or revert on the next boot**, keep three; release identity `YYYY.MM.DD-<commit>`. Needs a ZFS root | ADE P17.7, IS §3 | L | Z10, N4 |
| I11 | T4 rescue on disk (recovery without the stick); test medium needing no FreeBSD partition (T1 to T3 done) | ONE-REPOSITORY §8 | M | |
| I12 | GPU firmware as a package of plain files with licences checked (Q19) | ONE-REPOSITORY §6.1 | M | Q19 |
| I13 | Software groups as data (Q17); Dock seeded from the choices | ADE PHASE21 | L | Q17 |
| I14 | USB port 11 on the X870E fails enumeration three times at boot (not compared with stock) | mem:usb-stick-t1-t2 | S | |
| I15 | Real install on the Dell and the X870E NVMe (`cargo xtask install` T2 on hardware) | mem:usb-stick-t1-t2 | S-M | Q20 |

## 8. pkgbase and the baseline (R2 §8)

| # | Item | Source | Size |
|---|---|---|---|
| P1 | Our kernel and loader as packages from our own repository that `pkg upgrade` never replaces (ADE's finding: `pkg upgrade` would restore FreeBSD's kernel and loader) | R2 §8, ADE IS §3 | L |
| P2 | The installer installs base from packages (bsdinstall's pkgbase step); `xtask` images and tests built from packages (replace `fetch-base` and `base.txz`) | R2 §8 | M |
| P3 | `pkg` upgrade of libc, the runtime and files with system flags on a running AbyssBSD; check what `freebsd-update` does to an AbyssBSD install, v1.0 installs included | R2 §8 | M |
| P4 | Package pipeline lessons: poudriere builder; overlay **split** (`-O` replaces every port it carries; ADE's board overlay replaced FreeBSD's Mesa in the desktop build); pinned ports tree; `PACKAGE_FETCH_BRANCH=latest` can lose a package (swift6 on 16-CURRENT) | ADE P17 §3.1 | L |
| P5 | Package signing and hosting (Q18) | ADE P17 §6 | M |
| P6 | Exit: install from packages, base upgrade by `pkg`, reboot into our kernel (QEMU, both architectures); decide 15.x and 16.0 support | R2 §8, §13.6 | M |
| P7 | **B7**: re-measure performance against stock 15.2 on every machine; ratios against 15.1 are not comparable. Do at a milestone, not per step | BASELINE-15.2 | L |
| P8 | 15.2 gaps: inotify through nullfs; `getfh`, `fhopen`, `getfhat` not implemented; `jail_lookup_root` stale in known failures; no kyua baseline for the shell case | BASELINE-15.2:115 | M |
| P9 | `libdrm` patch upstream (render nodes matched by `dev.drm.N.busid`): a freedesktop issue or a `git send-email` to dri-devel; needs an account and a Reviewed-by | ADE UPSTREAMING | S |

## 9. Networking, firewall, encryption and FUSE (R2 §10)

None exists yet.

| # | Item | Source | Size |
|---|---|---|---|
| N1 | `pf` with NAT as a **loadable module** (module context S7), stock `pfctl`, `rc.d/pf` loads it; the network gate with and without it. **Design accepted 2026-12-22: [PF.md](PF.md)**: F0 to F3, then N2 and N3, then F4 to F6 | R2 §10, §14 | L |
| N2 | `vlan`, `lagg`, `gif`, `wg` cloned interfaces (`wg` is the large one). **Done 2026-12-24** ([NET-INTERFACES.md](NET-INTERFACES.md)), in virtual machines; `wg` under overload is open there, and a run on hardware | R2 §10 | M each |
| N3 | Bridge spanning tree. **Done 2026-12-25**, rapid and legacy ([NETWORKING.md](NETWORKING.md) §5.5), in x86_64 virtual machines; a run on hardware against another maker's switch is open | CD:251 | S-M |
| N4 | **GELI** (`geom_eli`, crypto(9)) with loader unlock, before an encrypted installer layout. **Done 2026-12-20** for the installer: AES-XTS version 7 providers, the loader's one prompt and key handover, boot attach, `attach`/`detach`/`onetime`, encrypted swap, the CPU's AES instructions; what is left is in INSTALLER.md §3.4 | R2 §10, §5 | L |
| N5 | FUSE (`fusefs`) | R2 §10 | L |
| N6 | kyua cases for each pass or listed with a reason | R2 §10 | M |
| N7 | `nvme` under INTx: admin timeout and recovery queue (controller without MSI-X) | ROADMAP:511-538 | S |
| N9 | IP options set by a program (`IP_OPTIONS`, `ping -R`) are accepted and not sent, and a router does not act on record route or timestamps in a packet (`ip_insertoptions`, `ip_dooptions`). Found by `pf`'s comparison, 2026-12-22 | PF.md F2 | S-M |
| N10 | TCP by packets of 1500 bytes between two ends of an `epair` takes 2.5 times FreeBSD's time: the cost of a packet, all along the path; and checksums that FreeBSD leaves out there | [NET-INTERFACES.md §3](NET-INTERFACES.md) | M |
| N8 | Deviations to close when a program needs them: accept filters, `SO_REUSEPORT_LB`, SCTP and UDP-Lite absent, kTLS software only, `SIGIO`, `MSG_PEEK` control messages | CD:224-253 | S each |

## 10. Modules (R2 §14)

| # | Item | Source | Size |
|---|---|---|---|
| K1 | S7 (`pf` module) is N1; S8: confirm the exit "a UFS system carries no ZFS code" and the loader's `zfs_load` | MODULES §10 | S |
| K2 | Exit: kernels carry no GPU, ZFS or `pf`; the perf components still pass; ACPI devmatch on the board (S6 ran only on the X870E) | R2 §14 | M |
| K3 | Open questions: witness discovery from unresolved imports automated (q11); module allocation ledger (q2); other drivers as modules (Wi-Fi, Bluetooth, video engine; q7); kernel address placement (q5); firmware packaging (q6, Q19) | MODULES §11 | M |
| K4 | Release builds only: exports break only in `cargo xtask build --release` after a module-called change; add a CI check | mem:nextboot-t3 | S |
| K5 | Revoking GPU files at unload (G9) | MODULES §7.5 | M |

## 11. Machines and RV64

| # | Item | Source | Size | Blocker |
|---|---|---|---|---|
| M1 | **Radxa Dragon Q8B** (never booted; best effort): serial, pins, firmware calls, power and clock votes, CPU frequency, sensors, SMMUv2 behind Qualcomm's hypervisor, 2.5 GbE (TC956x); open table in `docs/boards/radxa-dragon-q8b/README.md`: DisplayPort over USB-C, microphone and headset buttons, camera, NPU | R2 §9, boards | L | Q25 |
| M2 | **Mac Pro 2013** (parked before MP4): MP0 capture, MP2 corpus tests, `bge` on hardware, MP4 stick image and first boot, thermal gate, no watchdog (`ichwd` disabled), EIST and `_CST`, HD Audio C602J, Thunderbolt 2, D700 (G10); CPU mitigations (PTI, IBRS, MDS) when a supported machine needs one (this one does) | MACPRO.md, CD:201 | L | Q21 |
| M3 | **Dell OptiPlex 3060**: real install (Q20), Intel UHD 630 driver (done 2026-12-24, INTEL-GPU.md; left: a DisplayPort monitor, a second monitor and an adaptor), `igc` and `bge` hardware runs, `fsx`, `fsck_ffs` and `devinfo` comparisons, SATA RAID class write path. Every stock driver it uses has a counterpart but `ubt`, which is out by Q10: `hwpstate_intel`, `pchtherm`, `ichsmb`, `tpmtis` and `acpi_wmi` run on it since 2026-12-23 | R2 §9, mem:dell-drivers | M-L | Q20 |
| M4 | **Orange Pi 6 Plus**: sound A1, G3, G5, dumps (`dumpon` not in rc files, persistent dump partition, last stage), `nvme0` fatal status, little-core code-layout residual, `ctxsw.cross` big-core 1.10, perf reruns (loopback TCP, `connect.net` 6.3x from 2026-11-21: recheck), board code-layout notes | mem:opi6p-*, R2 §7 | M-L | Q23 |
| M5 | **X870E**: G4, `rge` RTL8125D revisions other than the one in hand (host-tested only), `amdsbwd` untested, one dark-screen hang after reboot, USB port 11 (I14), iGPU modes, `hwpstate` and `cppc`; boot order hazard (the stick first, then stock FreeBSD, then Fedora) | ROADMAP:540-552, mem:x870e-reboot-hazard | M | |
| M6 | **Z690-A**: AbyssBSD on the build server (`igc` works); Navi 22 driver (G6); sound (A2); CI is down while it runs | mem:z690a-abyssbsd-bringup | L | Q22 |
| M7 | Late-flip, Wi-Fi and similar facts from ADE's metal sittings: confirm which of its machines map to ours (the 12700KF is the Z690-A?) and which rows are still owed (installed on metal, second display, S3) | ADE BL §3 | S | |
| R1 | **RV64 (Phase 12), may move to Release 2.x (Q7)**: `arch/riscv64` (S-mode entry, Sv39 and Sv48 chosen at boot, traps, SBI, AIA from ACPI RHCT/MADT); riscv64 `abi` (struct layouts, signal frames, `ecall`); FreeBSD riscv64 base multi-user on QEMU `virt` (the P6-equivalent exit) | ROADMAP P12 | L | Q7 |
| R2 | RV64 board (BPI-SM10): save the SPI NOR and U-Boot environment first; SpacemiT K3 edk2 port with ACPI; NVMe boot; RPMI | ROADMAP P12 | L | hardware, firmware |
| R3 | PERFORMANCE.md rule for RV64 (no FreeBSD on the board); HAL-seam follow-up record; hardware breakpoints (`PT_*DBREGS`); modules on RV64 (MODULES q8); desktop availability on riscv64 | ROADMAP P12, R2 §7 | S-M | |
| R4 | IOMMU for the Radxa (SMMUv2, stage 2). x86 VT-d and AMD-Vi with interrupt remapping, ATS and PASIDs are post-Release 2 (ADR-0032) | IOMMU §9 | L | M1 |

## 12. Validation, bugs and tooling

### 12.1 Performance gates at phase end

| # | Item | Source | Size |
|---|---|---|---|
| V1 | Phase-end gate reruns for Release 2: network (`jailnet`, `pf`), scheduler (`nice`), VM (`overcommit`), ZFS, sound, modules; B7 (P7); the X870E LRO pure-ACK folding; `ctxsw.cross` on big cores. Full CI, kyua and perf run **only at milestone exits** | R2 §7, mem:ci-at-milestone-exits | L |
| V2 | Diagnostics near a gate, picked up only when a component nears it: `tcp.rr.lo.p50` 1.40 on big cores, `tcp.lo.s4`, `thr.rwlock.t2`, `mtx.t4` (unfair mutex), `kevent.pipe1000` 7%, `fs.suj.par_create` 2.7x in bhyve (3.0 on the X870E), `swap.in` 1.8/1.3. Little cores: layout swings 20 to 60%, so compare by instruction count | ROADMAP:510-517, 1023 | M |

### 12.2 Known bugs and flakes

| # | Item | Source | Size |
|---|---|---|---|
| X1 | Open list from PHASE11: sync that overlaps another does not wait for dependencies (soft dependencies); possible stale write on a re-written page during write-back (unreproduced); inode-table growth with no soft failure; heap panic against `M_WAITOK` with no memory; page allocation `SIGBUS` against FreeBSD's wait; sparse mmap file written twice; `minherit(INHERIT_COPY)` with fork; `time -l` `maxrss` 0; `procstat -kk 0`; `security.bsd.stack_guard_page` and `security.mac` missing | PHASE11:239-262 | M |
| X2 | A writable-mapped file rewrites its pages at every write-back (no write-protect when clean) | CD:246 | M |
| X3 | ~~`pshared` flake~~ (fixed 2026-12-24: the test's own race, a child that started more than 30 ms late; stock hangs too); aarch64 shared-memory swap guest untested; heap panic under extreme swap pressure | mem:release2-s7-closed-open-items | S-M |
| X4 | Swap and reservations: partial unmaps and shared memory not charged as FreeBSD does; files and tmpfs lack reservations; wired and `mlock` of files, md(4) swap, `procctl` OOM-protect, `SHM_LARGEPAGE` | SWAP.md:142-303 | M |
| X5 | Dumps: a boot case for a panic during device shutdown; `dumpon` into rc files; persistent dump on the board | DUMP.md | S-M |
| X6 | `nvme0` fatal status (Orange Pi); xhci first-transfer timeouts (the mouse was fixed by serialising interface attach; the device ignoring parallel requests was not chased); the board fails to return from reboot about 4 in 140 times (firmware) | mem:sky1-display-lock-fix | M |
| X7 | Jails: `EVFILT_JAILDESC` EINVAL; hardware debug registers (forked child starts with none, `%dr7` bit 13 refused); `fsx` and `fsck_ffs` on a USB disk (deferred by the owner) | CD, ROADMAP:918 | S |
| X8 | Missing syscalls and interfaces when a program needs them: `kcmp`, `membarrier`, cpuset domains, `posix_fadvise`, `mincore` dirty accounting, `procctl` rest, `rfork` flags, core dumps, audit, KTR extended errors, devstat 224-entry cap, `/dev/mem` limits, process-descriptor times | CD:200-275 | M each |
| X9 | QEMU 10.1 and 10.2 race (11.1.3 required); the `aarch64-el2` boot case times out intermittently | mem:aarch64-qemu-tests-off | S |
| X10 | Regression cases from old fork-era bugs (ADE): unmount of a jail root with nullfs over tmpfs (lock order), destroying many ZFS clones, core-dump path handling when the binary moved, a power button reported by devd | ADE BL §6, P17 | S |
| X11 | Compile-time lock-level tokens: **will not do** (owner, 2026-12-24; ARCHITECTURE.md §5.1). Left: aarch64 numbers not recorded for some items; unsafe-review upkeep (about 40 interfaces, `unsafe-review.tsv`) | ROADMAP:114, 137 | S-M |
| X12 | **Disk requests are not sorted**: the deferred list (`sys/storage/src/disk.rs`) is first come, first served, and so is what a slow USB stick gets. FreeBSD sorts by block with `bioq_disksort` (`cam_iosched.c`), and turns that off for disks that say they do not rotate. A read behind a full running limit waits about 4 s on a USB 2 stick (limit over speed) | D5 on the X870E | S-M |
| X13 | **Orange Pi: a YouTube stream in Firefox was interrupted about 45 s in** (picture and sound were right until then; the owner, 2026-12-22). The same clip kept playing on the X870E with the software renderer. Cause unknown: not yet looked at whether data stopped arriving (network) or the player stopped (sound, video, memory) | owner | S-M |
| X15 | **`cargo xtask deploy` refuses a ZFS root**: it knows only the `abyssroot` UFS partition, so a kernel for an installed ZFS system is copied by hand | D5 on the X870E | S |
| X16 | Desktop with Firefox: its window has no Aqua title bar (PHASE7 §8 expects one), and the Dock and the Finder show the same generic icon for it and for other programs | D5 on the X870E | S-M |
| X23 | **A pipe's last bytes lost behind its end of file: fixed 2026-12-23.** First seen as a UFS file read back wrong after a forced unmount, once (`ufs_disk_has_one_mount`, exit 11); the file was good. `End::read` found the pipe empty, let its lock go, and only then asked whether the writer had gone: one that wrote and closed in between had its bytes left behind an end of file, so the shell's `$(cat f)` was empty. Asked under the lock now, as `pipe_read` tests `PIPE_EOF`; the pipe's and FIFO's kqueue filters read the end before the length. Shown: 1 read in 100,000 on aarch64 before and none in 600,000 after (`a_pipes_last_bytes_come_before_its_end`); with the gap widened the UFS test failed just so, and passes with the fix. The filters' part has no test. The unmount and syncer race found beside it was real, and is fixed apart (`Mount::try_busy`) | `kernel/src/fs/pipe.rs`, `kernel/src/fs/fifo.rs` | done |
| X24 | **A writer killed as "out of swap space" when the disk is slow: fixed 2026-12-24.** One `dd` writing a file twice the size of memory on a guest with no swap was killed though nearly all of memory was that file's clean pages: one write under way, or the writer's own wait for memory, held the whole file, so the page daemon looked at none of it and two passes later called the machine out of memory. A write now holds only its own pages, a waiting writer only those it needs, and clean pages the daemon was refused count as on their way (`docs/SWAP.md`, last item). Shown on an idle machine: `x86_64-lowmem` at 354a7660 passed 3 of 3 with a fast disk and failed 3 of 3 with writes held to 20 MB/s; the case now always has the slow disk, and passes 3 of 3 with the fix. Load on the host only moved the timing. The case now also has a process that really is too large, killed beside a writer that is not. Left: a reader or writer at work still holds its whole file | `sys/vm/src/object.rs`, `kernel/src/mm/pageout.rs` | done |
| X25 | **The heap finds no slab while thousands of pages are free: fixed 2026-12-24.** `x86_64-kld-lowmem` stopped now and then, or crawled, while ZFS creates 2000 small files. Objects of 513 to 4096 bytes come from slabs of 4 or 8 pages in a row; with the kernel zone full and the user zone broken up (7,861 of 23,384 pages free, no run over 4), requests of 2,088 and 4,096 bytes found none, the page daemon saw no shortage, and `abyss_alloc_wait` went round for ever. Such a slab is now mapped from single pages when there is no block, as FreeBSD maps every one (`kmem_malloc`); a buffer that crosses a page in one is cut there for a device. The step went from 127-149 s to 5-23 s. `abyss.test.mapped_slabs` (test kernel) has every such slab mapped. The OptiPlex 3060 passed with that on in a release build: SSD, USB, network (`re`) and ZFS data intact. Left: that case took 655 to 916 s here, close to its 900 s | `sys/vm/src/slab.rs`, `kernel/src/mm/kmem.rs` | done |

### 12.3 Tooling and CI

| # | Item | Source | Size |
|---|---|---|---|
| T1 | Verify full CI on the v2 layout after the first `exit/*` tag: the hook skips `desktop/`-only changes; the `build` remote now points at the v2 bare repository | mem:v2-migration | S |
| T2 | Swift tests on the FreeBSD jail and Linux in CI; the jail and VM images stay outside the repository | MIGRATION-V2 §6 | S |
| T3 | `xtask` traps: plain `x86_64` and `aarch64` cases run kernel tests, `-kld` and `-shell` cases do not; a worktree needs `build/dist` copied from `main`; `/tmp` is memory-backed (use `~/.cache`) | memory notes | – |
| T4 | Rustup self-hosting toolchain (ADR-0031), manuals installation (MANUALS.md): status unclear | ROADMAP:1076 | M |

## 13. Not carried from ADE

Dropped on purpose; recorded so nobody re-harvests them.

- ADE's toolkit and shell internals (Aqua toolkit, theme layers and Trench, draw lists, golden scenes, `CurrentIPC`); Islands, Shoals; its session services
  and installer code (`anchor`, `abyss-jaild`, `jailkeeper`, `abyss-install`); the Swift-on-Linux VM harness; the Rust-port history; the phase narratives
  PHASE2 to PHASE16, STATUS and HANDOFF; fork build mechanics (`buildworld`, rebase discipline, submodule pins, `mac_priority` kmod, `hms`).
- Apps out of scope for the Jaguar bundle: Chess, iChat, Script Editor, Keychain Access, Classic, Inkwell, AirPort, NetInfo, ColorSync.
- **GPL-derived and kernel-module sources, never consulted**: `kmod/drm`, `kmod/drm-msm`, the LinuxKPI kmod ports, Linux msm bug patches. The Radxa Iris
  firmware port is out unless ruled (Q19).
- ADE's `ly` login and the Scoria install choice (withdrawn); ADE's "no XWayland" ruling (Otorongo's open question stands on its own).
- `docs/BUILDING.md` (cross-building the FreeBSD fork); keep only the Radxa boot-image notes if that board is revived.

## 14. A suggested order (a proposal, not a ruling)

1. **Rulings and housekeeping**: Q1 to Q30 are ruled (§1); do H1 to H5 and H10. Nothing else is blocked on code.
2. **Desktop on our kernel**, because it is the largest unknown: D1, D3 (with G12 on the X870E), D6, then D4 and D5. This tells whether the desktop and installer fit in Release 2.
3. **Installer** once Q1 to Q3 are answered: I1 to I9 in QEMU on both architectures, then I15 on hardware (Q20).
4. **ZFS closeout** (Z1 to Z4), then GELI (N4) and the encrypted layout, then updates (I10).
5. **Networking set** (N1 to N6) and the module exit (K1, K2).
6. **pkgbase** (P1 to P6).
7. **Machines**: X870E and Dell first (no owner dependency beyond Q20), board items when it comes back, Mac Pro and Radxa as the owner allows.
8. **RV64** only if Q7 keeps it; the board's late arrival makes QEMU work first.
9. **Phase-end gates** (V1) once, at the end, with B7 (P7).

Inside each step, take the largest gap first, not the quick wins.
