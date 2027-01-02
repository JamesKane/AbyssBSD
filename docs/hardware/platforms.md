# Platforms and drivers

Status: reference

The firmware and CPU floors, the reference machines and the rules for each, and the driver matrix.
[supported.md](supported.md) says what has been seen to work, and when.

## 1. Platform requirements

| Requirement | AMD64 | ARM64 | RV64 (in QEMU) |
|---|---|---|---|
| Firmware | 64-bit **EFI 1.10+** with GOP (Graphics Output Protocol). A CSM may be present; it is never used | UEFI 2.7+, **Arm SystemReady (SR/ES/IR-with-ACPI) or SBSA/BSA-conformant** | UEFI + ACPI (RVI BRS) |
| ACPI | 2.0+ layout: RSDP 2.0/XSDT, MADT, FADT, MCFG, DSDT, at any later table revision | 6.3+: MADT (GICC/GICD/GICR/ITS), GTDT, MCFG, SPCR, IORT, PPTT | 6.6+: RHCT, MADT (RINTC/IMSIC/APLIC) |
| CPU | x86-64-v2 minimum (SSE4.2, POPCNT, CMPXCHG16B). xAPIC **and** x2APIC (firmware may leave x2APIC disabled, as on the X870E) | Armv8.1-A minimum (LSE atomics, PAN, VHE) | RV64GC + Zicsr/Zifencei, Sstc preferred |
| Interrupts | x2APIC + IOAPIC, MSI/MSI-X | GICv3 + ITS (GICv2 only as a stretch for RPi4) | AIA (IMSIC + APLIC) |
| Storage boot | GPT disk with an ESP | GPT disk with an ESP | GPT disk with an ESP |

Machines that provide only a devicetree (most hobby Arm boards without SystemReady firmware) are out of scope.

### 1.1 Scope and lifetime

- AbyssBSD targets UEFI + ACPI machines that consumers could buy new in the last ten years, even if the model
  launched earlier (the Mac Pro 2013 was sold through 2019), where a maintainer has access to one. A machine joins with
  a profile here and is booted at milestone exits. Others are Tier 2, best effort.
- A machine that reaches **Supported** is planned to be kept for 10 to 15 years, longer if its components stay on the
  market, while maintainers still have access to it.
- The AMD64 floor is what the loader and kernel use: EFI 1.10's boot and runtime services, GOP and an ACPI 2.0 RSDP.
  Anything newer (the RNG protocol, SMBIOS 3) is optional and has a fallback. A new boot or runtime service that is
  not in EFI 1.10 needs a fallback; `boot/efi` checks at compile time that every call lies inside the 1.10 table
  sizes, and host tests run the lookups against a revision-1.10 table with the newer slots poisoned.
- The loader never calls `SetVirtualAddressMap`; the kernel calls runtime services under its own 1:1 map and never
  the UEFI 2.0 entries (`QueryVariableInfo`, capsules).
- Out of scope until we have such a machine: 32-bit EFI on 64-bit CPUs, and Intel Macs with the T2 chip (their Secure
  Boot must be lowered in Recovery and their SSD is behind Apple's NVMe variant).
- On a machine whose SMBIOS maker is Apple's, `_OSI` answers `Darwin` and none of the Windows strings (unless
  `hw.acpi.apple_darwin_osi=0`), as FreeBSD 16-CURRENT does ([macpro.md §6](macpro.md#6-cpu-firmware-and-acpi-floor)).
  ARM64 and RV64 floors do not change for consumer machines.
- The performance gate is measured on the reference machines only. A Tier 2 physical machine is checked for
  correctness.

## 2. Reference platforms

| Tier | AMD64 | ARM64 | RV64 (in QEMU) |
|---|---|---|---|
| **Tier 1, virtual** (CI gate) | QEMU q35 + OVMF; bhyve UEFI | QEMU virt (gicv3, acpi=on) + edk2 | QEMU virt (aia=aplic-imsic, acpi=on) + edk2 |
| **Tier 1, physical** | Ryzen 9 7900X / X870E (§5), test machine; Ryzen 7 9700X / B650E (§6), dev workstation; Core i7-12700KF / Z690-A (§7), build server | **Orange Pi 6 Plus** (§4) | **Banana Pi BPI-SM10** (§8), Tier 1 only once it boots UEFI with ACPI |
| **Tier 2, physical (in hand)**: profiled, booted at milestone exits, not gating merges, no performance gate | Mac Pro Late 2013 (§9); Dell OptiPlex 3060 Micro (§10) | none | none |
| **Tier 2, best effort** | Other UEFI desktops and laptops | Radxa Orion O6 (same SoC as the Orange Pi), Radxa Dragon Q8B, other SystemReady boards, Raspberry Pi 4/5 with community UEFI+ACPI firmware | Other UEFI+ACPI boards |

QEMU first: a physical Tier 1 machine is untouched until FreeBSD userland runs end to end in QEMU for its
architecture, and gates from then on.

The three AMD64 machines cover both vendors. The X870E is the dedicated bare-metal test machine (dual-CCD Zen 4). The
Z690-A adds the Intel paths the Ryzen boards lack: hybrid P/E cores, firmware-enabled x2APIC with the TSC-deadline
timer, Intel HWP, VT-d and Intel I225-V.

The **Radxa Dragon Q8B** (Qualcomm SC8280XP) runs FreeBSD under ACPI in the sibling project
`https://github.com/JamesKane/AbyssBSD`. Its notes are in [radxa-dragon-q8b/](radxa-dragon-q8b/README.md); read
[lessons.md](radxa-dragon-q8b/lessons.md) before touching the board. Its quirks are driver work, not reasons to exclude
it: the kernel runs at EL1 under Qualcomm's hypervisor, which polices SMMU programming, and ACPI routes clocks and
power through Windows' PEP, so those need native drivers keyed on the SoC. AbyssBSD boots it to a login from a USB stick. Its GPU, NPU and
video drivers there go through LinuxKPI; here they are to be rebuilt in Rust.

## 3. Driver matrix

Status words:

| Word | Meaning |
|---|---|
| **Supported** | In the tree and passing CI on the virtual Tier 1 platforms |
| **Supported on a machine** | Runs on the named physical machine, which CI does not cover |
| **Experimental** | In the tree, not yet run on its hardware or run with parts missing; the row says which |
| **Planned** | Scheduled, or covered by a clean-room specification in `~/Projects/OS/chinese-wall/specs/` (named `specs/...`) |

### 3.1 Platform and core

| Function | AMD64 | ARM64 | RV64 | Crate / spec | Status |
|---|---|---|---|---|---|
| Early console, serial | 16550 (`uart`, `ttyu*`/`cuau*`, SPCR or COM1) | PL011/SBSA (`uart`; SPCR, else **DBG2**); Qualcomm GENI (SPCR type `0x13`, the Q8B's console) | 16550 (32-bit stride, SPCR) | `drivers/char/{uart,uart-16550,uart-pl011,uart-geni}` | Supported (AMD64, ARM64); RV64 in QEMU |
| Framebuffer console and `ttyv0`–`ttyvb` | GOP (`fb-console`, `vt`) | same | same | `drivers/gpu/firmware/fb-console`, `sys/vt` | Supported; RV64 in QEMU |
| Persistent boot log | RAM ring surviving warm reset; the loader saves it to `\EFI\ABYSS\PREVLOG.TXT` next boot | same, but the Orange Pi's memory does not survive a reset (§4) | same | `lib/base/logring`, `boot/loader-efi` | Supported |
| Interrupt controller | x2APIC/xAPIC, I/O APIC | GICv3 | AIA (APLIC MSI mode, S-level IMSIC) | `arch/*`, `sys/irq` | Supported; RV64 in QEMU |
| MSI / MSI-X | LAPIC routing | GICv3 ITS | IMSIC | `sys/irq`, `sys/pci` | Supported; RV64 in QEMU |
| Core timers | Invariant TSC (calibrated against ACPI PM timer), LAPIC, 8254 (`attimer`), HPET | Arm generic timer | SBI timer (`Sstc`) | `arch/*`, `drivers/time/timers` | Supported; RV64 in QEMU |
| Broadcast/wake timer | HPET / LAPIC | Platform timer where the generic timer stops in deep idle (Sky1: CIX GPT `CIXH1007`) | none | `platform/cix/sky1/gpt`; `specs/sky1-soc` | `sky1_gpt` runs the counter (Experimental); use as a wake timer Planned (only deep idle needs it) |
| SMP bring-up | INIT-SIPI | PSCI (HVC/SMC per FADT) | SBI HSM | `arch/*` | Supported; RV64 in QEMU |
| RTC | CMOS (`atrtc`, `PNP0B00`, FADT century), UEFI `GetTime` | UEFI `GetTime`; I²C RX8900 (`rx8803`); ACPI's time and alarm device (`acpi_tad`) | UEFI `GetTime`; SpacemiT MMP RTC / RPMI | `drivers/time/{acpi-tad,atrtc,rx8803}`, `kernel/src/efirtc.rs`, `sys/clock` | Supported (`atrtc`, `efirtc`: read and set, FreeBSD's clock list; `rx8803` on the Orange Pi at 0x32 on `iicbus3`; `acpi_tad` on the Q8B, 2026-12-26); RV64 Planned |
| Watchdog | Intel TCO (`ichwd`); AMD FCH (`amdsbwd`) | SBSA generic (`sbsa_gwdt`, GTDT; Sky1 `WOR`-refresh quirk) | SpacemiT K3 (`0xD4014000`) | `drivers/watchdog/*`; `specs/spacemit-k3` | Supported (`ichwd`, TCO version 2); Experimental (`ichwd` version 4: 100 to 700 series; `sbsa_gwdt`); `amdsbwd` Supported on the X870E; Planned (RV64) |
| Entropy | `RDRAND`/`RDSEED`, `virtio-random` | `RNDR` (`FEAT_RNG`), `virtio-random`; SMCCC TRNG later | `Zkr` / `virtio-random` | `drivers/char/virtio-random`, `sys/random` | Supported |
| Power and events | ACPI S5, FADT reset, power button (`acpi_button`) | PSCI off/reset, ACPI GED (`acpi_ged`), power button | SBI SRST, ACPI/RPMI power key | `sys/acpi` | Supported; RV64 in QEMU |
| UEFI runtime services | `GetTime`, `Get/SetVariable`, `ResetSystem`; `/dev/efi` serves `efivar`, `efibootmgr` | same | same | `boot/efi`, `kernel/src/efidev.rs` | Supported |
| Firmware mailbox | none | PCC (PCCT 2/3 in AML) and SCMI (clocks, resets, power domains, perf) | RPMI over SBI MPXY | `lib/firmware/aml`, `platform/cix/sky1/{mbox,clk,pd}` | AML PCC Experimental; SCMI supported on the Orange Pi; RPMI Planned |
| IOMMU | VT-d, AMD-Vi | SMMUv3 (IORT), SMMUv2 (SC8280XP) | RISC-V IOMMU (`0xC0F00000`) | `drivers/iommu/{smmu,smmuv2}`, `sys/iommu`, `lib/cpu/iommu`; [iommu.md](../drivers/iommu.md) | SMMUv3 supported on the Orange Pi (CI `aarch64-smmu`); SMMUv2 Experimental (Dragon Q8B, 2026-12-27: its audio DSP reads and writes a page through it); rest Planned |
| CPU frequency and idle | ACPI `_CST`/`_PSS`/CPPC (`_CPC`), `MWAIT`, HWP | PSCI `_LPI`, CPPC (`_CPC` with SCMI fastchannel and AMU), Qualcomm EPSS (`QCOM0617`) | SBI HSM and CPPC | `sys/acpi/src/cppc.rs`, `sys/cpufreq`, `kernel/src/hwpstate_{intel,amd}.rs`, `platform/qualcomm/sc8280xp/epss` | CPPC supported (Orange Pi); EPSS supported (Q8B, 2026-12-26), by hand and by `powerd`; AMD CPPC through MSRs, as FreeBSD's `hwpstate_amd`, supported (X870E); Intel HWP (as `hwpstate_intel`) Experimental (OptiPlex, stock's register values); idle states, `_CST`, `_PSS` Planned |
| Temperature sensors | AMD 17h/19h/1Ah via SMN (`amdsmn`, `amdtemp`); Intel chipsets Haswell to Comet Lake (`pchtherm`); Intel CPU sensors (`coretemp`); Apple SMC with fan policy (`asmc`) | Qualcomm TSENS (`tsens`) | none | `drivers/monitoring/{amdsmn,amdtemp,pchtherm,tsens}`, `kernel/src/coretemp.rs`, `platform/apple/mac/smc` | Supported (AMD, X870E); Experimental (Intel chipset, `coretemp`, `asmc`; `tsens`: on the Q8B every sensor reads, each CPU's rises with its load; its power-off at 110 °C is host-tested only) |

### 3.2 Buses

| Bus / controller | Attachment | Crate / spec | Status |
|---|---|---|---|
| ACPI namespace | AML interpreter, `_STA`/`_CRS`/`_PRT`/`_DEP`, host bridges (`pcib`), power resources | `sys/acpi`, `lib/firmware/aml` | Supported (QEMU, bhyve, corpus, X870E, Orange Pi); Experimental (OptiPlex, Mac Pro) |
| PCIe (`pci`, `pcib`) | ECAM (MCFG), bridges, capabilities, BARs, MSI/MSI-X | `sys/pci` | Supported |
| ISA/LPC (`isab`, `isa`) | For chipset peripherals (`ichwd`, `amdsbwd`) | `drivers/bus/isa` | Supported |
| SMBus (`ichsmb`, `intsmb`, `smbus`, `smb`) | Intel chipsets, ICH to Panther Lake (`ichsmb`); AMD chipsets since the SB800 (`intsmb`); `smbmsg(8)` once `smb` is loaded | `drivers/bus/smbus/*`, `sys/smbus` | `ichsmb`: Supported (QEMU q35); Experimental (OptiPlex: DIMM EEPROM reads as under FreeBSD). `intsmb`: Supported on the X870E (every register read equals stock's; writes and block transfers untried) |
| WMI (`acpi_wmi`) | Management block list, `/dev/wmistatN`, `dev.acpi_wmi.N.bmof`; x86 only, as FreeBSD; no vendor driver on top | `sys/acpi/src/wmi.rs` | Experimental (OptiPlex) |
| TPM 2.0 (`tpmtis`, `tpmcrb`) | `MSFT0101`: `/dev/tpm0`, entropy. The FIFO interface (`tpmtis`, start method 6) and the command-buffer interface (`tpmcrb`, start methods 7 and 2, the second of AMD's firmware TPMs) | `drivers/misc/tpm` | `tpmtis`: Supported (QEMU); Experimental (OptiPlex, Nuvoton NPCT75x). `tpmcrb`: Supported (QEMU, method 7); Supported on the X870E (method 2) |
| VirtIO PCI | Modern and transitional, MSI-X/INTx | `sys/virtio` | Supported |
| xHCI and USB | PCI class `0c0330` and ACPI `PNP0D10`, MSI-X, bulk streams, root and external hubs | `drivers/usb/xhci/*`, `sys/usb`, `lib/protocol/usb` | Supported (QEMU, X870E on PCI; Orange Pi on ACPI); Experimental (OptiPlex, Mac Pro) |
| HID (`usbhid`, `hidbus`) | Transport and report descriptor parser | `sys/hid`, `lib/protocol/hid` | Supported |
| USB4 / Thunderbolt 3/4 | Software connection manager for ASM4242 (`174c:2428`, class `0c0340`, X870E) and Maple Ridge (`8086:1134`, B650E): NHI rings, routers, TMU, CLx, tunneling | `specs/usb4-cm` | Planned |
| DWC3 and USB PHYs | SpacemiT K3 PHYs and DWC3; SC8280XP DWC3 RX threshold quirk | `specs/spacemit-k3` (07, 08), `specs/qcom-sc8280xp` (01) | Planned |
| SpacemiT K3 PCIe | DesignWare Gen3, if UEFI/ECAM does not initialize it | `specs/spacemit-k3` (13) | Planned |

### 3.3 SoC infrastructure and low-speed peripherals

| Device | Platform | Content | Crate / spec | Status |
|---|---|---|---|---|
| CIX Sky1 infrastructure | Orange Pi / Orion O6 | Mailbox (`cix_mbox`), SCMI clocks from `CLKT` (`sky1_clk`), two S5 reset controllers (`sky1_reset`), shared register windows (`sky1_syscon`), platform tables (`RSTL`/`RSNL`/`DLKL`), SCMI power domains (`sky1_pd`), audio clocks and resets (`sky1_audss`), GPT (`sky1_gpt`). Subsystem RCSUs are not written | `platform/cix/sky1/{mbox,clk,reset,syscon,pd,audss,gpt,description}`; `specs/sky1-soc` | Supported on the board (mailbox, clocks, resets, windows, GPU power domain); RCSUs Planned |
| Sky1 GPIO, I²C, SPI, pinctrl | Orange Pi / Orion O6 | Cadence GPIO r1p02 (`CIXH1002/1003`, `gpiobus`/`gpioc`), Cadence I²C r1p14, pin controllers (`MUX0`, `CIXHA016`). Cadence SPI r1p6 and XSPI have no driver | `drivers/gpio/cdns-gpio`, `drivers/bus/i2c/cdnc-i2c`, `platform/cix/sky1/pinctrl`; `specs/sky1-peripherals` (01–03, 05) | Supported (GPIO, I²C, pinctrl); SPI/XSPI Planned |
| Realtek RTS5453H USB-C PD | Orange Pi / Orion O6 | Port status, roles, DP alt-mode HPD and pins | `drivers/usb/rts5453`; `specs/sky1-peripherals` (04) | Supported (polled status; board at 0x30, 0x31); feeding the PHY and DP transmitter Planned |
| ITE IT8689E/IT87952E Super I/O and Gigabyte WMI | X870E | Fan tachometers, 6 PWM channels, voltages, temperatures, SMBus interlock, WMI temperatures (`0x8689/0x8695/0x8696`) | `specs/ite-it87-superio` | Planned |
| SpacemiT K3 clocks, resets, pins, GPIO, I²C, SPI, PWM, PDMA, PMIC, thermal | BPI-SM10 | Only where UEFI/ACPI and RPMI do not own them (§8) | `specs/spacemit-k3` (01, 02, 04, 05, 09–11, 14, 15) | Planned |
| SC8280XP core SoC and PEP replacements | Q8B | GENI UART/I²C, TLMM GPIO, SCM and PAS, Command DB, RPMh votes, EPSS DVFS, TSENS (replacing Windows' `PEP0`/`QCOM0617`) | `drivers/char/uart-geni`, `drivers/bus/i2c/geni-iic`, `drivers/gpio/tlmm`, `drivers/monitoring/tsens`, `platform/qualcomm/{sc8280xp,scm,adsp,rpmh}`; `specs/qcom-sc8280xp` (01–03) | UART, I²C and EPSS supported; TSENS and TLMM Experimental; SCM and the audio DSP's start (`qcom_scm`, `qcom_adsp`) Experimental: on the Q8B (2026-12-26) the DSP starts by hand and at boot; votes that raise the MX and MMCX rails (`qcom_rpmh`) Experimental: on the Q8B (2027-01-01) both were answered; the rest Planned |
| SC8280XP GLINK and PMIC USB-C | Q8B | TCSR mutex, SMEM v12, IPCC, GLINK, QRTR, Type-C/DP alt-mode notices | `platform/qualcomm/{ipcc,glink}`; `specs/qcom-sc8280xp` (04) | TCSR mutex, SMEM, IPCC and GLINK Experimental (Q8B, 2026-12-27: joins the audio DSP and lists its eight channels; two of them are open); QRTR as far as the sound service needs it (`qcom_spf`), Type-C Planned |

### 3.4 Storage

| Driver | Hardware | Crate / spec | Status |
|---|---|---|---|
| `vtblk` (`vtbd*`) | VirtIO block | `drivers/block/virtio-blk` | Supported |
| `nvme` (`nda*`) | NVMe 1.4/2.0: admin and per-CPU queues, MSI-X, PRPs | `drivers/block/nvme` | Supported (QEMU, bhyve; root on X870E and Orange Pi) |
| `ahci` (`ada*`) | SATA AHCI 1.3.1: NCQ, DMA, MSI-X/MSI/INTx | `drivers/block/ahci` | Supported (QEMU, bhyve); Experimental (X870E's AMD 600; Z690's Intel 600, its root disk; B650E's AMD and ASMedia not run; Intel RAID mode `8086:2822` on the OptiPlex, its root disk, reads 420–450 MB/s) |
| `md` | Memory disks (malloc, swap-backed) | `sys/storage` | Supported |
| `umass` (`da*`) | USB mass storage: Bulk-Only and UAS | `drivers/usb/umass`, `lib/protocol/scsi` | Supported (QEMU; X870E, OptiPlex, Mac Pro run from USB media) |
| `sdhci_pci` (`mmcsd*`) | SD card controllers on PCI: SD memory cards to 50 MHz × 4, ADMA2 or the data port | `drivers/block/sdhci`, `sys/mmc` | Supported (QEMU); no real controller run |
| `sdhci_acpi` (`mmcsd*`) | SC8280XP SDHCI-MSM v5 (`QCOM2466`); Intel's and AMD's in ACPI | `drivers/block/sdhci`; `specs/qcom-sc8280xp` (01) | Supported on the Q8B (2026-12-26: 23 MB/s read, 17 MB/s written, UFS, cards swapped and pulled in use); Intel's and AMD's Experimental (not run) |
| `k3-sdhci` | SpacemiT K3 SD/MMC | `specs/spacemit-k3` (03) | Planned |
| `k3-ufs` | SpacemiT K3 UFS (128 GB module) | `specs/spacemit-k3` (17) | Planned |
| `virtio-scsi` | VirtIO SCSI | none | Planned |

### 3.5 Network

| Driver | Hardware | Crate / spec | Status |
|---|---|---|---|
| `lo` | Loopback | `sys/net`, `sys/inet` | Supported |
| `vtnet` | VirtIO network | `drivers/net/virtio-net` | Supported |
| `em` | Intel I219 / 82574 | none | Planned |
| `igc` | Intel I225/I226 2.5 GbE (I225-V `8086:15f3` on the Z690-A) | `drivers/net/igc` | Experimental: one queue, MSI, no transmit checksum offload or TSO; host model tests; on the Z690-A 2500Base-T, DHCP, no errors, 1 GB each way intact after three detaches |
| `bge` | Broadcom BCM57762 (`14e4:1682`) and the BCM57765 family | `drivers/net/bge`, `drivers/net/mii` | Experimental: Mac Pro both ports, DHCP, 850–925 Mbit/s, survives a detach |
| `re` | Realtek RTL8168H/8111H (`10ec:8168` rev `0x15`, chip 0x54000000); other revisions refused | `drivers/net/re` | Experimental (OptiPlex: DHCP, 118 MB/s in, 117 out; one queue, MSI-X, checksum and VLAN offload both ways, interrupt moderation by chip timer; no jumbo, TSO, Wake-on-LAN) |
| `rge` | Realtek RTL8125, Killer E3000 (2.5 GbE), RTL8126 (5 GbE): X870E `10ec:8125`, B650E `10ec:3000`, Orange Pi; MSI-X, checksum offload, PHY microcode patching | `drivers/net/rge`; `specs/realtek-rtl8125-delta` | Supported on the Orange Pi (RTL8126) and X870E (RTL8125D rev 1, with TSO); Experimental, host-tested only (RTL8125D rev 2); Planned (RTL8125, 8125B and E3000, 8127, RSS) |
| `dwc_eqos` | Synopsys EQoS 1 GbE (`0xCAC82000`) with MDIO and RTL8211F (BPI-SM10) | `specs/spacemit-k3` (06) | Planned |
| `tcx` | Toshiba TC956x: two XGMAC2 2.5 GbE ports with QCA8081 PHYs, behind the TC9563 switch (Q8B) | `drivers/net/tcx`, from `specs/tc956x`; [facts](radxa-dragon-q8b/ethernet-tc956x.md) | Experimental: one queue, MSI, no transmit checksum offload or TSO, full duplex only; host model tests; on the Q8B at 1000Base-T on each port: DHCP, ssh, 1 GB in at 0.92 to 0.94 Gb/s and 300 MB out at 0.84 to 0.94, checksums equal; 2.5 Gb/s and both ports linked at once not tried |

### 3.6 Input

| Driver | Hardware | Crate | Status |
|---|---|---|---|
| `hkbd` | USB HID keyboards (`kbdmux`, LEDs, repeat, `evdev`) | `drivers/input/hkbd`, `sys/input`, `sys/evdev` | Supported |
| `hms` | Mice and tablets (`/dev/input/event*`, `/dev/sysmouse`) | `drivers/input/hms` | Supported |
| `hcons`, `hsctrl` | Consumer Control and System Control collections | `drivers/input/{hcons,hsctrl}` | Supported |
| `vtinput` | VirtIO input (virtio 1.2 §5.8) | `drivers/input/virtio-input` | Supported |

### 3.7 Graphics and display

[Graphics overview](../graphics/overview.md) has the architecture.

| Driver | Target | Content | Crate / spec | Status |
|---|---|---|---|---|
| `gop-kms` | Any UEFI platform | Simple atomic KMS (kernel mode setting) over the GOP framebuffer (`/dev/dri/card0`), with handover to native drivers | `drivers/gpu/firmware/gop-kms`, `sys/drm` | Supported |
| `vgapci` | Any PCI VGA function (class 0300h) | FreeBSD's generic display attachment (place in the tree, `devinfo` name). Maps only the register aperture for a `drmn` child, so firmware decoding and the GOP framebuffer stay | `drivers/gpu/vgapci` | Supported (QEMU, X870E) |
| `drmn` (`amdgpu`), RDNA2 | Radeon 610M `1002:164e` (X870E; B650E's same family); Navi 22 `1002:73df`, one DisplayPort monitor, there at the start or later (after a reset of the whole chip a fault in Mesa leaves Sway's desktop black for a while) | Child of `vgapci` (`drmn` is FreeBSD `drm-kmod`'s node name): firmware, HDMI modes and hot plug, graphics/compute/DMA engines, reset, render node for `radeonsi` | `drivers/gpu/amd/{drmn,amdgpu,kms}`; `specs/amd-rdna2`; [radeon](../graphics/radeon.md) | Supported on the X870E (Sway, OpenGL with stock packages, faster than `drm-kmod` in glmark2); Experimental (Navi 22 on the Z690-A: Sway to 144 Hz); Planned (Vulkan capture, modes above 148.5 MHz on the 610M) |
| `drmn` (`amdgpu`), Southern Islands | Mac Pro's two D700 (Tahiti XT `1002:6798`) | Engines, power management, render node, display modes and hot plug | `drivers/gpu/amd/{drmn,amdgpu}`; [southern-islands](../graphics/southern-islands.md) | Experimental (runs on the Mac Pro; state in that document) |
| `drmn` (`nvgpu`) | RTX 4070 (`AD104`); the B650E's 5070 Ti not covered | Identifies the chip, reads VBIOS and firmware, runs the security microcode's FRTS command on request (`dev.drmn.N.{flush_page,gsp_reset,frts}`) | `drivers/gpu/nvidia/{drmn,nvgpu}`; `specs/nvidia-nova` | Experimental; GSP boot and after Planned |
| `drmn` (`i915kms`) | Intel UHD 630 `8086:3e91` | Display (HDMI; DisplayPort on the host only), `iris`, `anv`, video decode with stock packages, clock scaling and sleep; `dev.drmn.N.{display,registers,ggtt,engines}` | `drivers/gpu/intel/{drmn,i915}`, `drivers/gpu/common/displayport`; [intel](../graphics/intel-uhd630.md) | Experimental (as fast as `drm-kmod`; no DisplayPort monitor tried) |
| `virtio-gpu` (`vtgpu`) | QEMU | 2D KMS and 3D (Venus/virglrenderer), host-visible blobs, fences, dma-buf | `drivers/gpu/virtio/gpu` | Supported (2D: Sway on both architectures); Experimental (Venus, Mesa built by hand) |
| `linlondp` + `sky1-dp-tx` | Sky1 | Linlon-D6 (Mali-D71/Komeda) display unit (`CIXH5010`), five Trilinear DisplayPort 1.4 transmitters (`CIXH502F`), USB-C/DP combo PHY, eDP panel (`CIXH5040`), backlight (`CIXH5041`) | `drivers/gpu/{arm/linlondp,cix/sky1-dp-tx,cix/sky1-dp,cix/sky1-usbdp-phy}`; `specs/linlon-dpu`, `specs/sky1-dp-tx`; [sky1-display](../graphics/sky1-display.md) | Supported on the board (4K60, hot plug); Planned (eDP panel and backlight, not attached on this board; second pipeline) |
| `panthor` | Sky1; RK3588 (G610) later | Immortalis-G720 CSF GPU (`CIXH5000`): firmware, scheduler, GPU MMU, tiler heap, render node; off when idle | `drivers/gpu/arm/panthor/{driver,hw}`; `specs/panthor`; [panthor](../graphics/panthor.md) | Supported on the board with a patched `libdrm` (stock packages do not find it); `panvk` built by hand |
| `msm` (MDSS DPU + DP) | Q8B | Dual-MDSS v8.1 display (`0x0ae00000`), 4 DP/eDP, `DISP_CC_0`, QMP V5 combo PHYs | `drivers/gpu/qualcomm/dpu/hw` (`qcom_dpu`), in the module `msm`; `specs/qcom-mdss-dpu` | Experimental: the display firmware left running is taken over, in firmware's mode. On the Q8B (2026-12-31, 1680x1050 through the CH7218A to HDMI) the `msm` card replaces the firmware framebuffer card at attach, with one controller, one plane and the connector `HDMI-A-1`; the mode is read from the DisplayPort controller and its rate measured from frame interrupts (59.96 Hz); flips take a frame each (`tests/graphics/kmsflip.c`; Sway on the one card, drawing with freedreno, 599 frames in 10 s); the console is shown again when the last program closes the card, and three rounds of starting and stopping Sway left free memory as it was. The monitor's EDID is read at attach over the DisplayPort controller's side channel, through the CH7218A, and is the connector's (`dev.msm.0.edid` reads it again). `dev.msm.0.display` shows the pipeline's registers. Setting another mode, hotplug, a cursor plane, display power management and the other outputs are Planned |
| `msm` (Adreno 690) | Q8B | GPU (`QCOM0636`, `0x03d00000`), GMU (`a660_gmu.bin`), HFI DVFS, GPUCC, per-process SMMUv2 (`0x03da0000`), PAS 13 zap shader | `drivers/gpu/qualcomm/adreno/{hw,driver}`, the module `msm`, `platform/qualcomm/cmddb`; `specs/adreno-a690` | Experimental. On the Q8B (2026-12-31) `msm0` attaches and touches nothing; `dev.msm.0.power=1` powers the always-on domain and its clocks, and `dev.msm.0.smmu=1` programs the graphics SMMU for the core (a bank with two tables) and the management unit, with empty tables and fault interrupts; 0 undoes each. Three rounds of both ran there with every value as the specification gives it, no fault and no reset. `dev.msm.0.gmu=1` loads the management unit's firmware (`/boot/firmware/qcom/a660_gmu.bin`, not shipped), starts it and asks for the core's highest level; 0 stops it. Three rounds ran on the Q8B (2026-12-31): firmware 3.1.10, levels computed from the board's Command DB, every message answered, no SMMU fault. The unit's own interrupts are not taken (they are level-triggered and in no table): `gmu_status` reads what they would report. `dev.msm.0.core=1` starts the 3D core after it: the microcode (`qcom/a660_sqe.fw`), the ring, the zap shader the secure world authenticates (`qcom/sc8280xp/LENOVO/21BX/qcdxkmsuc8280.mbn`, named by the platform description; neither file is shipped), and one submission with no commands of a process's; `core_status` says how it went. Three rounds ran on the Q8B (2026-12-31): the zap shader authenticated, the core left its secure mode, and each submission's fence came back within a millisecond with its interrupt; the core stopped with the unit each time, with no fault. The render node (`dri/renderD<N>`, driver name `msm`, version 1.12) takes Mesa's requests: buffers with addresses in the process's own page table, submissions to the one ring with fences, sync objects and sync files, and a restart of the graphics processor when a submission hangs it; the first request starts the hardware. `tests/user/msm.c` passed on the Q8B (2026-12-31): 202 submissions from a process's own table, the graphics processor's stores read back, no SMMU fault. Mesa 26.2.2's freedreno, built for the board with `tools/mesa/002-freedreno-freebsd.patch` and used with the libdrm of `tests/graphics/panthor/libdrm-platform`, draws on it (`FD690`, OpenGL ES 3.2; a windowless program drew and read back 6,000 frames). An endless shader is given up after about a second and the graphics processor restarted, with another program's 30,000 frames drawn correctly through it (`tests/graphics/gl_hang.c`, `gl_still.c`). Sway draws with it on the firmware's display (`WLR_RENDER_DRM_DEVICE`, and `tools/mesa/003-freedreno-scanout-height.patch` for the 1680x1050 mode). In Sway on the card's own display (2027-01-01) glmark2 runs on freedreno and vkmark on Turnip, which needs submissions of no commands. The 3D core and the render node are Planned |
| `k3-display`, `pvr` | BPI-SM10 | SpacemiT K3 display (DP 1.2 / DSI), PowerVR BXM-4-64 (`rogue_36.56.104.183_v1.fw`) | `specs/spacemit-k3` (16) | Planned |

### 3.8 Video, NPU and audio

| Driver | Target | Content | Crate / spec | Status |
|---|---|---|---|---|
| `linlon-vpu` | Sky1, SpacemiT K3 | Linlon v52_v76 codec (`CIXH3010`): session MMU, firmware queues, V4L2 memory-to-memory ABI | `specs/linlon-vpu`, `specs/spacemit-k3` (18) | Planned |
| `zhouyi-npu` | Sky1 | Zhouyi X2 NPU (`CIXH4000`, `0x14260000`), `/dev/aipu` | `specs/zhouyi-npu` | Planned |
| `hdac`/`hdacc`/`hdaa`/`pcm` | PCI class 0403h: QEMU, X870E (`10de:22bc`, `1002:1640`, `1022:15e3`), OptiPlex (`8086:a348`), Z690-A, Mac Pro (`8086:1d20`, `1002:aaa0`), RX 6750 XT (`1002:ab28`) | Controller, codecs, function groups configured as FreeBSD's `hdaa`; a `pcm` per sound device with `sound(4)` and `/dev/sound` | `drivers/sound/hda/{driver,hw}`, `sys/sound`, `lib/pcm`; [audio](../devices/audio.md) | Supported (QEMU, X870E); Experimental (the Mac Pro's speaker, the Z690-A's front jack, and DisplayPort on the D700 and the RX 6750 XT play; other jacks and inputs not tried); Planned (idle power) |
| `uaudio` | USB Audio Class 1 (Sound Blaster X-Fi Go! Pro) | Descriptors, alternate settings, isochronous transfers, unit chain, unplug, aggregate devices (`kern.abyss.snd_aggregate`) | `drivers/usb/uaudio`, `lib/pcm` | Supported; Planned (Class 2, 24-bit) |
| `sky1_audss` + `hdac` | Sky1 | Audio clocks and resets, HD Audio `CIXH6020`, ALC269 | `platform/cix/sky1/audss`; `specs/sky1-audio` | Experimental (analog plays, the headphone jack is sensed, by polling); Planned (DisplayPort sound and its jack sensing, via 5× I²S, DMA-350, HiFi5 DSP) |
| `snd_dummy` | No hardware | Plays into nothing, records silence at clock pace, as FreeBSD's | `drivers/sound/dummy` | Supported |
| `qcom-iris-vpu` (in `msm`) | Q8B | Iris VPU 2.0 (`0x0aa00000`): PAS 9, videocc, HFI Gen2, V4L2 | `drivers/gpu/qualcomm/iris/hw`, `drivers/gpu/qualcomm/adreno/driver`; `specs/qcom-iris-vpu`; [facts](radxa-dragon-q8b/vpu.md) | Experimental. On the Q8B (2027-01-01) `dev.msm.0.video` switches its rails, domains and clocks on and off, and the wrapper's version is read; its two SMMU streams are translated (bank 8); its firmware is loaded by the secure world, starts and answers the first messages with its version (`video-firmware.2.4.2`), read in its interrupt; decoder sessions run from inside the kernel decode H.264 streams of 320x240 and 1280x720 exactly (`video=5` to `7`); programs decode H.264, HEVC and VP9 (8 bits) through `/dev/video0` ([video codecs](../devices/video-codecs.md)), stock FFmpeg's `*_v4l2m2m` decoders among them, with the pictures of a software decode; 10-bit streams (`P010`), a change of size within a stream, seeks, and pictures in buffers passed by descriptor work the same way; programs encode H.264 and HEVC from NV12 through `/dev/video1`, 320x240 to 1920x1080, the test program and FFmpeg's `*_v4l2m2m` encoders; once loaded the firmware stays powered until restart |
| `qcom-fastrpc` | Q8B | Compute DSP (Hexagon v68): PAS 18, GLINK, 14 SMMU banks, `/dev/fastrpc-cdsp*` | `specs/qcom-fastrpc`; [facts](radxa-dragon-q8b/npu.md) | Planned |
| `qcom-audioreach` | Q8B | AudioReach over ADSP GLINK, SoundWire, WCD9385 | `platform/qualcomm/{spf,lpass}` (`qcom_spf`, `qcom_lpass`); Qualcomm's BSD-3-Clause headers (github.com/AudioReach) and topology (github.com/linux-msm/audioreach-topology); `specs/qcom-sc8280xp` (05) for the rest | The sound service's state is Experimental (Q8B, 2026-12-27: reports ready at boot); so are the sound hardware's power and clocks, the SoundWire links and the codec's identity (both links answer at boot); so is headphone playback (2026-12-27: heard on both sides); jack detection and stopping the links when idle work; recording Planned |
| `spacemit-i2s` | BPI-SM10 | K3 I²S | `specs/spacemit-k3` (12) | Planned |

## 4. Orange Pi 6 Plus (CIX P1 / Sky1)

The ARM64 Tier 1 physical machine. Ground truth: `tests/corpus/opi6p/` (FreeBSD and Linux) and
`tests/corpus/acpi/opi6p/`; FreeBSD bring-up notes in [orangepi-6-plus/](orangepi-6-plus/README.md).

### 4.1 Rules

- **Ask before every use**, even ssh: the board is lent back and forth with another project, which has partitions and
  boot entries on the same disk. Addresses and boot entry numbers are in the `hardware-run` skill's
  `references/machines.md`.
- **May write only** `nda1p1` (`abyssefi`) and `nda1p2` (`abyssroot`) of the Samsung 990 PRO 1 TB (serial
  `S7LANU0Y715456L`). **Never write** the Crucial P3 (ESP, Ubuntu, FreeBSD). FreeBSD stays the default boot; AbyssBSD
  is booted by BootNext from FreeBSD through the EFI entry "AbyssBSD (Samsung)" (`Boot000C`; `Boot0007` is another
  project's).
- **Never read `/dev/mem` under FreeBSD** (it panics). ACPI tables come from Linux's sysfs. Stock FreeBSD's graphics
  driver resets the board.
- **Read before experimenting.** Hangs cost power cycles. Every risky step starts from the Linux and FreeBSD ground
  truth, with the serial console attached and the watchdog armed.
- **Nothing special:** no board-specific settings. A board setting means a driver bug.
- It sometimes jams on a software restart (about 5 in 150): no serial output, only a power cycle helps. BootNext
  survives it. Keep restarts few.
- Access: DHCP (check the host key). Ubuntu: user `jkane`, key login, passwordless `sudo`. FreeBSD: `jkane`, then `su`;
  root ssh is refused, and the console is `ttyv0` only, so the serial header is silent under it.

### 4.2 Facts

| Item | Fact | For AbyssBSD |
|---|---|---|
| SoC | CIX P1 (CD8180, "Sky1"): 12 Armv9.2 cores, 4× A720 2.6 GHz + 4× A720 2.5 GHz + 4× A520; 32 GB. Five PPTT clusters; Linux's capacities: CPUs 0-1 1024, 2-5 (A520) 279, 6-7 905, 8-9 866, 10-11 984. Boot CPU MPIDR `0xA00` | Three core classes need capacity-aware placement (PPTT + `_CPC`); the MADT efficiency class is 0 everywhere. PAC, BTI, MTE, SVE available |
| Firmware | UEFI, ACPI only: MADT, GTDT, IORT, MCFG, PCCT, PPTT, SDEI, DBG2, CSRT, DSDT + 2 SSDTs. **No SPCR** | Early console falls back to **DBG2** (COM2, `ARMH0011` at `0x40d0000`) |
| Exception level | UEFI enters the kernel at **EL2**, VHE capable, no vendor hypervisor | The entry path installs an EL2 stub and drops to EL1 |
| FP/SIMD | **SVE** | `FpuState` saves SVE state, `AT_HWCAP`/`AT_HWCAP2` advertise it, vector length restored after core power-down |
| Interrupts | GICv3 + ITS (GICv4.1), 512 SPIs. Arm erratum 2941627 applies (Linux works around it) | Investigate before relying on the ITS under load |
| Timers | Generic timer 1 GHz; GTDT has **no memory-mapped timer**; core timers **stop in `_LPI` power-down** | Deep idle needs the CIX GPT (`CIXH1007`, 25 MHz); until then idle uses WFI only |
| Idle / DVFS | `_LPI` (WFI, core off, cluster off) via PSCI. `_CPC`: SystemMemory desired-perf (SCMI fastchannel), FFixedHW AMU counters | CPPC driver works. `_LPI` is not built; the firmware leaves its context-lost flag clear, so use the PSCI state-type bit |
| Clocks / power | Power domains are ACPI power resources (`_PR0`/`_PR3`) writing SoC registers. Clocks are **AML methods that speak SCMI themselves**: `\_SB.CCLK` (`CIXHA010`: `GCLK`, `SCLK`, `CLKD`, `CLKC`) calls `\_SB.PMMX`, which writes SCMI messages under a PCC header (signature `0x50434303`) into a `SystemMemory` mailbox at `0x065D0000` that no `_CRS` covers, serialized by AML mutex `MBXM`. Thermal `_TMP` reads SCMI sensors the same way. No PCC operation region; the PCCT's one subspace (type 2, memory `0x83BF1280`, doorbell in `MBX6`) is separate | The AML interpreter needs `SystemMemory` regions, mutexes, `Sleep` and power resources; no OS mailbox driver is involved. The OS's SCMI agent (`\_SB.SCMI`, `MBX6`/`MBX7`) is a separate channel |
| Lookup tables | `\_SB.REST` (`CIXA1019`) marks CIX's AML tables: `CLKT` (183 clock lines, SCMI IDs via `\_SB.CCLK`), `RSTL` (109 reset lines on `RST0` `CIXHA020`, `RST1` `CIXHA021`, audio's `ADSS.ARST`), `RSNL` (130 resource names; type 0x200 counts memory ranges, 0x400 interrupts), `DLKL` (37 device links, flags 0), `RSVL` (no-map carveouts `DMA1` `0xD0000000`, `HDA` `0xD0700000`, 7 MiB each, `DSP` `0xCDE08000`, 1 MiB). An entry names its consumer: `DMA1`'s `CLKT` holds `DMA0`'s clock | `platform/cix/sky1/description` turns clock, reset and link entries into required device-graph edges ([model.md](../drivers/model.md)) |
| AML quirks | DSDT references nonexistent `I2C0.UXC0`–`UXC3`; "Could not update all GPEs" | Unresolved references are a logged, non-fatal error, never a panic |
| PCIe | ECAM (MCFG), 3 `PNP0A08` root ports | Generic ECAM host |
| Storage | Two NVMe behind SMMUv3, relaxed ordering off. Crucial P3 500 GB: ESP, Ubuntu, FreeBSD 16-CURRENT, swap. Samsung 990 PRO 1 TB: AbyssBSD's (512 MB `abyssefi`, 255 GB UFS2 `abyssroot`) | Without the SMMU (firmware leaves bypass), DMA to RAM at `0x80_0000_0000` lands elsewhere and hangs the board; AbyssBSD translates PCIe DMA ([iommu.md](../drivers/iommu.md)) |
| Network | 2× RTL8126 5 GbE | `rge` |
| USB | 10 xHCI hosts as `PNP0D10` (not PCI) | xHCI attaches via ACPI and PCI |
| Watchdog | SBSA generic (GTDT). Writing the refresh frame **does not refresh** it; refresh through `WOR` | |
| Persistent log | **The RAM log ring does not survive a reset**: the loader gets the same pages back zeroed, also after a reset straight back into AbyssBSD with the ring cleaned (`DC CIVAC`), and after `SYSTEM_RESET2` type 0 (the kernel and FreeBSD use `SYSTEM_RESET`). What clears them is not known. No `ERST` | No `PREVLOG.TXT` on this board: panics and output after `syslogd` stops are seen only on serial |
| Console | 10-pin 3.3 V debug header: UART2 pin 1 TX, pin 3 RX, pin 5 GND. GOP 1920×1080 | A USB-TTL adapter is the primary bring-up console (`/dev/ttyUSB0` 115200 when cabled) |
| RTC | UEFI `GetTime` works under Linux; FreeBSD's first read at boot failed with `EIO`. Epson RX8900 (`RX008900`) at 0x32 on I2C3 (400 kHz) | `efirtc` and `rx8803` register at 1 s resolution, `efirtc` first, so the RX8900 gives boot time if `GetTime` fails. Its voltage-low flag means a lost time |
| USB-C PD | RTS5453 (`CIXH200D`) at 0x30 (`_UID` 1, port 0) and 0x31 (port 1) on I2C7 (100 kHz); shared level-low `GpioInt` on S5 GPIO 0 line 7 | `rts5453` polls each second and acknowledges changes; port 0 reads `73 00 02 00 00` (USB 3, reversed, host, sink) |
| AML regions | No `GenericSerialBus` or `GeneralPurposeIo`: `EC0` (`CIXHA015`, battery, AC) drives I2C6 through `SystemMemory` under mutex `AMTX`, so `I2C6` is hidden (`_STA` 0). Most `_STA` methods read firmware variables at `0xFFFE0000` (`GETV`) | The region handlers serve nothing here |
| Graphics and sound | Immortalis-G720, Linlon display, HDA (ALC269VC) | `panthor`, `linlondp`, `hdac` |
| No driver | Zhouyi NPU, Mali-V codec, USB-C DisplayPort alternate mode | |

## 5. AMD64 Ryzen 9 7900X / X870E AORUS ELITE WIFI7

The AMD64 Tier 1 physical machine.

### 5.1 Rules

- **May write only the second NVMe** (`nda1`), the WD PC SN740 256 GB, serial `24413C804394`. Identify it by serial
  number, never by device name; `xtask deploy` refuses any other target.
- **Never touch** the Samsung 980 PRO (Fedora's system disk), the 2× WD 8 TB (`md0`) and HGST 6 TB (`md1`) disks
  (user data), Fedora's ESP or Fedora's boot entry. The storage stack attaches them read-only through v1.0.
- No serial console. Its installed AbyssBSD root is encrypted: every boot of `nda1` waits for the owner's passphrase;
  use the live stick for unattended work.
- Fedora: `sudo` needs the user's password, so root steps go through a script the user runs.

### 5.2 Facts

| Item | Fact | For AbyssBSD |
|---|---|---|
| CPU | Ryzen 9 7900X (Zen 4): 12 cores / 24 threads, 2 CCDs. AVX-512, FSGSBASE, INVPCID, SMEP, SMAP, UMIP, PKU, RDSEED, SHA, VAES, CPPC. **No LA57, no TSC-deadline** | 4-level paging; AVX-512 XSAVE state; one-shot LAPIC timer calibrated against HPET/TSC; topology from CPUID `0x8000001E`/`0x80000026` (no PPTT) |
| Memory | 96 GB DDR5 | |
| Firmware | AMI UEFI F2, Secure Boot disabled (setup mode) | The unsigned loader boots. AbyssBSD adds its own boot entry and never edits Fedora's |
| Firmware quirk | `ExitBootServices` **never returns** if the memory map holds an OS-defined memory type (`0x8000_0000` and up): exit-time events run, then it stops with no exception. Linux's EFI stub uses only standard types | The loader allocates **only `EfiLoaderData`** (`EfiLoaderCode` for the kernel image) and relabels handoff data and log ring by address range in the map it hands over (`boot/loader-efi/src/tracked.rs`). Do not reintroduce OS-defined types |
| Firmware quirk: file writes | `EFI_FILE_PROTOCOL.Write` of some large buffers (about 180 KB from `0xcbee00040` in one call) returns `EFI_UNSUPPORTED` with 0 bytes taken, after allocating the file and writing part of it; after `Close` the entry stays size 0 and the clusters are lost. 32 KiB calls, or one call from a page-aligned copy below 4 GiB, succeed | The loader writes in 32 KiB pieces and deletes a file not written whole. What exactly is refused is not known |
| ACPI | MADT, FADT, FACS, DSDT, 15 SSDTs, HPET, MCFG, IVRS, BGRT, TPM2, VFCT, WDRT, WSMT, FPDT, FIDT. No SPCR | Large AML corpus; WDRT gives the watchdog; IVRS describes AMD-Vi |
| Interrupts | Firmware leaves the APIC in **xAPIC** mode (no x2APIC in CPUID); IOAPIC, MSI/MSI-X | The APIC driver supports xAPIC MMIO and x2APIC MSRs |
| Timers | Invariant TSC, HPET, LAPIC | TSC is the timecounter, HPET calibrates |
| CPU frequency | MSR-based CPPC (`_CPC` is all fixed-hardware MSRs `0xC00102B0`–`B4`); highest performance of CPU0 196 | `hwpstate_amd` enables CPPC on all 24 CPUs and programs the request as FreeBSD (EPP 0, min lowest, max = desired = highest). `dev.cpu.N.freq` from APERF/MPERF (4.4–5.6 GHz); `dev.hwpstate_amd.N.{epp,minimum_performance,maximum_performance,desired_performance}` change it (maximum 100 gives 3.4 GHz, 60 gives 2.0 GHz) |
| Temperatures | SMN (`k10temp` on Linux); ACPI has only a dummy zone (`TZ10`, constant 17 °C) | `amdsmn`, `amdtemp` under `hostb0`: `dev.amdtemp.0.core0.sensor0` (Tctl), `ccd0`/`ccd1`, `dev.cpu.N.temperature`. Idle Tctl 51 °C (dies 40), 95 °C within 14 s of all-core load |
| Display | Boot VGA is the RTX 4070 (`10de:2786`); iGPU Radeon 610M | GOP is the primary console; `amdgpu` drives the 610M; the 4070 is only identified |
| Storage | NVMe 0: Samsung 980 PRO 2 TB (Fedora). `nda1`: WD PC SN740 (`24413C804394`): AbyssBSD ESP, swap, root (`abyssefi`, `abyssswap`, `abyssroot`), stock FreeBSD 15.1 (`fbsdefi`, `fbsdroot`) and ZFS test pool `abyszfs`. AMD 600 AHCI ×2 | |
| Network | RTL8125D 2.5 GbE (`10ec:8125` rev `0c`, XID 688, hw rev `0x68800000`, FreeBSD `MAC_R25D_1`); MT7925 Wi-Fi 7 | `rge` programs RTL8125D_1 (`_2` host-tested only). Wi-Fi out of scope |
| USB | AMD 800 chipset xHCI ×2, CPU xHCI ×3, ASM4242 USB4 + xHCI | xHCI on PCI. USB4 tunneling out of scope |
| Serial | No SPCR; FCH UARTs (`AMDI0020` ×5) and `PNP0500` ×4, no known rear COM port | No serial console |
| Sound | HD Audio ×3 (ALC1220, RTX 4070, Radeon) | `hdac` runs all three |
| TPM, SMBus | TPM 2.0 (command-buffer interface, started through ACPI); SMBus `1022:790b` revision 71h with the DDR5 modules' SPD5118 hubs at 0x51 and 0x53. Firmware leaves page 7 selected in them (register `0x0b`), and their other registers then read 0, under stock too | `tpmcrb`, `intsmb` run both, and detach and attach again |
| Other | PSP/CCP, I²C `AMDI0010`, GPIO `AMDI0030` | No driver |

### 5.3 Console strategy without serial

1. GOP framebuffer console (on the RTX 4070's output).
2. Persistent log ring in a loader-reserved RAM region surviving a warm reset; the next boot saves it to
   `\EFI\ABYSS\PREVLOG.TXT` on the media NVMe's ESP, readable from Linux or `xtask`.
3. AMD FCH watchdog (`amdsbwd`): nothing arms it at boot; armed with `watchdog -t 16` it resets the
   machine, and the log survives. The next boot does not log the driver's line for an expiry.
4. Optional: a polled transmit-only UDP log over the RTL8125, or a PCIe 16550 card found through UEFI PCI I/O.
5. A USB keyboard works at the console and for login.

### 5.4 Access and boot

- Stock FreeBSD 15.1 (performance baseline) is first in the boot order. AbyssBSD has its own ESP and UEFI entry
  (`Boot0003`), selected with BootNext (`efibootmgr -n`), so a failed boot falls back on reset to stock FreeBSD.
  Entry numbers: `0002` stock FreeBSD, `0001` Fedora, `0003` AbyssBSD on `nda1`, `0004` the USB stick (whose number
  changes; read `efibootmgr`). From Fedora, `sudo efibootmgr -n 0003`, without `-b`.
- Fedora 44 stays as the Linux ground truth.
- Stock FreeBSD's loader on `fbsdefi` is **not the release's**. The release loader opens every partition of every disk
  to look for a pool before reading settings, so it stops for the passphrase of an encrypted one, and it cuts each
  `loader.env` line at 127 characters, too short for `uefi_rootdev` with an NVMe partition path (naming the root by
  disk number breaks when a USB stick shifts numbers). The installed one is release/15.1.0 `stand` built with
  `MK_LOADER_ZFS=no MK_LOADER_GELI=no` and `char buf[128]` in `boot_parse_arg` (`sys/kern/subr_boot.c`) made 256.
  `/EFI/freebsd/loader.env` on `fbsdefi` names the root by the partition's full path, which `LocateDevicePath` needs
  (`efibootmgr -u` prints a short one that never matches; the loader leaves its start in `LoaderDev`). The release
  loader is beside it as `/EFI/BOOT/BOOTX64.STOCK`. Moving the disk to another slot changes the path. Kernel and
  userland are the release's.

## 6. AMD64 Ryzen 7 9700X / ASRock B650E Taichi Lite

The development workstation (Fedora 44). Surveyed read-only from Linux; AbyssBSD is not verified on it.

**All internal NVMe and SATA drives hold host OS or user data and are never written.** AbyssBSD boots from removable
USB media and attaches internal disks read-only.

| Item | Fact | For AbyssBSD |
|---|---|---|
| CPU | Ryzen 7 9700X (Zen 5, family `0x1a` model `0x44`): 8/16, one CCD (32 MiB L3), full AVX-512 (incl. `vp2intersect`), FSGSBASE, INVPCID, SMEP, SMAP, UMIP, PKU, RDSEED, SHA, VAES, GFNI, MOVDIRI/MOVDIR64B, CPPC, x2AVIC. No LA57, no TSC-deadline | Uniform L3; one-shot LAPIC timer |
| Memory | 48 GB DDR5 (~46 GiB after iGPU carveout) | |
| Firmware | AMI UEFI 3.20, Secure Boot disabled (setup mode) | Boots the unsigned loader from USB |
| ACPI | MADT, BGRT, DSDT (~471 KB), FADT, FACS, FIDT, FPDT, HPET, IVRS, MCFG, 14 SSDTs, TPM2, VFCT, WSMT. No SPCR, **no WDRT** | `amdsbwd` must also probe via FCH LPC/PMIO registers or ACPI resources |
| Interrupts | **xAPIC** (no x2APIC in CPUID), IOAPIC, MSI/MSI-X | |
| Timers | Invariant TSC, HPET, ACPI PM timer, LAPIC | |
| CPU frequency | ACPI CPPC | `hwpstate_amd`, not run here |
| Display | Boot VGA: RTX 5070 Ti (`10de:2c05`); iGPU Radeon 610M (`1002:13c0`) | 610M is the family `amdgpu` drives on the X870E; not tried |
| Storage | WD Blue SN570 1 TB (`15b7:501a`, Fedora system); Samsung 990 PRO 4 TB (`144d:a80c`, NTFS data); AMD 600 AHCI (`1022:43f6`) + 2× ASM1061/1062 (`1b21:0612`) with a Samsung 840 EVO (NTFS) | Read-only |
| Network | Killer E3000 2.5 GbE (`10ec:3000` rev 06, RTL8125B family); AX210 Wi-Fi | Not driven: `rge` lists neither `10ec:3000` nor programs the RTL8125B |
| USB / Thunderbolt | AMD 600 xHCI (`1022:43f7`), CPU xHCI ×3 (`1022:15b6/b7/b8`), Maple Ridge TB4 bridge/NHI/xHCI (`8086:1133/1134/1135`), 2× ASM1074 hubs | |
| Serial | No SPCR; FCH UART and `PNP0500`. Carries an FT232 USB-UART (`0403:6001`) for target boards' consoles | GOP console and persistent log on the USB ESP |
| Other | TPM 2.0, PSP/CCP (`1022:1649`), HD Audio ×3 (`10de:22bc`, `1002:1640`, `1022:15e3`), SMBus (`1022:790b`) with DDR5 SPD5118 sensors, I²C, GPIO | Not driven |

## 7. AMD64 Intel Core i7-12700KF / MSI PRO Z690-A DDR4

The FreeBSD 15.2 build, test and bhyve benchmark server (`abyss-build`), and the Intel hybrid-core bare-metal
platform. It hosts CI, the bhyve gate, the P2–P6 performance gate (pinned to P-cores) and FreeBSD differential
tooling ([build-and-test.md](../dev/build-and-test.md)).

### 7.1 Rules

- **The two NVMe drives hold the CI/build server and Windows and are never written.** Bare-metal AbyssBSD runs from
  the Intel 240 GB SATA SSD (`ada0`; `abyssefi`, `abyssroot`).
- Bare-metal boots take CI down for everyone: agree a window and ask. `tools/z690a` has the install script.
- The server is shared: never load graphics drivers, read `/dev/mem` or mount `lindebugfs` there (a reset costs every
  run).

### 7.2 Facts

| Item | Fact | For AbyssBSD |
|---|---|---|
| Board | MSI PRO Z690-A DDR4 (MS-7D25) v1.0 | |
| CPU | i7-12700KF (Alder Lake, model `0x97`): 8 P-cores (CPUs 0–15, SMT) + 4 E-cores (16–19), 25 MiB L3. AVX2, FSGSBASE, INVPCID, SMEP, SMAP, UMIP, PKU, WAITPKG, GFNI, VAES, RDPID, IBT, `ARCH_CAPS` (`RDCL_NO`, `IBRS_ALL`, `MDS_NO`, `TAA_NO`), VT-x. **No AVX-512** | Hybrid topology (CPUID `0x1A`, `0x1F`); `RDCL_NO` allows skipping Meltdown page-table isolation ([performance.md](../dev/performance.md)) |
| Memory | 128 GiB DDR4 | Large map (>64 GiB) |
| Firmware | AMI UEFI 1.00, GOP 1024×768 | Boots unsigned loaders from USB |
| ACPI | XSDT, FADT rev 6, DSDT (~508 KB), 10 SSDTs, FIDT, HPET, MADT rev 5, MCFG, UEFI, NHLT, LPIT, DBGP, DBG2, **DMAR**, VFCT, TPM2, BGRT, PHAT, WSMT, FPDT. No SPCR | Intel client AML (`\_SB_.PC00`, `INT33A1`, `LPIT`); DMAR for VT-d later |
| Interrupts | Firmware enables **x2APIC** and **TSC-deadline**; IOAPIC (IRQs 0–119), MSI/MSI-X | The only reference x86 board on this path |
| Timers | Invariant TSC (~1.80 GHz ×2), **19.2 MHz HPET** (8 comparators), ACPI-fast 3.58 MHz, i8254, CMOS RTC, `efirtc` | HPET frequency differs from AMD's 14.318 MHz |
| CPU frequency | Intel HWP + `acpi_perf` | `hwpstate_intel`, not yet run here |
| Watchdog | 600-series TCO version 4 (`INTC1099`, SMBus `8086:7aa3`): ports `0x400`, on and locked by firmware; PM base `0x1800`. The sideband bridge does not show its address even when unhidden; the GPIO controller (`INTC1056`) puts the window at `0xe0000000` | **No hardware watchdog yet**: `ichwd` finds it, but the register with `NO_REBOOT` reads as ones (2026-12-26), so it does not attach. Either firmware closed the register, or it is not at the place the datasheet and the GPIO controller's window give. FreeBSD has no ID for it |
| Display | RX 6750 XT (Navi 22 `1002:73df`, behind `1002:1478/1479`); no iGPU | GOP console; `drmn` makes it a graphics card with a DisplayPort monitor, on which Sway runs |
| Storage | `nda0` WD SN850X 1 TB (Windows), `nda1` Samsung 990 PRO 1 TB (FreeBSD `zroot`), `ahci0` `8086:7ae2` with the SSD and `cd0` | See rules |
| Network | I225-V (`8086:15f3` rev 03, 4 queues, 5 MSI-X) | `igc` runs on it |
| USB | Intel 600 xHCI (`8086:7ae0`, 32-byte context, 64-bit DMA), HID keyboard and mouse | |
| Other | eSPI `8086:7a84`, SPI `7aa4`, GNA `464f`, PMT `467d`, HECI `7ae8` | Not driven |

Access: FreeBSD 15.2, user `jkane`, `doas`, alias `abyss-build` (address from DHCP).

## 8. RV64 Banana Pi BPI-SM10 (SpacemiT K3)

The RV64 physical reference board, on order. RV64 itself runs in QEMU. Facts come from
`~/Projects/OS/chinese-wall/specs/spacemit-k3/`; **nothing here has been checked on hardware**.

### 8.1 Decisions and rules

- **UEFI with ACPI only**, through SpacemiT's K3 edk2 port (`spacemit-com/edk2-platforms`, branch `k3`); never the
  shipped U-Boot and devicetree. How the firmware gets onto the board (SPI NOR or a payload from SD) is decided once the
  recovery path has been tried. If it cannot be made to work, the board drops to Tier 2 and RV64 stays QEMU-only.
- **Firmware owns the SoC plumbing:** clocks, resets, pads, power domains and PMIC regulators change only through ACPI
  methods or RPMI over SBI MPXY. No K3 clock or pin driver unless the ACPI tables leave no other way, recorded first as
  a firmware gap.
- Untouched until FreeBSD riscv64 userland runs end to end in QEMU. **Before writing anything to it, dump the SPI NOR
  and save the U-Boot environment**, so it can be returned to shipped state.
- Only harts 0–7 (X100) are used; the A100 harts 8–15 differ in vector length, lack H, and stay stopped.

### 8.2 Sv39

The board's OpenSBI traps accesses to the power and clock controller (APMU) and handles them only with `satp` in Sv39 or
Bare mode; under Sv48 or Sv57 they fail, clock gates included. CPU nodes declare Sv39 only and the UEFI build caps its
MMU there. So RV64 supports **Sv39, with Sv48 chosen at boot where the machine allows it**, as FreeBSD's
`pmap_bootstrap` does. The loader chooses: Sv48 if the firmware runs in it or a deeper mode, or if the processor takes it
when tried; else Sv39. RV64's kernel layout fits Sv39's 256 GiB and is used in both modes ([architecture](../overview/architecture.md)
§4). Its direct map of 128 GiB covers this board's memory (32 GB from `0x1_0000_0000`). The boot cases run in both.
Open: whether ACPI methods reach the APMU by memory access (covered by the trap) or only through RPMI.

### 8.3 Facts

| Item | Fact | For AbyssBSD |
|---|---|---|
| Board | K3-CoM260 module on the "K3-COM260 KIT" carrier (schematic V2.0); module EEPROM `product_name` `k3_com260_ifx` | Record the carrier revision on arrival: V1.0 swapped console TX/RX |
| CPU | Harts 0–7: X100 (RV64, 256-bit V, H, AIA `smaia`/`ssaia`), two clusters. Harts 8–15: A100 AI cores, 1024-bit V, no H | Vector state sized per hart class if A100s are ever used |
| Memory | 8/16/32 GB LPDDR5 at `0x1_0000_0000` | Size from the UEFI map, never a constant |
| Shipped firmware | Boot ROM → SPL → OpenSBI (SBI 2.0, RPMI) → U-Boot with devicetree, 8 MiB SPI NOR; no UEFI. A recovery (flashing) pin on the button header | Not usable as shipped |
| Needed firmware | edk2 port: DSDT, MADT, RHCT, MCFG, PPTT, SPCR | Tables join `tests/corpus/acpi/bpi-sm10/` |
| Interrupts | Supervisor APLIC (`0xE0804000`, 512 sources) delivers **only in MSI mode** via S-level IMSIC (`0xE0400000`) | FreeBSD's APLIC driver is direct-mode only |
| Timer, IPI, SMP, reset | SBI (timer, IPI, HSM, SRST), ACLINT behind firmware | As on QEMU `virt` |
| Firmware services | RPMI over SBI MPXY: some regulators, RTC, power key | An RPMI provider backs `PowerDomain` etc. ([model.md](../drivers/model.md)) |
| Console | UART0 (`0xD4017000`), ns16550, 32-bit stride, 115200 8N1, 3.3 V on the 12-pin button header (pin 3 RX, 4 TX) | The 16550 driver with SPCR's access width |
| Storage | 128 GB UFS; SD (card detect GPIO 4); M.2 2280 (PCIe Gen3 x4) and 2230 (x1) | NVMe in the 2280 slot is the boot disk |
| Network | RTL8211F (RGMII, MDIO 1) on DW EQoS at `0xCAC82000`; RTL8852BE Wi-Fi in the E-key slot | EQoS with MDIO child bus; Wi-Fi out of scope |
| USB | VL817 hub on USB3 port B (shares a lane with PCIe); USB-C dual role with FUSB301 at I2C0 `0x25` | DWC3 host as xHCI; check whether firmware describes the hub GPIOs |
| PCIe | ECAM in MCFG | Generic bridge, if firmware trained the links |
| IOMMU | Standard RISC-V IOMMU at `0xC0F00000`, disabled in the vendor devicetree | Later |
| Graphics, video | DP 1.2 (DP1), DSI header; PowerVR BXM-4-64 (BVNC 36.56.104.183, `powervr/rogue_36.56.104.183_v1.fw`, MIT-usable driver and firmware); Linlon codec | GOP console if the edk2 port drives DP |
| Other | Watchdog (`0xD4014000`, K1/MMP), RTC (`0xD4010000`, also RPMI), carrier EEPROM I2C1 `0x50`, CAN-FD, fan header, power MCU | Watchdog early |

**No FreeBSD on this board:** its riscv64 kernel is devicetree-only and lacks APLIC MSI mode. There is no FreeBSD ground
truth or performance baseline there; Linux on the shipped firmware is the reference, as observation only. Open:
[performance.md](../dev/performance.md) has no RV64 rule. The likely one: compare with FreeBSD riscv64 in QEMU, and record
but not gate on the board. It must be written before RV64 exits.

## 9. AMD64 Mac Pro (Late 2013)

The first Tier 2 physical machine (`MacPro6,1`). AbyssBSD runs from a dedicated USB disk; **the internal SSD holds
macOS and is never written**, and it is **never restarted with `shutdown -r`**. Profile, rules and driver work:
[macpro.md](macpro.md).

## 10. AMD64 Dell OptiPlex 3060 Micro

Tier 2. Core i3-8100T, UHD 630, RTL8168H, Realtek ALC255; survey in `tests/corpus/opt3060/`.

- AbyssBSD is its only system, on the internal SATA SSD (UFS root), installed from the USB stick with `cargo xtask install`.
  It serves as a test bench without a screen.
- The firmware makes its own boot entries, `UEFI:` and the disk's name, for `EFI/BOOT/BOOTX64.EFI`, and puts a USB stick
  that is plugged in before the SSD.
- It has no working watchdog (the sideband bridge has no address), so a hang needs the power button.
