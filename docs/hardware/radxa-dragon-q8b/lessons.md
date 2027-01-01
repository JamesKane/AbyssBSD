# Q8B: lessons, hazards and gotchas

Status: reference

**Read this before touching the board.** Each hazard cost power cycles to learn.

## 1. Things that reset the SoC

Qualcomm's hypervisor (EL2) polices SMMU programming. A violation resets the SoC at once: display off, fan stops, **no
crash dump**.

- **Writing CBAR with TYPE=0 (stage 2), even writing back the 0 it held.** Only write CBAR with type 1, as Linux does:
  `0x0001f300` (stage 1 translation, stage 2 bypass, BPSHCFG NSH, MEMATTR WB). For unused banks only clear SCTLR.
- **SMR ID/mask pairs other than Linux's.** The pairs are checked exactly: id 0 mask `0xc01` (streams 0 and 1 together)
  resets; routing every IORT stream ID (including the `0x2` family) resets; `<0 0xc00>` and `<1 0xc00>` separately are
  fine. No automatic packing.
- **A GMU mask of `0x400` instead of `0xc00`** leaves streams `0x805`/`0xc05` unmatched: a global fault (`sCR0` USFCFG=1,
  GFIE=1), reset the instant the GMU leaves reset.
- **Dumping a clock controller's registers under Linux** (`/sys/kernel/debug/regmap/<c>/registers`, even through `grep`).
  Regmap's debugfs bypasses runtime PM: the video clock controller is in MMCX, on only while the codec runs. `clk_summary`
  is safe. The same holds for drivers: vote the domain on before touching a clock controller.
- **The video clock controller read with only the rails voted.** With `mx.lvl` at 256 and `mmcx.lvl` at 384, both
  answered by the power manager, the first read of the controller (`0x0ABF0E58`) reset the SoC (`PM: Reset by PSHOLD`).
  Its register bus has two clocks in the global clock controller, which firmware leaves off: set bit 0 of
  `0x128004` and `0x128028` first ([vpu.md](vpu.md)). Other multimedia blocks have such a pair too.

- **A CPU access to a physical address with nothing behind it**, such as a PCI address used without its bridge's
  translation. The firmware then reports `PM: Reset by PSHOLD`.
- **Taking the power of a block whose firmware the secure world has loaded**, without the secure world's shutdown call
  first: the video codec's domains and clocks switched off after PAS 9 had started its image reset the machine at the
  next restart. Left powered and untouched, it restarts cleanly.

After such a reset the firmware can stop in its crash-dump mode: a dark screen, and `usb: qusb_dci_platform` as the last
line on serial. Only holding the power button gets it out.

## 2. Things that panic or hang

- `read(2)` on `/dev/mem` for the framebuffer panics arm64 (`pmap_map_io_transient`); `mmap` it read-only.
- **PAS `shutdown` of a running DSP hangs the SoC.** Linux first raises SMEM "stop" and waits for the stop-ack interrupt.
  A DSP only `init_image`d can be shut down safely. An ADSP driver must refuse to detach while it runs.
- **Unloading msm within about 500 ms of a submit hard-hangs the board** (fan stops, no dump): the hangcheck callout was
  never drained.
- `cpu_get_pcpu()` on the cpu device itself panics ([power](power-thermal-idle.md#1-cpu-frequency-epss)).
- x18 is the pcpu pointer and must be restored after PSCI resume before any C code.
- iflib TSO: `isc_tso_maxsize` without the VLAN header hits an `MPASS`.
- LinuxKPI: `devres_alloc` must zero; a platform IRQ lookup under a shared bus lock self-deadlocks in probe.

## 3. Display pitfalls

- **Follow Linux's teardown order exactly:** push the DP idle pattern before stopping the INTF timing engine (bridge
  disable before encoder). In the other order the controller waits for a frame end that never comes and training patterns
  never start; it looks like a sparse-stream problem at HBR3, which it is not.
- The monitor may lag a test: tell the watcher first, hold each mode several seconds.
- Capturing scan-out through a cacheable mmap needs a cache clean and invalidate first.

## 4. Board hygiene

- **Never untar third-party archives over `/`:** directory entries carry owners, and one re-owned `/usr` and
  `/usr/local/lib`, which `ldconfig` then ignores at boot. Use `tar --no-same-owner` in a stage directory and check the
  entries first.
- After `nextboot -k`, do not rename the booted kernel's directory before rebooting (`kern.module_path` still names it).
- `pkg lock` patched graphics packages before installing from FreeBSD repositories.
- Crash dumps: `dumpdev` on swap; `dmesg -M` fails on the vmcore, use `strings vmcore | grep -A40 panic:`; kgdb needs PAC
  bits stripped.
- SU+J loses files written just before a panic: `sync` after copying modules.

## 5. Method

- **Read before experimenting.** On a hang, list every asynchronous source on the failing path (timers, callouts, tasks,
  IRQs) and compare how Linux and LinuxKPI/drm-kmod tear each down. Design a board test so one run confirms the hypothesis.
- Linux on the same board is ground truth: register diffs found the USB bug in minutes after a day of hypotheses.
- Stream `dmesg` over ssh: logs on disk do not survive a power cut.
- A watchdog script that reloads a known-good module then reboots makes risky tests self-recovering.
- Validate LinuxKPI changes on amd64 too.
- After a `__FreeBSD_version` bump deploy the whole kernel and all modules. devd reloads msm right after `kldunload`.
