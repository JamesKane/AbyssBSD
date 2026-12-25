# Orange Pi 6 Plus GPU: Immortalis-G720

Status: reference

Facts and the power-on recipe for the Sky1 GPU, from bringing Linux's panthor driver to FreeBSD. AbyssBSD's driver is
described in [panthor](../../graphics/panthor.md).

## 1. Hardware

- Mali-G720-Immortalis, `GPU_ID` `0xc870` (arch 12.8), 10 shader cores (`shader_present 0x550555`), one L2, CSF. Arm's
  firmware `arm/mali/arch12.8/mali_csffw.bin` (interface v3.13) runs the command stream scheduler.
- ACPI `\_SB.GPU` (`CIXH5000`): resource 0 `0x15000000` (64 KB) is **CIX's RCSU, not the GPU**: only `0x218` and `0x304`
  (harvested cores; `0xf` = none) may be read. Resource 1 `0x15010000` (4.5 MB) is the GPU. Three level interrupts GSIV
  `0x10D`–`0x10F` (job, MMU, GPU); `_CCA` 1; `_DSD` names SCMI performance domain 0. No SMMU: the GPU has its own MMU.
- TF-A powers the GPU domain (SCMI power domain 21) and opens the interconnect to non-secure access: SCMI
  `POWER_STATE_SET` over SMC, function `0xc2000001`, shared memory `0x84380000`. Nothing answers at the registers before.
- Coherency: the DSDT says coherent, but CIX treats the GPU as non-coherent (the display reads DRAM without snooping):
  ACE-Lite on the bus, GPU mappings non-cacheable (no IOMMU), CPU write-combined. Cacheable GPU memory is no faster.
- ACPI-read values: L2 `0x8130306`, tiler `0x809`, mem `0x301`, MMU `0x2830`, AS `0xff`, CSF `0x4200412`.

## 2. Power-on sequence

In this order. **A GPU register read before all five hangs or faults the bus (SError), and the board needs a power
cycle.**

1. **Power domain:** SCMI `POWER_STATE_SET`, domain 21, over TF-A's SMC.
2. **Clocks:** SCMI `CLOCK_CONFIG_SET` enable for `gpu_top` (`0x1F`) and `gpu_core` (`0x20`), both off at boot. Not via
   the firmware's AML (`\_SB.PMMX.CLK*`: that agent answers NOT_FOUND for every clock). Use Linux's agent, ACPI
   `CIXHA006`: shared memory at the start of CIX mailbox 6 (`0x06590000`, `CIXHA004`), doorbell `+0x80` (`DB_ACK`), poll
   the channel-free bit; mailbox 7 (`0x065a0000`) carries the platform's messages. `CLOCK_ATTRIBUTES` confirms names and
   the enabled bit. (SCMI v2.0 `cix:cix`, protocols 0x13 perf, 0x14 clock.)
3. **Power resource:** `\_SB.GPUP.PPRS._ON`: RCSU `0x218` gets `0x1000 | 0xFFC` (bit 12 is what `_STA` reads as on), and
   the memories are repaired (`DMRP`).
4. **Reset:** controller `0x16000000`, active low: pulse `0x400` bit 6 (GPU) low; `0x800` bit 28 (GPU RCSU) is already
   high.
5. **Q-channel clock gating:** RCSU `0x218` bit 0.

## 3. DVFS

SCMI performance domain 0 (`gpu_core`): 72, 216, 350, 600, 800, 1000 MHz; firmware leaves it at 1000. Policy as Linux's
`simple_ondemand` (up 45, down 5, every 50 ms): idle 72 MHz, load 1000.

## 4. FreeBSD userland and performance

- panthor from Linux 7.0 works; 6.13's rendered single GL clients but faulted under sway. FreeBSD needed two LinuxKPI
  fixes: fault handlers were given `pgoff` 0, and interrupts ran in the network epoch, so a sleeping threaded handler
  panicked.
- FreeBSD's Mesa 26.2 package has `panthor_dri.so` (GLES 3.1); `panvk` needs the port's driver list extended.
- FreeBSD's scheduler placed work on the A520s: glmark2 jellyfish 800×600 under sway 711 FPS as placed, 2,600 FPS pinned
  to the big cores (`cpuset`). The rest is per-frame CPU work, unprofiled.
