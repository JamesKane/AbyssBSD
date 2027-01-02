# Supported hardware

Status: reference

What AbyssBSD is known to run on, and how that is known. [platforms.md](platforms.md) has the driver matrix, board
details and what is planned; its status column is about each driver's maturity, this list says only what has been seen
to work, and on what.

## 1. Requirements and evidence

A machine needs 64-bit UEFI (EFI 1.10 or later on x86) with a framebuffer, and ACPI
([platforms.md §1](platforms.md#1-platform-requirements)). x86 processors need x86-64-v2; Arm processors need
Armv8.1-A and a GICv3. Machines that offer only a device tree are not supported.

Evidence is one of:

- **CI:** a boot case of `cargo xtask test --tier boot`.
- **Machine, date:** run on that physical machine, last seen working then. These are not rerun on every change.
- **Probe report, machine, date** (designed, not built): the live medium's hardware probe will record what works (boot
  path, modules bound, display, input, disks, network, audio) in `tests/corpus/<machine>/`, and every row will cite
  one. Until the probe exists, rows keep "machine, date" evidence.

## 2. Machines

| Machine | State | Evidence |
|---|---|---|
| QEMU `q35` with OVMF (x86) | Supported | CI: `x86_64`, `x86_64-shell`, `x86_64-multiuser`, `x86_64-net` |
| bhyve with UEFI (x86) | Supported | CI: the `x86_64-bhyve*` cases |
| QEMU `virt` with edk2 (Arm; QEMU 11 or later for the tests) | Supported | CI: `aarch64`, `aarch64-shell`, `aarch64-multiuser`, `aarch64-net`, `aarch64-el2`, `aarch64-smmu` |
| QEMU `virt` with edk2 (RISC-V) | Partly | Boot cases `riscv64`, `riscv64-sv39`, `riscv64-multiuser`, `riscv64-multiuser-sv39`, `riscv64-net`, `riscv64-zfsroot`, 2026-12-26. No packages, installer or desktop |
| Ryzen 9 7900X, Gigabyte X870E AORUS ELITE WIFI7 | Supported | Installed on an NVMe; performance suites, 2026-12-07; graphical installer from a stick with UFS, ZFS and encrypted ZFS, 2026-12-21; 2026-12-24: all 24 CPUs, network, glmark2 |
| Orange Pi 6 Plus (CIX P1) | Supported | Installed on an NVMe; performance suites, November 2026; kyua, 2026-12-03; the Otorongo desktop, 2026-12-20; 2026-12-24: every device, the GPU, Sway; 2026-12-28: interrupts moved under load, `devctl suspend` and `resume` of `hdac`, `xhci`, `rge` and `nvme` (its root disk). No reset of a PCI Express link: the root port does not survive it |
| Core i7-12700KF, MSI PRO Z690-A | Partly | Boots from a SATA SSD with the network up, 2026-12-26. Not part of any suite. Its Radeon RX 6750 XT runs Sway on a DisplayPort monitor, up to 2560x1440 at 144 Hz, with sound; the front headphone jack plays |
| Dell OptiPlex 3060 | Partly | Installed on its SATA SSD, 2026-12-28. Network, graphics, processor clock, temperature sensor, SMBus, TPM; interrupts moved under load; `devctl suspend` and `resume` of `hdac`, `xhci`, `re` and `ahci` (its root disk), and a reset of the link above `re` |
| Ryzen 7 9700X, ASRock B650E Taichi Lite | Not verified | Surveyed from Linux only |
| Mac Pro (Late 2013) | Partly | Runs from a USB disk: network, the fan policy, 30 minutes of full processor load in the open, Sway on a D700, the speaker and DisplayPort sound, 2026-12-24 to 26. Not installed on its internal disk ([macpro.md](macpro.md)) |
| Radxa Dragon Q8B (Qualcomm SC8280XP) | Partly | Runs from a USB stick to multi-user, 2026-12-26: serial, the firmware's display, USB-A, Ethernet, the SD card slot, temperatures, CPU frequency, the clock, the audio DSP (which runs the fan); 2026-12-27: the headphone jack; 2026-12-31: the Adreno 690 with Sway on the display firmware left running; 2027-01-01: the video codec. Its NVMe has only been read. No recording, no other video mode, no idle power management |
| Other UEFI and ACPI machines | Untested | The drivers match by class where the hardware has one (PCI, NVMe, AHCI, xHCI, HD Audio) |

## 3. Storage

| Device | Driver | Evidence |
|---|---|---|
| NVMe | `nvme` (`nda`) | CI; the root disk on the X870E and the Orange Pi |
| SATA (AHCI) | `ahci` (`ada`) | CI; Z690-A, 2026-11-25 (its root). Intel RAID mode: OptiPlex 3060, 2026-12-16, reading only |
| virtio-blk | `vtblk` (`vtbd`) | CI |
| USB mass storage (bulk-only and UAS) | `umass` (`da`) | CI. The X870E, the OptiPlex 3060 and the Mac Pro have run from USB media, December 2026 |
| SD memory cards on standard PCI controllers | `sdhci_pci`, `mmcsd` | CI: `x86_64-sdcard`, `aarch64-sdcard`. No real controller has run. MMC, eMMC and SDIO are not supported |
| SD memory cards on Qualcomm's controller (SC8280XP) | `sdhci_acpi`, `mmcsd` | Radxa Dragon Q8B, 2026-12-26: a 32 GB card at 50 MHz and 4 bits, read, written and with UFS, swapped, and pulled while being written |

## 4. Network

| Device | Driver | Evidence |
|---|---|---|
| virtio-net | `vtnet` | CI |
| Realtek RTL8126 (5 GbE) | `rge` | Orange Pi, the board's network |
| Realtek RTL8125D revision 1 (2.5 GbE) | `rge` | X870E, 2026-12-24 |
| Realtek RTL8125D revision 2 | `rge` | Host tests only |
| Realtek RTL8168H (1 GbE) | `re` | OptiPlex 3060, 2026-12-24. One queue. Other chips of the family are refused |
| Broadcom BCM57762 (1 GbE) | `bge` | Mac Pro, 2026-12-24, both ports. Only the BCM57765 family |
| Intel I225 and I226 (2.5 GbE) | `igc` | Z690-A (I225-V), 2026-12-24. One queue, no offloads |
| Toshiba TC956x (2.5 GbE) | `tcx` | Radxa Dragon Q8B, 2026-12-26, each port at 1 Gb/s. One queue, no transmit offloads |

No driver: other Realtek parts (RTL8125, RTL8125B, RTL8127), Intel 1 GbE, other Broadcom parts, Wi-Fi.

## 5. Console, input and USB

| Device | Driver | Evidence |
|---|---|---|
| UEFI framebuffer console and virtual terminals | `vt`, `fb-console` | CI; X870E |
| Serial ports (16550, PL011) | `uart` | CI; the Orange Pi's debug header |
| USB 3 host controllers (xHCI, on PCI or in ACPI) | `xhci` | CI (PCI); X870E (PCI); Orange Pi (ACPI) |
| USB hubs, keyboards, mice | `uhub`, `hkbd`, `hms` | CI; X870E, 2026-12-08 |
| A keyboard's media and power keys | `hcons`, `hsctrl` | Not verified on a device |
| virtio input | `vtinput` | CI |

USB4 and Thunderbolt tunneling have no driver.

## 6. Graphics and audio

| Device | Driver | Evidence |
|---|---|---|
| Any machine's UEFI framebuffer, as `/dev/dri/card0` | `gop-kms` | Sway runs on it in a virtual machine (by hand, not in CI) |
| Sky1 display (DisplayPort) | `linlondp`, `sky1-dp-tx` | Orange Pi, 4K60 under Sway. No built-in panel, one output |
| Sky1 GPU (Immortalis-G720) | `panthor` | Orange Pi, 2026-12-24, Sway with GLES using a patched `libdrm`. Not usable with stock packages |
| Radeon 610M in the Ryzen 7000 | `drmn` (`amdgpu`) | X870E, 2026-12-24: video modes on HDMI, Sway and OpenGL with stock packages. No capture of Sway on Vulkan yet |
| Intel UHD Graphics 630 (`8086:3e91`) | `drmn` (`i915kms`) | OptiPlex 3060, 2026-12-24: video modes on HDMI, OpenGL, Vulkan and video decoding with stock packages, as fast as FreeBSD's driver. DisplayPort has not run on hardware ([graphics](../graphics/intel-uhd630.md)) |
| Radeon RX 6750 XT (Navi 22) | `drmn` (`amdgpu`) | Z690-A, 2026-12-26: started at boot, Sway and OpenGL on a DisplayPort monitor to 144 Hz, a monitor plugged in later. Sway comes back after a chip reset with our patched Mesa only ([graphics](../graphics/radeon.md)) |
| FirePro D700 | `drmn` (`amdgpu`) | Mac Pro, 2026-12-25: started at boot, Sway and OpenGL on the monitor's GPU, modes up to 144 Hz ([graphics](../graphics/southern-islands.md)) |
| Adreno 690 and the SC8280XP's display | `msm` | Radxa Dragon Q8B, 2026-12-31: Sway drawn by Mesa's freedreno (OpenGL ES 3.2) built with our patch, on the display in firmware's mode (1680x1050 over HDMI); a hung submission restarts the graphics processor. Firmware files are not shipped. No other mode, hotplug or cursor plane ([platforms](platforms.md)) |
| virtio-gpu | `virtio-gpu` | CI, 2D; Sway on both architectures; Vulkan over Venus with a driver built by hand |
| NVIDIA cards | `drmn` | Identified only. The framebuffer console works |
| HD Audio controllers and codecs | `hdac`, `hdacc`, `hdaa`, `pcm` | CI: `x86_64-audio`, `x86_64-audio-file`, `aarch64-audio`, `aarch64-audio-file`. X870E, 2026-12-12: the Realtek ALC1220 and the NVIDIA and Radeon HDMI/DisplayPort devices, with `sndstat`, mixers and `dev.hdaa` as FreeBSD 15.1 shows them; rear analog output played and recorded. OptiPlex 3060, 2026-12-24: the Realtek ALC255 as FreeBSD 15.2 shows it, heard on both front jacks (FreeBSD leaves the headphone one off) and over HDMI, with `i915kms`. Its DisplayPort sound is not tried. Mac Pro, 2026-12-26: the speaker (Cirrus Logic CS4208), and DisplayPort on the D700. Z690-A, 2026-12-26: the Realtek ALC897's front jack, and DisplayPort on the RX 6750 XT |
| Sky1 audio (Realtek ALC269) | `hdac`, on ACPI | Orange Pi, 2026-12-28: the headphone jack plays and is sensed, by polling. No sound over DisplayPort |
| USB audio (Class 1) | `uaudio` | CI: `x86_64-uaudio`, `x86_64-uaudio-unplug`, `x86_64-uaudio-aggregate`, `aarch64-uaudio-aggregate`. X870E, 2026-12-12: a Sound Blaster X-Fi Go! Pro plays and records, and survives unplug and replug under playback. USB Audio Class 2 is not supported |

## 7. Platform functions

| Function | State |
|---|---|
| Power off, reset, power button | Supported (CI) |
| CPU frequency | AMD (X870E) and ACPI CPPC (Orange Pi). Intel hardware-controlled P-states run on the OptiPlex 3060, 2026-12-23. Qualcomm EPSS on the Dragon Q8B, set by hand. Older Intel processors (the Mac Pro's) have no driver |
| CPU idle states deeper than a halt | Not supported |
| Suspend and resume | Not supported |
| Watchdog | Intel TCO (CI); not on the Z690-A or the Mac Pro. AMD (X870E, 2026-12-28). Arm SBSA watchdogs are experimental |
| IOMMU | Arm SMMUv3 translates PCIe DMA on the Orange Pi. Intel VT-d and AMD-Vi are not used |
| Temperature sensors | AMD (X870E); Intel chipsets (OptiPlex 3060); the Mac Pro's processor and system controller; the Dragon Q8B |
| SMBus | Intel chipsets (CI; OptiPlex 3060, 2026-12-23). AMD chipsets (X870E, 2026-12-28: reads) |
| TPM 2.0 | The FIFO interface (CI; OptiPlex 3060, 2026-12-23) and the command-buffer interface (CI), with AMD's firmware TPM (X870E, 2026-12-28) |
| Kernel dumps | Text dumps to NVMe (CI; Orange Pi, 2026-12-10) |
| Real-time clock | CMOS, UEFI, and the Orange Pi's RX8900 |

The Radxa Dragon Q8B's own blocks:

| Device | Driver | Evidence |
|---|---|---|
| Qualcomm TSENS temperature sensors (SC8280XP) | `tsens` | Radxa Dragon Q8B, 2026-12-26. Reads only; no cooling |
| Qualcomm EPSS CPU frequency control (SC8280XP) | `epss` | Radxa Dragon Q8B, 2026-12-26, every step. Set with `dev.cpu.0.freq`, by hand or by `powerd`; both groups of cores move together |
| Qualcomm GENI I²C (SC8280XP) | `geniiic` | Radxa Dragon Q8B, 2026-12-26, with its clock chip only, at 400 kHz |
| Qualcomm TLMM pins (SC8280XP) | `gpio` | Radxa Dragon Q8B, 2026-12-26: every pin read; the SD card slot uses one and its interrupt |
| Qualcomm audio DSP start (SC8280XP) | `qcom_scm`, `qcom_adsp` | Radxa Dragon Q8B, 2026-12-26: started by hand and at boot, with Radxa's image in `/boot/firmware`, which is not shipped. No USB-C services or crash recovery |
| Qualcomm sound service and headphone jack (SC8280XP) | `qcom_spf`, `qcom_lpass` | Radxa Dragon Q8B, 2026-12-27: plays on both sides, watches the jack, stops the links when idle. No recording |
| Qualcomm Iris video codec (SC8280XP) | `msm`, as `/dev/video0` and `/dev/video1` | Radxa Dragon Q8B, 2027-01-01: stock FFmpeg decodes H.264, HEVC and VP9 and encodes H.264 and HEVC, to 1920x1080. Its firmware is not shipped ([video codecs](../devices/video-codecs.md)) |
| Arm MMU-500 (SMMUv2, SC8280XP) | `smmuv2` | Radxa Dragon Q8B, 2026-12-27 to 2027-01-01: translates the audio DSP's and the video codec's streams; the graphics processor's own is programmed by `msm` |
| ACPI Time and Alarm Device | `acpi_tad` | Radxa Dragon Q8B, 2026-12-26: read, set, and right after a restart. No alarms |
