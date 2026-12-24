# Supported hardware

What AbyssBSD is known to run on, and how that is known. [HARDWARE.md](HARDWARE.md) has the full
driver matrix, the boards' details, and what is planned. Its status column is about each driver's
maturity; this list says only what has been seen to work, and on what.

A machine needs 64-bit UEFI (EFI 1.10 or later on x86) with a framebuffer, and ACPI
([HARDWARE.md §1](HARDWARE.md#1-platform-requirements)). x86 processors need x86-64-v2; Arm
processors need Armv8.1-A and a GICv3. Machines that offer only a device tree are not supported.

Evidence is one of:

- **CI:** a boot case of `cargo xtask test --tier boot`.
- **Machine, date:** run on that physical machine, last seen working then. These are not rerun on
  every change.
- **Probe report, machine, date** (planned, backlog I9): the live medium's hardware probe measured
  what works on that machine (boot path, modules bound, display, input, disks, network, audio) and its
  report is kept in `tests/corpus/<machine>/`. Every row in the list below will then cite one. Until
  the probe exists, rows keep their "machine, date" evidence.

## Machines

| Machine | State | Evidence |
|---|---|---|
| QEMU `q35` with OVMF (x86) | Supported | CI: `x86_64`, `x86_64-shell`, `x86_64-multiuser`, `x86_64-net` |
| bhyve with UEFI (x86) | Supported | CI: the `x86_64-bhyve*` cases |
| QEMU `virt` with edk2 (Arm; QEMU 11 or later for the tests) | Supported | CI: `aarch64`, `aarch64-shell`, `aarch64-multiuser`, `aarch64-net`, `aarch64-el2`, `aarch64-smmu` |
| Ryzen 9 7900X, Gigabyte X870E AORUS ELITE WIFI7 | Supported | Installed on an NVMe; performance suites, 2026-12-07; installed by the graphical installer from a stick with UFS, ZFS and encrypted ZFS, 2026-12-21; last run 2026-12-24 (all 24 CPUs, network, glmark2) |
| Orange Pi 6 Plus (CIX P1) | Supported | Installed on an NVMe; performance suites, November 2026; kyua, 2026-12-03; the Otorongo desktop, 2026-12-20; last run 2026-12-24 (every device, the GPU, Sway) |
| Core i7-12700KF, MSI PRO Z690-A | Partly | Boots from a SATA SSD with the network up, 2026-11-25. Not part of any suite. Its Radeon card needs `hw.drmn.kms=0` |
| Dell OptiPlex 3060 | Partly | Runs from the USB stick, 2026-12-24: network, graphics, processor clock, temperature sensor, SMBus, TPM. Its disk has only been read. No install: none is approved on it |
| Ryzen 7 9700X, ASRock B650E Taichi Lite | Not verified | Surveyed from Linux only |
| Mac Pro (Late 2013) | Partly | Runs from a USB disk, 2026-12-24: network, the fan policy, 30 minutes of full processor load in the open. Its GPUs cannot draw yet. Not installed on its internal disk ([MACPRO.md](MACPRO.md)) |
| Other UEFI and ACPI machines | Untested | The drivers match by class where the hardware has one (PCI, NVMe, AHCI, xHCI, HD Audio) |

## Devices

### Storage

| Device | Driver | Evidence |
|---|---|---|
| NVMe | `nvme` (`nda`) | CI; the root disk on the X870E and the Orange Pi |
| SATA (AHCI) | `ahci` (`ada`) | CI; Z690-A, 2026-11-25 (its root). Intel's RAID mode: OptiPlex 3060, 2026-12-16, reading only |
| virtio-blk | `vtblk` (`vtbd`) | CI |
| USB mass storage (bulk-only and UAS) | `umass` (`da`) | CI. The X870E, the OptiPlex 3060 and the Mac Pro have run from USB media, December 2026 |

### Network

| Device | Driver | Evidence |
|---|---|---|
| virtio-net | `vtnet` | CI |
| Realtek RTL8126 (5 GbE) | `rge` | Orange Pi, the board's network |
| Realtek RTL8125D, revision 1 (2.5 GbE) | `rge` | X870E, 2026-12-24 |
| Realtek RTL8125D, revision 2 | `rge` | Host tests only |
| Realtek RTL8168H (1 GbE) | `re` | OptiPlex 3060, 2026-12-24. One queue. Other chips of the family are refused |
| Broadcom BCM57762 (1 GbE) | `bge` | Mac Pro, 2026-12-24, both ports. Only the BCM57765 family |
| Intel I225 and I226 (2.5 GbE) | `igc` | Z690-A (I225-V), 2026-12-24. One queue, no offloads |

Other Realtek parts (RTL8125, RTL8125B, RTL8127), Intel 1 GbE, other Broadcom parts, and Wi-Fi have no driver.

### Console, input, USB

| Device | Driver | Evidence |
|---|---|---|
| UEFI framebuffer console and virtual terminals | `vt`, `fb-console` | CI; X870E |
| Serial ports (16550, PL011) | `uart` | CI; the Orange Pi's debug header |
| USB 3 host controllers (xHCI, on PCI or in ACPI) | `xhci` | CI (PCI); X870E (PCI); Orange Pi (ACPI) |
| USB hubs, keyboards, mice | `uhub`, `hkbd`, `hms` | CI; X870E, 2026-12-08 |
| A keyboard's media and power keys | `hcons`, `hsctrl` | Not verified on a device |
| virtio input | `vtinput` | CI |

USB4 and Thunderbolt tunneling have no driver.

### Graphics and audio

| Device | Driver | Evidence |
|---|---|---|
| Any machine's UEFI framebuffer, as `/dev/dri/card0` | `gop-kms` | Sway runs on it in a virtual machine (by hand, not in CI) |
| Sky1 display (DisplayPort) | `linlondp`, `sky1-dp-tx` | Orange Pi, 4K60 under Sway. No built-in panel, one output |
| Sky1 GPU (Immortalis-G720) | `panthor` | Orange Pi, 2026-12-24, Sway with GLES using a patched `libdrm`. Not usable with stock packages |
| Radeon 610M in the Ryzen 7000 | `drmn` (`amdgpu`) | X870E, 2026-12-24: video modes on HDMI, Sway and OpenGL with stock packages. No capture of Sway on Vulkan yet |
| Intel UHD Graphics 630 (`8086:3e91`) | `drmn` (`i915kms`) | OptiPlex 3060, 2026-12-24: video modes on HDMI, OpenGL, Vulkan and video decoding with stock packages, as fast as FreeBSD's driver. DisplayPort has not run on hardware ([INTEL-GPU.md](INTEL-GPU.md)) |
| FirePro D700 | `drmn` (`amdgpu`) | Mac Pro, 2026-12-24: power management of one card, started by hand. No display or drawing |
| virtio-gpu | `virtio-gpu` | CI, 2D; Sway on both architectures, and Vulkan over Venus with a driver built by hand |
| NVIDIA cards | `drmn` | Identified only. The framebuffer console works |
| HD Audio controllers and codecs | `hdac`, `hdacc`, `hdaa`, `pcm` | CI: `x86_64-audio`, `x86_64-audio-file`, `aarch64-audio`, `aarch64-audio-file`. X870E, 2026-12-12: the Realtek ALC1220 and the NVIDIA and Radeon HDMI/DisplayPort devices, with `sndstat`, the mixers and `dev.hdaa` as FreeBSD 15.1 shows them; the rear analog output played and recorded. OptiPlex 3060, 2026-12-24: the Realtek ALC255 as FreeBSD 15.2 shows it, playing at the right pace, and heard on both front jacks (FreeBSD leaves the headphone one off) and over HDMI, with `i915kms`. Sound over HDMI/DisplayPort is not yet tried. Not run on the Z690-A |
| Sky1 audio (Realtek ALC269) | `hdac`, on ACPI | Orange Pi, 2026-12-20: the analog codec plays. No sound over DisplayPort, no jack sensing |
| USB audio (Class 1) | `uaudio` | CI: `x86_64-uaudio`, `x86_64-uaudio-unplug`, `x86_64-uaudio-aggregate`, `aarch64-uaudio-aggregate`. X870E, 2026-12-12: a Sound Blaster X-Fi Go! Pro plays and records, and is pulled out and plugged back in under playback. USB Audio Class 2 devices are not supported |

### Platform

| Function | State |
|---|---|
| Power off, reset, power button | Supported (CI) |
| CPU frequency | Supported on AMD (X870E) and through ACPI CPPC (Orange Pi). Intel's hardware-controlled P-states run on the OptiPlex 3060, 2026-12-23. Older Intel processors, the Mac Pro's among them, have no driver |
| CPU idle states deeper than a halt | Not supported |
| Suspend and resume | Not supported |
| Watchdog | Intel TCO (CI). AMD and Arm SBSA watchdogs are experimental |
| IOMMU | Arm SMMUv3 translates PCIe DMA on the Orange Pi. Intel VT-d and AMD-Vi are not used |
| Temperature sensors | AMD (X870E); Intel chipsets (OptiPlex 3060); the processor and the system controller of the Mac Pro |
| SMBus | Intel chipsets (CI; OptiPlex 3060, 2026-12-23) |
| TPM 2.0 | The FIFO interface (CI; OptiPlex 3060, 2026-12-23). AMD's firmware TPMs have no driver |
| Kernel dumps | Text dumps to NVMe (CI; Orange Pi, 2026-12-10) |
| Real-time clock | CMOS, UEFI, and the Orange Pi's RX8900 |
