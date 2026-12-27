# Radxa Dragon Q8B

Status: reference

Qualcomm SC8280XP (Snapdragon 8cx Gen 3): 4× Cortex-A78C (to 2.44 GHz) and 4× Cortex-X1C (to 3.0 GHz), Adreno 690, two
2.5 GbE ports. These are the hardware facts, hazards and recipes from a FreeBSD port of the board done in a sibling
project (freebsd-src branch `radxa-dragon-q8b`, drm-msm and vpu-kmod modules; not in this repository). AbyssBSD
boots it to a login from a USB stick ([firmware-acpi-boot.md §6](firmware-acpi-boot.md)). A Tier 2 board ([platforms.md §2](../platforms.md#2-reference-platforms)).

**Read [lessons.md](lessons.md) before touching it.**

## 1. Documents

| Document | Covers |
|---|---|
| [lessons.md](lessons.md) | What resets the SoC, debugging method, gotchas |
| [firmware-acpi-boot.md](firmware-acpi-boot.md) | UEFI, ACPI tables, boot media, console, recovery |
| [ethernet-tc956x.md](ethernet-tc956x.md) | Toshiba TC956x / XGMAC2 |
| [usb.md](usb.md) | xHCI on ACPI, USB-C orientation, DisplayPort alt mode |
| [power-thermal-idle.md](power-thermal-idle.md) | EPSS, TSENS, GPU devfreq, `_LPI`, fan, power profiles |
| [gpu-display.md](gpu-display.md) | Display, Adreno 690, clocks, SCM, SMMU |
| [npu.md](npu.md) | Compute DSP, FastRPC, QNN |
| [vpu.md](vpu.md) | Iris video codec |
| [dumps/](dumps/README.md) | ACPI, devicetree, Linux and FreeBSD ground truth |

## 2. Device facts

Wi-Fi/Bluetooth (M.2 E-key slot; PCIe root ports 5, 6) and camera (`camss@ac5a000`) have no hardware fitted.

### 2.1 RTC and I²C

- The clock is an **ST M41T11 at `0x68`** on QUP 1 SE 4 (`\_SB.IC13`, `0xa90000`), beside the MAC EEPROM at `0x50`. It has
  the DS1307's registers (century bits 0) and keeps UTC. UEFI `GetTime` is unsupported.
- ACPI's Time and Alarm Device `\_SB.IRTC` (`ACPI000E`) reads and sets it (`_GRT`, `_SRT`, years 2000 to 2099) through a
  `GenericSerialBus` region on `IC13`. AbyssBSD uses that: `geniiic` for the bus, `acpi_tad` for the clock. A second such
  device, `\_SB.PRTC`, is disabled (`_STA` 0) and works only through Windows' PEP.
- UEFI leaves the I²C engine's clocks on (GCC vote `0x52008`), the I²C protocol firmware loaded (`GENI_FW_REVISION_RO`
  `0x303`) and a 400 kHz bus (divider 2, SCL counters `0x00503018`). **I²C FIFO packing is MSB first** (`0xff` per byte);
  the UART's LSB-first `0x0f` bit-reverses every byte.
- MAC EEPROM cells `0x9e` and `0xa4` hold `88:12:4e:00:02:00` and `:01`.

### 2.2 SD card

`\_SB.SDC2` (`QCOM2466`, `0x8804000`): SDHCI 3.00 in an MSM v5 wrapper.

- ACPI gives the SDHCI block, host IRQ and card-detect GPIOs, not the wrapper's power IRQ. The wrapper posts bus-power and
  I/O-voltage requests in `PWRCTL_STATUS` (`+0x240`) after power-control, reset and host-control-2 writes and stalls
  until cleared (`+0x248`) and acknowledged (`+0x24c`): poll after those writes.
- UEFI leaves clocks (GCC `0x14004`, `0x14008`) and rails on at 3 V: no regulator control, no 1.8 V, no UHS.
- Card detect is TLMM GPIO 131, active low; its interrupt on both edges handles swaps. The switch closes before the card
  is fully seated: such a card is noticed but not identified, and has to be put in again.
- Capabilities `0x3629c8b2`: ADMA2 but no SDMA. **Forcing SDMA hangs the SoC at boot.** ADMA2 with 32-bit descriptors
  and a bounce buffer below 4 GB: 24 MB/s at 50 MHz × 4.
- UEFI puts SD's apps-SMMU stream `0x4e0` (SMR 2) in context bank 2 with translation off: DMA addresses are physical.

### 2.3 Audio

Linux's card: headset jack (WCD9380 on SoundWire, playback and mic) and three DP outputs, all through the ADSP (LPASS
macros, GPR and AudioReach). The DSDT's audio devices are the Windows reference design and say nothing useful. LinuxKPI
has no ALSA, so drivers are native. Path: sound ring mapped into the DSP through apps-SMMU stream `0xc01` (bank 7) → APM
graphs MultiMedia1 → RX_CODEC_DMA_RX_0 → RX macro (interpolators 0/1) → RX SoundWire → WCD9385 amps.

- Every address given to the DSP carries the stream ID's low 4 bits above bit 32 (`iova | 1 << 32`). **Without them the
  DSP's first memory access hangs the SoC with no SMMU fault.**
- The RX macro's interpolator paths must be on, or the DSP keeps every buffer until the graph stops.
- Codec registers are reached through the **TX** SoundWire link, on the VA macro's clock. Codec reset is TLMM GPIO 106,
  active low; UEFI leaves it in reset.
- AbyssBSD's driver of the sound hardware is `qcom_lpass0` (`platform/qualcomm/lpass`), a child of `qcom_spf0`. The
  platform description gives the ADSP the hardware's nine register windows and the reset pin, which go down to it. Its
  registers can be reached only once the DSP has granted the power and all four clocks. It lets the chip out of reset,
  starts both links and reads the chip's identity, `0x230217010d00` on the TX link and `0x240217010d00` on the RX link;
  `dev.qcom_lpass.0.state` says how far it got. On the board both answer at boot.
- Playback (`pcmN` on `qcom_lpass0`) works on the board, heard on headphones: left and right on their sides, clean, 30 s without the
  DSP running out of sound, and ten streams cut off after 0.3 s with one that plays after them. The driver makes the chip's settings over the TX link
  and reads two back, then adds the sound device. While a program plays, it keeps eight blocks of 5 ms with the DSP, and
  for a second more. The `vol` control is the DSP's volume, 0.6 dB a step. `dev.qcom_lpass.0.playback` says what plays,
  how often the DSP ran out of sound, and why a stream failed.
- On some starts the sound service refuses the first question whether it is ready, with error 1, and says yes a second
  later. The driver asks up to ten times.
- Five seconds after the last use both links and the four clocks stop; the two power votes stay. SPI 520, which the
  platform description gives the ADSP, then says that a plug went in or out. While the links run the driver looks at the
  jack once a second. `dev.qcom_lpass.0.{jack,links}` show both, and `devd` hears of a plug as from HD Audio (`SND`,
  `CONN`, `OUT`). On the board, plugs were noticed both
  ways, idle and during a tone, and three minutes of sound with every CPU busy did not run dry.
- The two graphs, with their numbers, are those of the `audioreach-topology` project's file for this board
  (`SC8280XP-Radxa-Dragon-Q8B.m4`, BSD-3-Clause, github.com/linux-msm/audioreach-topology). Container kinds are the
  older numbers: 2 for the stream, 3 for the device.
- Blocks must be whole milliseconds (multiples of 192 bytes) at 48 kHz 16-bit stereo, or a buzz appears at the block rate.
- Codec and SoundWire sequences were captured from Linux with kprobes on `qcom_swrm_cpu_reg_write` (all commands go
  through FIFO register 0x300) and `regmap_reg_write`. **Do not read the macros' regmaps in debugfs while unclocked: the
  bus hangs and the watchdog resets the board.**
- Jack detection: idle the codec with both SoundWire links clock-stopped (`ClockStopNow`), codec clocks released, LPASS
  core and codec votes held; mechanical detection wakes the TX link through GIC SPI 520 (GSI 552, not in ACPI), taken on
  its edge. While playing, read the jack each second.
- Open `qcom_pmic_glink`'s channel only after the ADSP announces its service: hammering it first made the ADSP stop
  answering on 1 boot in 3 or 4.

### 2.4 GLINK to the ADSP

SMEM at `0x80900000` (2 MB, version 12; not in FreeBSD's physical segments), TCSR mutex lock 3 at `0x1f40000`, IPCC at
`0x408000` (ACPI `IPCC` `QCOM06C2` gives only interrupts, SPI 229 first). The APPS–ADSP partition (host 2) items:
descriptor 478 (four words in a row: our ring's tail and head, then the DSP's ring's), our ring 479, the DSP's 480, 16 KB each. The DSP announces GLINK v1 (features 0x7); agree on 0x1 (intent
reuse). It opens `glink_ssr`, `IPCRTR`, `adsp_apps` (GPR), `fastrpcglink-apps-dsp`, `LOOPBACK_CTL_LPASS`,
`PMIC_RTR_ADSP_APPS`, `PMIC_LOGS_ADSP_APPS`, `RADXA_SVC_ADSP_APPS`. A QRTR HELLO on `IPCRTR` gets node 5 and eight
services, including 66 (service-registry notifier, says when the audio domain is up) and 43 (subsystem control).

AbyssBSD's drivers are `qcom_ipcc` (doorbells and SMEM, `platform/qualcomm/ipcc`; the platform description gives it the
three windows and makes the ADSP depend on it) and its user `qcom_glink0`, a child of `qcom_adsp0`
(`platform/qualcomm/glink`). It joins the link once the ADSP runs, acknowledges each announced channel, and opens the
ones a child asks for. `dev.qcom_glink.0.channels` lists them.

Its child `qcom_spf0` (`platform/qualcomm/spf`) opens `IPCRTR`, greets the router, and asks service 66 about the domain
`msm/adsp/audio_pd`. Once that is up it opens `adsp_apps` and asks the sound service whether it is ready. It sends
nothing else by itself, but for one check of the memory it shares with the DSP: it maps a page and has the DSP stop the
graphs of an empty list there. The DSP refuses that (error 2) and writes the error into the page, which shows that it
both read and wrote it. `dev.qcom_spf.0.state` says how far it got, `dev.qcom_spf.0.memory` what the check found, and
`dev.qcom_spf.0.services` what the router announced. On the board the DSP reaches it.
On the board it is `ready` at boot. The DSP is node 5, and its registry is 66, instance `0x4a01`, port 3; the others
are 769, 43, 15 (three times), 51 and 24. The registry takes the domain's name as the value itself, with no length
inside it.

The commands on `adsp_apps` are published by Qualcomm (<https://github.com/AudioReach>, BSD-3-Clause): `gpr_packet.h`,
`apm_api.h`, `prm_api.h`, `audio_hw_clk_api.h` and the headers of each module. They come before the clean-room chapter
05, which differs from them: the header has 24 bytes, not 20; the power blocks are 1 (digital blocks) and 2 (codec), not
100 and 101; the playback block's clocks from the recording block are `0x312` and `0x313`, not `0x307` and `0x308`,
which are the voice block's.

### 2.5 TLMM GPIO

`\_SB.GIO0` (`QCOM060C`, `0xf100000`), 228 pins; SoC ID from `\_SB.SOID` = 449. AbyssBSD's driver is `drivers/gpio/tlmm`.

- The DSDT's GPIO consumers are Qualcomm's reference design (`PSUB` "QRD08280"): applying them at attach would turn USB-C
  pins into outputs, so ignore configuration until the bus has attached.
- **Pins 74–79, 83–86, 125–126, 128–129 belong to the secure world** and must not be offered.
- Pin interrupts come through summary SPI 208, for pins in the GPIO function only; firmware leaves every pin's interrupt
  disabled and routed nowhere (`intr_cfg` 0xe2, target 7). The `_AEI` entries are the reference design's (pin 2 is in a
  peripheral function: refuse it). No PDC, so no wake from sleep.
- `ACPI_BUS_MAP_INTR` takes FreeBSD's `INTR_TRIGGER_*`/`INTR_POLARITY_*`, not ACPI's constants (`ACPI_ACTIVE_HIGH` is 0,
  which reads as "conform" and the GIC refuses it).

## 3. ACPI and the hardware around it

Clocks and power go through PEP (Windows only), so native drivers must do them, keyed on PEP0's `_HID QCOM0617`. The
libraries the GPU needs (`gpucc`, SCM, command DB, SMMU) are called by the driver, not attached to the ACPI GPU device.
ACPI is used, not devicetree, because a stock FreeBSD kernel boots fully under it.

## 4. Swift on aarch64 FreeBSD

Recipe for FreeBSD's `lang/swift6` on this board (6.3.3 from a community 6.3.2 aarch64 seed,
github.com/networkextension/swift-freebsd `v0.4.2-6.3.2`; also needs `libuuid`):

- Since 6.3 the stdlib uses macros, so a host Swift is needed (`--bootstrapping hosttools`); run LLVM and Swift links two at
  a time on 16 GB.
- `bsd.cpu.mk` adds `-Wl,--fix-cortex-a53-843419`, which `swiftc` rejects: use `-Xlinker`.
- Carry the `Mutex` deadlock fix (upstream PR 90143); 18 file-list entries are amd64 only; the community seed has only the
  legacy driver; swift-testing's `@Test` does not work (no `libTestingMacros.so`, on amd64 either).
- About 5.5 h on the board. See [swift.md](../../system/swift.md).
