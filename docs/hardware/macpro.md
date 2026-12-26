# Mac Pro (Late 2013)

Status: partly built

The Mac Pro `MacPro6,1` (A1481) as a Tier 2 AbyssBSD machine: its facts, the rules that keep it safe, what runs, and what
is left. It is checked for correctness, booted at milestone exits, and has no performance gate.

## 1. Profile and ground truth

Ground truth from FreeBSD 16-CURRENT and macOS 12.7.6 is in `tests/corpus/macpro61/` (raw ACPI tables in
`tests/corpus/acpi/macpro61/`). The FreeBSD-fork project (`https://github.com/JamesKane/AbyssBSD`; mirrors in
`~/Projects/OS/forks/`) measured this unit; its thermal work is restated in §2. Still missing from the capture:
`bless --info`; macOS reports the display on framebuffer port 5 (`DP6`) of the GPU at bus 6.

| Item | Fact | For AbyssBSD |
|---|---|---|
| Model | SMBIOS maker `Apple Inc.`, board `Mac-F60DEB81FF30ACF6` (`j90`) | `platform/apple/mac/description` matches the maker |
| CPU | Xeon E5-2697 v2 (Ivy Bridge-EP, 12/24), TjMax 99 °C. Other configurations: E5-1620/1650/1680 v2. AVX, no AVX2. Firmware leaves x2APIC on | x86-64-v2 holds; single socket |
| Memory | 64 GB DDR3 ECC (four slots) | Size from the map |
| Firmware | Apple EFI 64-bit, system table **1.10** plus GOP. CSM present, no Secure Boot, no T2. Boot ROM `481.0.0.0.0`, updated only by macOS installers | EFI 1.10 floor. Holding Option opens the Startup Manager, which lists a FAT ESP's `\EFI\BOOT\BOOTX64.EFI` as "EFI Boot" |
| Boot selection | Apple's own variables (`efi-boot-device`, set by `bless`); standard `BootOrder`/`BootNext` largely ignored | The Startup Manager is the boot selection |
| ACPI | XSDT (`APPLE`/`Apple00`), 14 tables, FADT revision 4, MADT revision 2, DSDT revision 1. No `_TZ` | §6 |
| Chipset | Intel C602J (Patsburg) | TCO watchdog is "disabled in BIOS or hardware": **no hardware watchdog** |
| Timers | Invariant TSC, HPET, ACPI PM timer, LAPIC (TSC-deadline) | Existing paths |
| Display | Two FirePro D700 (Tahiti XT `1002:6798`, GCN 1): `pci0:2:0:0` subsystem `106b:0128` (compute, nothing connected) and `pci0:6:0:0` `106b:0127` (display), each with its own VBIOS (`113-C3861XA`/`XB`). Six Thunderbolt 2 outputs, one HDMI 1.4 | GOP: the boot display is on Thunderbolt, one mode, 2560×1440 |
| Storage | Apple PCIe SSD, **AHCI** | `ahci` matches by class. **macOS lives on it: never written** |
| Network | Two BCM57762 (`14e4:1682`, CHIP ID 0x57766000, ASIC rev 0x57766; PHY OUI 0x001be9 model 0x24). BCM4360 Wi-Fi, Bluetooth | `bge`. Wi-Fi out of scope |
| USB | Four rear USB 3 ports on a Fresco Logic FL1100 xHCI (one port did not respond, probably root port 3); Patsburg's EHCI has only internal Bluetooth | `xhci`; no EHCI needed |
| Thunderbolt | Three TB2 controllers, powered and enumerated only under the Darwin `_OSI` | Hot plug is later work |
| Console | No serial port | Framebuffer and the loader's log on the ESP |
| SMC and cooling | SMC 2.20f18 at `APP0001`, MMIO `0xfef00000` (`LDKN` = 2) and ports `0x300-0x31f`, IRQ 6. **One fan** ("Main", firmware minimum 790, maximum 2600 rpm) for CPU and both GPUs | §2 |
| Sound | HD Audio on the C602J (`8086:1d20`) with a Cirrus Logic CS4208 (`0x106b7800`): speaker, headphones, line out, S/PDIF, microphone. Each D700 has a codec for its outputs (`1002:aaa0`) | `hdac`. The speaker plays ([audio](../devices/audio.md) §7.2), and DisplayPort sound on the display GPU ([southern-islands](../graphics/southern-islands.md) §12.5) |

## 2. Thermal behaviour and SMC

The CPU and both GPUs share one heatsink and one fan.

### 2.1 What the SMC does

- From a **cold boot** the SMC holds the fan at 790 rpm until the GPU dies pass about 58 °C, then slews like an
  integrator, over minutes. Undriven D700s (VBIOS boot clocks) idle at 59–64 °C; macOS idles them at 51–55 °C (~15 W).
- macOS writes no fan keys. After macOS has run, the SMC holds the fan at 2600 even idle; this "macOS mode" is SMC state
  that survives a warm reboot and is cleared by a power-off.
- A written `F0Mn` (minimum) is a floor in automatic mode and survives a warm reboot. `F0Tg` is overwritten in
  automatic mode. `F0Mx` is not a cap.
- Under combined load (about 296 W) **the SMC throttles the CPU itself** (PROCHOT, 1.2 GHz), reports it in `MSLT`
  (0..100), `MSTc`, `MSLG`, and latches it until both dies cool to about 58 °C. It does **not** throttle the GPUs; macOS's
  own GPU power management drops them to 300 MHz when `MSLT` rises.
- `MSLT` flickers to 0 for about 50 s at onset. A warm reboot keeps the limit latched, so a driver loading then must see
  the current state, not only edges.

### 2.2 Specification and fork references

Clean-room specification: `~/Projects/OS/chinese-wall/specs/apple-macpro6-1-thermal/` (01–07); its §04 list of what
neither reference OS does is a requirement list. The fork's BSD-2 work is the reference for the fan policy: fork
`8fd5e03530ad`, curve `50a46e98369f` (`sys/dev/asmc/asmc_fan.c`), limit hook `eaeaeea29cca` (`asmc_plimit.c`), fixes
`421c666bda5a` and `9a912af88f81`, `spa5` rail power `dc9ade6fabec` (`PG0R`/`PG1R`, `PSTR`); drm-kmod `6730343fad`,
`e90c912900`, `b85c6d4327` (survive a UVD 3.1 firmware failure), `3aadfdfe05` (SI power levels at VBIOS voltages).
Before changing `asmc`, check `git -C ../AbyssBSD/src log -- sys/dev/asmc` for newer work. The fork's logs in
`../abyss-swift-vm` (`macpro-thermal.log`, `fbsd-keys-*.txt`, `macos-keys-*.txt`) feed the fake SMC.

## 3. Rules

- **Writes only to the OWC Express 1M2 USB enclosure, serial `260626A80869`.** The internal Apple SSD holds macOS and
  is never written; `ahci` may attach to it, `deploy` refuses it by serial number. The firmware's boot settings and
  macOS are never changed.
- **Never `shutdown -r`:** the firmware starts macOS. Use `shutdown -p`; the owner starts it with Option held.
- **Thermal comes first.** Watch temperatures under any combined load. No sustained load without `asmc`'s fan policy:
  the SMC's PROCHOT protects the CPU; only the fan protects undriven GPUs.
- **Nothing special:** no `loader.conf` knob makes the machine work. The model's fan table and limit keys are device
  properties from `platform/apple/mac/description`, so `asmc` and `sys/acpi` name no model. A Mac without them runs the
  SMC's own curve.
- **The SMC is never jammed:** every access has a bounded total time, a jammed SMC is retired, and a failed, stuck or
  0 °C temperature read counts as hot.
- FreeBSD 16-CURRENT is the behaviour reference for `_OSI("Darwin")` and `asmc`. macOS is observation only, never a
  source. drm-kmod's AMD files are MIT. Apple's `X86PlatformPlugin` plist and the dumped VBIOS ROMs are not committed
  without the owner's consent.
- Addresses and known hosts: the `hardware-run` skill's `references/machines.md` (`~/.cache/macpro/known_hosts`).
- Only one FreeBSD-style live stick (ours or the fork's) with the old `board` labels at a time; our `--root stick`
  labels (`stickefi`, `stickroot`) clash with nothing.

## 4. Booting from the USB disk

### 4.1 The disk

A 256 GB NVMe in an OWC Express 1M2 enclosure (`1e91:de79`, serial `260626A80869`) on a rear FL1100 port. `umass` uses
its Bulk-Only alternate setting, as FreeBSD does (UAS is not selected). With a USB-C to USB-A cable it ran at USB 2
speed; with USB-C to USB-C through the hub at 5 Gb/s (142 MB/s read).

### 4.2 Building and writing the image

```sh
ABYSS_ROOT_FREE=16g ABYSS_REMOTE_DIR=abyss/src-macpro cargo xtask --remote image --arch x86_64 --release \
    --root stick --authorized-key "$(cat ~/.ssh/id_ed25519.pub)" \
    --cmdline "boot_multicons=YES boot_serial=YES"
```

The image is a GPT disk: FAT32 ESP (`stickefi`) with the loader at `\EFI\BOOT\BOOTX64.EFI` and the kernel under
`EFI/ABYSS/`; a UFS2 root (`stickroot`) with FreeBSD's `base.txz`; DHCP on every interface; sshd admitting root by key
only. `ABYSS_ROOT_FREE` is the free space left in the root (`makefs -b`; default 25%); the root does not grow on a larger
disk. Write it whole with `tools/stick/write-macos.sh` on the Mac (needs `--serial`), or `tools/stick/write.sh --fixed`
with the enclosure on a workstation (it does not say it is removable); both find it by serial and read back. A sparse
write would leave old bytes where the image has zeros.

### 4.3 Booting and watching

- Power on holding Option, choose "EFI Boot". macOS stays the default.
- Cold-test thermals from a **power-off**, never a warm reboot from macOS (which would hide a broken fan policy behind
  the SMC's 2600 rpm).
- Outside the disk, the only write is the 8-byte NVRAM variable `AbyssLogRing`, written when the loader makes a fresh
  ring.
- If the network does not come up, the console and the loader's log tell why: the previous boot's kernel log is saved to
  the ESP as `EFI/ABYSS/PREVLOG.TXT`.
- With no watchdog, a hung kernel needs the power button.

### 4.4 Iterating

Build, copy over ssh, boot with Option. A kernel change goes onto the running disk as `/boot/kernel.test` for one boot,
checked by SHA-256, then `/boot/kernel` with the old kept as `/boot/kernel.old` (`nextboot -k kernel.test`). A new image
is needed only when the layout changes. `cargo xtask deploy` has no `macpro` machine (only `x870e`, `opi6p`): deploy by
hand with the same checks (AbyssBSD is running, `/` is the stick's root, its disk's serial is the stick's).

Unattended boots are not built. Options: from macOS `bless --mount <stick ESP> --setBoot --nextonly` (needs sudo); from
AbyssBSD Apple's `efi-boot-next` variable. Neither changes the default away from macOS. Whether Apple's firmware honours
`BootNext` is unknown.

### 4.5 The GPU driver and ways out

Loading `amdgpu` starts both D700s ([southern-islands](../graphics/southern-islands.md)). `devmatch` loads it at boot.
If a start hangs: `devmatch_blocklist=amdgpu` on the kernel command line, or `hw.drmn.kms=0` (identify only), or
FreeBSD's `boot_safe=YES`. The command line lives in `EFI/ABYSS/CMDLINE` on `stickefi`; a saved copy with the block can
be restored from any system. To try one boot without a block: `nextboot -k kernel.test -e devmatch_blocklist=none`.

## 5. Drivers

| Driver | Content |
|---|---|
| `ichwd` | Patsburg LPC `0x1d40`/`0x1d41`, TCO version 2 (FreeBSD finds the watchdog disabled by firmware on this machine) |
| `coretemp` (`kernel/src/coretemp.rs`) | FreeBSD's sysctls, TjMax rules and critical-temperature `devd` event. Observation only: the fan policy reads SMC keys. Not exercised in QEMU (no sensor) |
| `asmc` (`platform/apple/mac/smc`) | Below |
| Property applier (`lib/firmware/acpi-platform`) | `DeviceProperty`, `PlatformSource::properties`; `sys/acpi::properties::property` returns `_DSD` first, then a platform's value for the `_HID`; an absent device is logged once |
| `bge` (`drivers/net/bge`) | BCM57765 family only (`BGE_FLAG_57765_PLUS`), from `if_bge.c` and `brgphy.c`: `GEN15_PRODID_ASICREV` identification, `bge_reset` with bootcode handshake (config header and MSI capability saved and restored), `chipinit`, `blockinit`, station address (bootcode's "HK" copy, else EEPROM), MII and the BCM57765 PHY (reset only), MSI with tagged status and one-shot re-enabled after each reset, rings below 4 GiB with 2 KiB copy slots, RX checksums, PHY polled every second. The 57766 branch applies (PADRNG fix, tolerated EEPROM failure, no 57765 A0 waits). No TX checksum offload, TSO, jumbo or VLAN stripping. 14 host tests on a model chip |

`asmc`:

- Memory window first, else ports; every transaction bounded at 200 ms. Only an SMC that does not answer at all three
  times running (port command never acknowledged, window never ready) is set aside and retried every 30 s; a missing key
  never counts (on ports it looks like a timeout too).
- FreeBSD's fan and `temp` sysctls; speeds by each key's type (`fpe2` or `flt `). **Do not copy upstream's "MMIO means
  T2"** (`sc_is_t2`): this machine has an MMIO SMC and no T2. Gate fan handling on `F0Mn` being `fpe2`.
- Fan floor and platform limit are pure state machines (`policy.rs`), run by a 2 s worker.
- The model table is `APP0001`'s properties from the platform description:
  `apple,fan-floor-{fan,firmware-minimum,top,gpu-keys,gpu-range,cpu-keys,cpu-range}` and `apple,power-limit-keys`
  (`MACPRO6_1`). GPU keys `TG0D`/`TG1D`, CPU `TCXc`/`TC0P`.
- Curve: the floor rises along GPU 66→76 °C and CPU 78→88 °C from 790 to 2600 rpm, by at most 50 rpm per 2 s sample
  unless a class asks for the top, and falls to the firmware minimum once demand is back there. A missing GPU sensor
  sends it to 2600.
- The firmware minimum is restored at shutdown, reboot and detach (a warm reboot would carry a raised floor into the next
  OS). After a panic the floor stays raised (fails safe; power-off clears it). `fanpolicy.enabled=0` restores 790 and
  stops writing.
- Platform limit: `dev.asmc.0.plimit.*`; `platform_limit()` and `on_platform_limit()` (reports current state at
  registration). On is re-sent each sample while on; off only after 15 zero samples (30 s).
- 19 host tests on a fake SMC on both windows, with the types and values of the fork's cold-boot key dump.

## 6. CPU, firmware and ACPI floor

- The boot case `x86_64-ivybridge` runs QEMU's `IvyBridge-v2` with `vendor=GenuineIntel`, Apple's SMBIOS system strings
  and `isa-applesmc`. It asserts `acpi: apple-mac: _OSI answers Extended Address Space Descriptor, Darwin`. XSAVE covers
  x87/SSE/AVX (XCR0 `0x7`, 832-byte areas); no AVX2, BMI, INVPCID, SMAP, XSAVEC/XSAVES or RDSEED are assumed.
- EFI 1.10: [platforms.md §1.1](platforms.md#11-scope-and-lifetime). The loader prints the revision as FreeBSD does
  (`1.10`). It writes its one NV variable only when it makes a fresh ring, which matters for Apple's small NVRAM.
- `_OSI`: `platform/apple/mac/description` matches `Apple Inc.` / `Apple Computer, Inc.` and answers Darwin with no
  Windows string unless `hw.acpi.apple_darwin_osi=0`, as FreeBSD's `acpi_apple_darwin_osi`. The AML service settles `_OSI`
  **before** the DSDT loads (Apple's `_INI` reads `OSYS`); `FirmwareIdentity` carries the SMBIOS maker, product and
  family, `PlatformSource::osi` returns `OsiChanges`, drops before additions, and `OSI_FEATURE_GROUPS` keeps "Extended
  Address Space Descriptor". `kenv::init` runs before devices attach, so `acpi` sees the maker.
- Effect on the real tables: `OSYS` is 10000 and `OSDW()` 1 under Darwin (2012 and 0 under FreeBSD's default strings);
  `\_SB.PCI0._INI` otherwise cuts all three Thunderbolt controllers (link disabled, power off), and 296 places check
  `OSDW()`. The SMC is at `\_SB.PCI0.LPCB.SMC`.
- Corpus tests also check: all nine AML tables load without warnings; MADT revision 2 (24 APICs, IO APICs 8 and 9, SCI
  override active high/level); FADT revision 4 (SCI 9, PM at 0x400, 24-bit timer, reset `0xcf9`/6); `minor_version()` is
  `None` before FADT revision 5; the firmware-shared ranges include `PLMT` (ports 0x310–0x319).

## 7. Graphics and desktop

- `gop-kms` gives `/dev/dri/card0` on the firmware's framebuffer without a GPU driver. With it, Sway, `foot`,
  `fastfetch` and `glmark2` run on llvmpipe from FreeBSD 15 packages (`IGNORE_OSVERSION=yes`; `pkg install sway foot
  fastfetch seatd vkmark glmark2 grim mesa-dri mesa-libs dejavu`): jellyfish 800×600 at about 170 frames a second,
  pixman renderer (`tests/graphics/accept-x86_64-macpro-gop-kms.png`). vkmark on lavapipe (`swrast_vk`) has not been run.
- With `amdgpu`, both D700s run at boot: the monitor's card draws and displays, at 100–144 Hz as well as 60, and Sway
  with OpenGL runs on it. Details, speed and remaining work: [southern-islands](../graphics/southern-islands.md).

## 8. Load test results

A 30-minute full processor load (24 busy threads) from a power-off, with the fan policy, **passes with the machine in the
open**: no freeze, platform limit never set, temperatures level within about 6 minutes (CPU 66–67 °C, GPUs 56–57 °C).
It also passes with one GPU under power management. **In an enclosed shelf it does not:** the SMC set its limit after 15
minutes (21.5 with one GPU at its lowest level), and macOS 12.7.6 hit its limit there too (18.7 minutes) while passing in
the open. Do not judge thermal results made in the shelf. The current quieter curve has been run only in the open
(10-minute runs: 1,650 rpm GPU mix, 2,240 rpm with CPU threads added, limit 0); **run it in the shelf before the Mac
goes back there.**

## 9. Not built

- The exit criteria still unrun: the `x86_64-multiuser` scenario from the framebuffer and USB keyboard alone; fsx and
  then `fsck_ffs` on the stick; the device tree against FreeBSD's `devinfo` in the capture.
- Unattended boot (§4.4); `deploy --machine macpro`.
- **No watchdog.** `ichwd` finds the TCO watchdog disabled (strap or block, unknown). A software watchdog (per-CPU NMI
  or APIC timer that logs to the ring and resets through ACPI) is an option; FreeBSD has none either.
- EIST through `_PSS`/`_PCT` (the firmware's state runs without it) and `_CST` idle.
- The CS4208's jacks, S/PDIF and microphone; DisplayPort sound across mode sets, plugging and resets. HDMI is not driven.
- Thunderbolt 2 enumeration and hot plug.
- Out of scope: Wi-Fi (BCM4360), Bluetooth.
- Open questions: whether cold and warm boots differ in the GOP output; whether `MSLG` reaches 15 only when the GPUs
  respond (it peaked at 2 under FreeBSD, 15 under macOS), which matters for how a GPU driver maps it to levels.
