# Q8B: GPU and display

Status: reference

The FreeBSD stack that ran on this board: Mesa freedreno/Turnip → patched libdrm → `msm.ko` (Linux's msm, card1,
renderD128) and `msmfb` (display, card0) over LinuxKPI and drm-kmod, on BSD libraries for clocks, SCM, command DB and SMMU.
wlroots renders on msm's GPU into msmfb dumb buffers (PRIME), scanned out directly. AbyssBSD has no driver yet; see
[graphics overview](../../graphics/overview.md). The msm port is GPL and kept out of the BSD tree.

## 1. Display pipeline left by UEFI

UEFI scans out the framebuffer at `0xc6200000` (1920×1080 XRGB, stride 7680): SSPP VIG2 → LM2 → CTL2 → INTF6 → DP2 →
Chrontel CH7218A → HDMI (no I²C control of the CH7218A from the host).

Offsets from MDSS `0xae00000` (ACPI `GPU0` resource 0, 2 MB): MDP `+0x1000`, and from it SSPP VIG2 `+0x8000`, LM2
`+0x46000`, CTL2 `+0x17000`, INTF6 `+0x3a000`. DP2 controller `+0x9a000` (AHB `+0`, AUX `+0x200`, link `+0x400`, P0
`+0x1000`); PHY TX `+0xc2200`, `+0xc2600`; DPTX2 pixel RCG in dispcc0 `+0x102208`.

- MDSS interrupt is ACPI irq 0 (GSIV 115). `MDSS_HW_INTR_STATUS` bit 14 = DP2 hotplug; MDP interrupt bit 17 = INTF6 vsync.
- Display SMMU streams are in bypass and SSPP addresses are 32-bit: scan-out buffers are contiguous, below 4 GB,
  write-combining. Reserve a pool at boot (64 MB); low memory fragments.
- **Stray pixels** from a non-snooping GPU: make dumb buffers write-combining in both the kernel vmap and the user mmap.

## 2. Native KMS (msmfb)

What `msm` does of this: it reads the pipeline firmware left running (`qcom_dpu::adopt`) and goes on with it, in
firmware's mode. The mode comes from the DisplayPort controller's registers and its rate from counted frame interrupts.
The monitor's EDID is read once at attach. A flip is the three writes below; the frame interrupt (bit 17 for INTF6) completes it once the flush bit has cleared.
Scan-out buffers are runs of consecutive frames below 4 GiB from the page allocator, taken when a buffer is made
(blocks of up to 16 MiB; no pool is reserved), write-combined in every mapping. Firmware's framebuffer is shown again
when the last program closes the card, at a panic and at detach. The rest of this section is not built.

Where the board differs from `specs/qcom-mdss-dpu` (read on 2026-12-31, firmware's 1680x1050):

- `HW_VERSION` reads `0x80000000`.
- The display processor's interrupt enable is at `+0x10` and its status at `+0x14` (firmware leaves 0 and `0x20400`).
- The DisplayPort controller's mode registers are four bytes up: totals `+0x41c` (`0x044108c0`), start from sync `+0x420`
  (`0x00240118`), pulse widths `+0x424` (`0x000680b0`), picture `+0x428` (`0x041a0690`).
- Firmware's control path names no mixer in `CTL_LAYER_ACTIVE`-style registers (`+0xe4`, `+0xe8` read 0); the pipe is in
  `CTL_FETCH_PIPE_ACTIVE` (`+0xfc` = `0x40000`) and the mixer's stage register (`+0x8` = `0x01000140` for LM2).
- The pipe's format reads `0x000237ff` (bit 8 set) for firmware's four-byte framebuffer.
- The side channel's registers are sixteen bytes up: control `+0x230` (firmware leaves `0x11`), data `+0x234`,
  transfer control `+0x238`, timeout `+0x23c` (`0x4b00`), limits `+0x240` (`0x4444`), status `+0x244`. The reference
  timer is at `+0x218` (`0x10013`) and the event times at `+0x21c` and `+0x220`.
- Bit 3 of `DP_INTR_STATUS` is raised for every message that went well, native or I2C. Received bytes are numbered from 0,
  after one stale read.
- An I2C message completes only with "no stop" (bit 11) beside the I2C bit (bit 8): the offset write and every read are
  sent so, and one last read without it ends the transfer and raises bit 6, which is ignored. The monitor's EDID reads
  so (`qcom_dpu::aux`); the sink's first sixteen bytes read `12 14 c4 81 01 14 01 c1 22 0f 06 00 1c 00 84 00`.

Takes over UEFI's pipeline rather than porting DPU/DP drivers.

- **Flip:** write `SSPP_SRC0_ADDR`/`YSTRIDE0` and `CTL_FLUSH` bit 2; effective at vsync, when the bit clears.
- **Sink:** polled AUX transfers (msm's `dp_aux.c` sequence) with AUX interrupts masked read DPCD and EDID; a failed
  transfer resets the AUX block and retries.
- **Hotplug:** HPD events (mask `0xf` at AUX `+0x0c`); the CH7218A holds HPD high and reports the HDMI monitor with IRQ_HPD
  and the sink count.
- **Link training on reconnect:** TPS1, then TPS4/3/2, swing and pre-emphasis from Linux's `phy-qcom-edp.c` DP tables (PHY
  `DRV_LVL` `+0x14`, `EMP_POST1` `+0x04`); settles at swing 2, pre-emphasis 1.
- **Modes:** EDID modes a single layer mixer (≤2560 wide) and the link carry; interlaced and odd horizontal timings rejected
  (2-pixel wide bus). Mode change, in order: push idle and wait `IDLE_PATTERN_SENT` (stream still running); stop INTF
  timing and wait out vsync; main link off; program pixel RCG M/N/D, stream timing, MSA, TU, SSPP/LM sizes, INTF timing;
  reset, enable and train link, send video; flush CTL (`CTL_INTF_FLUSH` bit 6 + `CTL_FLUSH` bits 2, 8, 17, 31), restart
  INTF. **Do not software-reset the DP controller** (wipes UEFI's AUX, HPD and lane setup). Save UEFI's registers at probe
  and restore them on master drop and detach.
- **DPMS:** push idle, INTF off, link off; reactivate by reset, train, restart INTF.
- **UEFI's link:** 4 lanes HBR3, enhanced framing, 8 bpc RGB, CEA 1080p60, wide bus. The CH7218A's DPCD advertises 5.4 Gb/s
  but locks at HBR3. UEFI's TU (33, valid 5) and MSA Mvid/Nvid differ from Linux's; both work. Pixel RCG runs at half the
  pixel clock from 1350 MHz (1080p M/N 11/200).
- Not done: PHY/link-rate changes, cursor/overlay planes, scaling, DSC, YUV 4:2:0, other DP outputs, takeover when UEFI left
  the display off, MDP clock/bandwidth votes above UEFI's.

## 3. Adreno 690

- GPU `0x3D00000` (chip ID `0xffff06090000`, 4 MB GMEM); GMU `0x3D6A000`. Older register descriptions count GMU registers
  in words from the GPU's base (physical = `0x3d00000 + offset*4`), newer ones in bytes from the GMU's.
- Firmware: `qcom/a660_sqe.fw`, `qcom/a660_gmu.bin`, zap shader `qcom/sc8280xp/LENOVO/21BX/qcdxkmsuc8280.mbn` into
  `gpu-mem` `0x8bf00000`.
- ACPI `GPU0` (`QCOM0636`) memory resources: 0 MDSS `AE00000`, 2 GPU `3D00000`, 3 GMU `3D60000` (**contains** 6, so use 3 plus an
  offset), 4 GMU PDC `B290000`, 6 GPU CC `3D90000`, 7 RSCC `3DE0000`, 9 the video codec `AA00000`. Its six interrupts are
  GSIV 115 (MDSS), 885, 878, 332 (the GPU), 333, 206 (the video codec). The GMU's two, GSIV 336 and 337, are in no table.
- **Fully off at boot:** CX and GX GDSCs collapsed, PLLs off.

### 3.1 Clocks and power (SC8280XP)

1. GCC `0x52000` bits 15, 16 (GPLL0, GPLL0/2 to GPU CC), `gpu_cfg_ahb` `0x71004`, `ddrss_gpu_axi` `0x7115c`.
2. CX GDSC `0x106c`: clear SW_COLLAPSE, poll hw_ctrl `0x1540` bit 31, set RETAIN_FF (bit 11).
3. RCGs: gmu `0x1120` cfg `0x602` (200 MHz), hub `0x117c` cfg `0x505`.
4. Branch clocks; `gcc_gpu_memnoc_gfx` `0x71010` **only after** the GDSC is up, else CLK_OFF sticks.
5. GPU SMMU also needs `gcc_gpu_snoc_dvm` (`0x171020` bit 0).

GX is collapsed through the GMU. CX stays on while loaded (the SMMU is in CX, so a real collapse needs SMMU state restored).

After that sequence, as AbyssBSD's `msm` ran it (2026-12-31): CX GDSC `0xf8282800`, its status `0x80001fe0`, the GMU clock branch
`0x00006221`; GPU SMMU `sCR0` `0x00240406`, `ID0` `0x4c017e09` (9 stream matches), `ID1` `0x30000007` (7 banks), `ID2` `0x00005511`.
Its context banks are at `+0x10000` (16 global pages), and the hypervisor accepts the bank and stream values of the
specification's chapter 01 §4 (three rounds of programming and reset, 2026-12-31). `sCR0` read `0x00200406` on a later boot.

The GMU as AbyssBSD's `msm` starts it (2026-12-31, `qcom/a660_gmu.bin` from linux-firmware): version word `0x3001000a`
(3.1.10), so it reports its start as `(FW_INIT_RESULT & 0x1ff) == 0x100`; it answers the four start messages and the
frequency request for level 8, and a prepare-slumber stop, three times over. The Command DB at `0x80860000` can be mapped
by a driver, and gives the rail levels and bus addresses of the specification. The board's ACPI code has two 32-byte
regions inside the GPU's registers (`0x3D23000`, `0x3D24000`), so that window is mapped as shared with firmware.

The 3D core as `msm` starts it (2026-12-31, `qcom/a660_sqe.fw` and the ThinkPad X13s's zap shader from linux-firmware):
the firmware map reserves the zap shader's memory (`0x8BF00000`, `0x2000`), the secure world has the call that opens the
SMMU's table base (`0x42000C1B`) and answers it with success, and authenticates the image as peripheral 13. Later starts
on the same boot need only the packet that leaves secure mode. The two writes to core words `0x930A` and `0x930B` that the
specification questions are not made, and the core runs without them. An empty submission takes about 1,740 cycles of
the command processor and 2.5 µs. The core's interrupt (GSIV 332) is the device's interrupt 3.

### 3.2 Secure world, command DB, SMMU

- SCM: ACPI `QCOM04DD`, SMC64, interrupted/resume protocol, EBUSY retry, extended-arguments page below 4 GB.
  `PAS_IS_SUPPORTED` answers 0 for every ID; do not rely on it. `set_gpu_smmu_aperture` enables per-process page tables.
- Command DB: AOP message RAM dictionary at `0xc3f000c` gives `{0x80860000, 0x13f0}`, 160 entries; `gfx.lvl` `0x30050`,
  levels 0 64 128 192 224 256 320 384 416.
- SMMU (MMU-500): GPU SMMU `0x3DA0000`, 4K pages, 9 SMRs, 7 banks, NUMS2CB=0. Attach passively (it may be unpowered). Apps
  SMMU `0x15000000`: **leave UEFI's 9 stream matches (display, USB, SD, UFS) alone** ([IOMMU](../../drivers/iommu.md) §8.2).
- **Stream IDs exactly as Linux:** GPU `(0, 0xc00)`, `(1, 0xc00)`; GMU `(5, 0xc00)` ([lessons.md](lessons.md)).
- The GMU's PTEs need privileged mappings: EL0-writable pages are PXN and the GMU fetches privileged (FSR `0x8` at
  `0x4000`).
- Per-process tables: bank 0 split, TTBR1 kernel, TTBR0 per process via `CP_SMMU_TABLE_UPDATE`; the hypervisor accepts it.
- Context bank IRQ n = bank n in IORT order (GSIV `0x2C8-0x2D0`, `0x2DF`, edge); report, clear FSR, terminate.

## 4. Porting facts

LinuxKPI needed: `devm_ioremap`, `memcpy_toio`/`fromio`/`memset_io` (plain memcpy faults on Device memory), `vmap` prot,
write-combine as non-cacheable on arm64, per-entry `dma_map_sg`, platform bus/component/runtime PM, no hrtimer drain under
a spinlock (60 ms/frame under WITNESS), autosuspend. `CONFIG_ARCH_QCOM` must be set or zap loading returns `-EINVAL`.

libdrm: `drmGetMinorNameForFD` must not return nodes that do not exist; platform devices need `drmGetDevice2`; match nodes
by bus ID (`dev.drm.N.busid`), not `cardN` ↔ `renderD(128+N)`. Mesa 26.2.2: freedreno (mesa-libs) and Turnip (mesa-dri) with
`ENODATA`→`ENOATTR` and `fd_gettid()` patches. `vulkaninfo` aborts on `VK_KHR_display` (the msm node has no KMS).

Performance: vkmark 1080p 5446 (Linux 7.0 on the same board 4716), glmark2 1080p "heavy" 2473, glmark2-es2 offscreen
800×600 6963. DDR bandwidth voting does not limit.

Known upstream Linux bug: `recover_worker` skips recovery when the hung submit was the only one.
