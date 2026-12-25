# Orange Pi 6 Plus: hardware and FreeBSD bring-up notes

Status: reference

The Orange Pi 6 Plus (CIX "Phecda" reference design for the P1, CD8180 "Sky1"; also in the Radxa Orion O6): what its
firmware and hardware do, learned by bringing up FreeBSD 16-CURRENT on it in a sibling project. That code is not in this
repository. AbyssBSD's own board facts and rules are in [platforms.md §4](../platforms.md#4-orange-pi-6-plus-cix-p1--sky1).
See also [gpu.md](gpu.md), [npu.md](npu.md), [vpu.md](vpu.md) and the Radxa [lessons](../radxa-dragon-q8b/lessons.md),
which apply here too.

## 1. Rules

- **Read before experimenting.** Linux on the board is ground truth; diff registers (debugfs, `/dev/mem` under Linux
  only) against it.
- **Never read `/dev/mem` under FreeBSD** (it panics). Ask before using the board; never write the Crucial NVMe (see
  [platforms.md §4.1](../platforms.md#41-rules)).
- **Nothing special:** stock kernel, empty `loader.conf` is the goal; a board setting is a driver bug.
- **Stream the logs.** Without a serial console there is no record.

## 2. Firmware

UEFI 1.3, ACPI only (no devicetree), written for an OS: power domains are ACPI power resources (`_PR0`/`_PR3`), clocks
are AML methods calling SCMI, CPU performance is `_CPC`, idle is `_LPI`. CIX's private devices (`CIXHxxxx`) carry
devicetree-style `_DSD` properties. No vendor hypervisor (Linux runs KVM), so EL2 is the OS's and nothing polices SMMU
writes. Tables: APIC, GTDT, IORT, MCFG, PCCT, PPTT, SDEI, DBG2, CSRT, DSDT, two SSDTs; no SPCR. The DSDT names
`I2C0.UXC0`–`UXC3` (USB-C controllers) that do not exist.

**Memory carveouts that are not reserved:** `\_SB.REST`'s `RSVL` lists no-map pools (`0xd0000000` 7 MB audio DMA,
`0xd0700000` 7 MB HDA, `0xcde08000` 1 MB DSP), but the EFI map hands them out as free memory. CIX's kernel reserves them
(and the DSP's 32 MB at `0xce000000`) only under `acpi=force`, from a compiled-in table. Nothing writes there unless a
driver puts it to use.

## 3. Devices

| Area | Hardware and ACPI | Notes and hazards |
|---|---|---|
| CPUs | 12 cores, PSCI 1.1 (SMC), PPTT; 6 frequency domains of 2 cores | FreeBSD needed the hmp(4) scheduler stack for big/little placement |
| Interrupts | GICv3 + ITS (GICv4.1), 512 SPIs; erratum 2941627 (Linux works around it) | Unexamined under FreeBSD |
| Idle | `_LPI`: LPI-0 standby, LPI-1 core off (360 µs), LPI-2 cluster off (500 µs); PSCI `0x10000` and `0x1010000` | The firmware leaves the context-lost flag clear: read the PSCI state type bit. UEFI enters at EL2 with VHE and SVE: the resume path restores SVE vector length and `VTCR_EL2` and allows VHE. Core timers stop in both states, so a broadcast timer is needed: CIX GPT (`CIXH1007`, 25 MHz), interrupt on CPU 0, which stays in WFI. Idle cores then spend 83–100% powered down |
| CPU frequency | `_CPC`: desired performance a 32-bit SystemMemory register (SCMI fastchannel, e.g. `0x659009c`), counters FFixedHW (AMU), performance 2520–8192 for 800–2600 MHz | Domains CPUs 0-1, 2-5, 6-7, 8-9, 10-11. The firmware rounds requests up to its operating points (below) |
| Thermal | 13 ACPI zones (`_TMP`), about 42 °C idle, passive 85 °C, critical 98 °C | `_PSL` names the domain each zone cools: `TZB1` CPUs 0-1, `TZM0` 6-7, `TZM1` 8-9, `TZB0` 10-11; the little cluster has no zone; video zones name no CPU. Zones' `_SCP` are empty: the fan is not the OS's |
| Watchdog | GTDT SBSA generic, architecture version 1; refresh frame `0x16008000`, control `0x16003000` | **Writing the refresh frame does not refresh it; refresh through `WOR`.** A driver using the frame (Linux's) would reset the board once armed |
| IOMMU | SMMUv3 `0xb010000` (PCIe), `0xb1b0000` (DPU0/1, NPU, AEU0...); IORT RMRs | Map DMA as Normal memory by the device's coherency (write-back if coherent, non-cacheable if not): Device mappings made the NPU ten times slower. Coherent SMMUs walk tables cacheably. Linux reports an event-queue interrupt storm on this board (fix at github.com/ErcinDedeoglu/orangepi-6plus-cix-sky1-smmu-fix) |
| PCIe | ECAM, 3 `PNP0A08` root ports (CIX `1f6c:0001`) | Generic ECAM host |
| NVMe | Micron 2550 (`1344:5416`) | Host memory buffer; relaxed ordering off behind the SMMU |
| Ethernet ×2 | RTL8126 (`10ec:8126`) | |
| USB | 10 xHCI hosts (`XHC0`–`XHC5`, `USB0`–`USB3`) the firmware puts in host mode as `PNP0D10`; Cadence dual-role (`CIXH2030/2031`, PHYs `CIXH2033`) behind | No device mode. USB-C DP alt mode goes through `CIXH2033` |
| USB-C PD | RTS5453H (`CIXH200D`) on I²C | |
| UART | 4 SBSA UARTs `ARMH0011` (`0x40b0000`...`0x40d0000`); DBG2 names COM2 at `0x40d0000`; no SPCR | Debug header: 10-pin, 3.3 V, UART2 pin 1 TX, 3 RX, 5 GND; UART4 (power firmware log), UART5 (secure element), UART6 (POST codes) share it |
| GPIO, I²C, pins | Cadence GPIO (`CIXH1002/1003`), Cadence I²C ×7 (`CIXH200B`), pinctrl (`CIXHA016/017`) | I²C needs a receive state machine as Linux's; writes beyond the FIFO untested |
| SPI | Cadence SPI (`CIXH2001`): SPI0 on the 40-pin header, 2 chip selects, devices `TP3` (CS0), `TP4` (CS1) as `SPT0002`, 500 kHz mode 0; SPI1 disabled; pins muxed by firmware | Same IP as Zynq's SPI; 200 MHz reference, divider 4–256 (781 kHz–50 MHz), 8-deep FIFO, four modes. FreeBSD's `acpi_spibus` had to be fixed: every ACPI child got chip select 0, and a reloaded controller found no children |
| Clocks, resets, power | SCMI over mailbox (`CIXHA006`, `CIXHA001` ×6, PCCT type 2 at `0x83bf1280`), clocks `CIXHA010`, resets `CIXHA020/021`, PDC `CIXHA019` | TF-A serves power domains; resets through the reset registers |
| RTC | RX8900 on I2C | See [platforms.md §4.2](../platforms.md#42-facts) |
| Display | Linlon DP ×5 (`CIXH5010`) + Trilinear DPTX (`CIXH502F`), eDP; monitor on DP-4 (behind a PS185 to HDMI, no EDID there, Linux neither) | UEFI hands over a GOP framebuffer 1920×1080 at `0x84800000` |
| GPU | Immortalis-G720 MC10 (`CIXH5000`) | [gpu.md](gpu.md) |
| Audio | HDA `CIXH6020` at `0x70c0000`, Realtek ALC269VC; I2S ×4, DSP `CIXH6000` | Recording and jack sense untested; the codec was lost on a few warm boots |
| Video codec | `CIXH3010` Arm Linlon v5276, 4 cores | [vpu.md](vpu.md) |
| NPU | Zhouyi X2 (`CIXH4000`, `CIXH4010` ×3), 30 TOPS | [npu.md](npu.md) |
| Other | TPM (`MSFT0101`, SPI0 CS0) **not fitted** (the header's `TP3` claims the chip select; a TIS read returns `ff`); OP-TEE (`CIXHA022`), DMA-350 (`CIXH1006`, `CIXHA014`), PWM (`CIXH2011`, only PWM0 on, the eDP backlight's) | |

CPU operating points (MHz):

| Domain | Points |
|---|---|
| 0-1 (A720) | 800, 1200, 1500, 1900, 2000, 2100, 2200, 2500, 2600 |
| 10-11 (A720) | 800, 1200, 1500, 1900, 2000, 2100, 2200, 2400, 2500 |
| 2-5 (A520) | 800, 1800 |

The firmware exposes twelve SCMI performance domains: CPU clusters (`lit0`, `mid0`/`mid1`, `big0`/`big1`, `dsu0`; driven
through ACPI CPPC), the GPU's two, NPU, VPU, CI-700 interconnect, media hub.

## 4. Notes from FreeBSD

- UEFI `GetTime` works from the first boot; 13 thermal zones, three ECAM hosts, ten xHCI, the four PL011s attach with a
  stock kernel.
- DHCP did not update `/etc/resolv.conf` on a fresh install (no `resolvconf` signature): `resolvconf -u` fixes it.
- The sibling project's kernel work (freebsd-src branch `orangepi-6-plus`) and drivers (`drm-komeda-kmod`,
  `drm-panthor-kmod`, `aipu-kmod`, `aipu-umd`, `vpu-kmod`, under `github.com/JamesKane/`) are reference only; AbyssBSD's
  drivers are written from its specifications.
- Linux-side references: github.com/visorcraft/orange-pi-6-plus-gpu (GPU bring-up through SCMI and panthor).
