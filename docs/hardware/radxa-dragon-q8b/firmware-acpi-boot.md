# Q8B: firmware, ACPI and booting

Status: reference

## 1. Firmware

- Qualcomm UEFI `BOOT.MXF.1.1`; it provides both a DTB and ACPI. HDMI boot menu works; "Synchronous Debug UART in UEFI"
  is off by default.
- Boots `EFI/BOOT/BOOTAA64.EFI` from a USB stick's ESP and from SD (FreeBSD has no ACPI SDHC driver, so the root cannot be
  on SD without one).
- UEFI `GetTime` is unsupported (use `ntpd_sync_on_start`, or the M41T11 RTC, [README.md §2.1](README.md)).
  OpenBSD's `qcscm` gets an RTC offset through `uefisecapp`.
- The EL1 kernel runs under Qualcomm's hypervisor, which owns stage 2 ([lessons.md](lessons.md)).
- The BIOS *Hypervisor Settings* must be `Auto` or `Disabled` (`Enable` stops the ADSP fan service).

## 2. ACPI facts

- RSDP at `0xffffd000`; hardware-reduced FADT; GIC with ITS.
- SPCR/DBG2: type 0x13 at `0x884000`, **access width invalid**; SPCR's IRQ is wrong: the DSDT's `UARD` (`QCOM0616`,
  `_UID` 18) has GSIV 615.
- MCFG: 7 segments; only PCI2 (NVMe) and PCI4 (TC9563 switch and 2× TC956x) enabled.
- IORT: PCIe through a firmware-reserved SMMUv3 at `0x14f80000`; two SMMUv2 (MMU-500): apps `0x15000000`, GPU
  `0x3DA0000`. Named components include `\_SB.GPU0`, `URS0/1`, `UFS0`, `SDC2`, `ADSP`, `IPA`.
- **PEP0** (`_HID QCOM0617`, `_CID PNP0D80`) is Windows' power engine; every device `_DEP`s on it and clocks, regulators
  and temperatures go through it.
- **No** `_CPC`, `_PSS` or `_TMP`. The 32 thermal zones have `_PSV`/`_CRT` but read temperature through PEP, so ignore
  zones without `_TMP`.
- `_LPI` exists ([power](power-thermal-idle.md#4-deep-idle-_lpi)).
- GTDT: per-core timers are **not** always-on; the MMIO timer (CNTCTLBase `0x17C20000`, frame 0 at `0x17C21000`, GSIV 40)
  is.
- Harmless noise: 48× "buggy BIOS ACPI_TYPE_INTEGER", `_SB._OSC AE_AML_BUFFER_LIMIT`, an ADC1 resource error.
- Dumping ACPI from Linux: `/dev/mem` is blocked, `/proc/kcore` is not; read from the RSDP, then `iasl -d`.
  [dumps/](dumps/README.md) has them.

## 3. Boot layouts

1. **All on the USB stick:** GPT, 64 MB FAT16 ESP, UFS root `rootfs`, growfs on first boot. The stick writes at about
   3.4 MB/s: keep big files off it.
2. **Stick ESP, NVMe root** (the development setup): `loader.efi` prefers a root on its own disk, so the stick's
   `/boot/lua/local.lua` scans `disk0-7p1-8` for `/boot/NVROOT`, sets `currdev` and
   `vfs.root.mountfrom=ufs:/dev/gpt/nvroot`, then `require("config")` and `config.reload()`. NVMe: `gpt/nvroot` (p4),
   `gpt/nvswap` (p5, dump device); Ubuntu p1–p3 untouched. To boot the stick's root: `q8b_nvroot="NO"` in its
   `loader.conf`, or `set currdev=diskNp2: ; set vfs.root.mountfrom=ufs:/dev/gpt/rootfs ; unload ; boot`.

## 4. Console

- SPCR makes the loader choose a serial-only console (it does not recognize the ConOut video path): boot messages miss
  HDMI but getty on `ttyv0` gives a login. With `boot_serial`, rc, fsck and single-user output go to serial only; recover
  with `unset boot_serial; unset boot_multicons; boot -s`.
- The pinmux is right: TLMM gpio63/64 are qup17 (FUNC_SEL=1). 40-pin header: pin 6 GND, pin 8 gpio63 (TX), pin 10 gpio64
  (RX); pins 2 and 4 are 5 V.
- **The 3-pin header near USB-C is 12–20 V power in. Never connect serial to it.**
- A CH340 adapter on those pins works at 115200 8N1 both ways. An FT232R at 3.3 V read garbage: the pads are almost
  certainly **1.8 V**, so a 1.8 V adapter or a level shifter is the safe choice.
- The UART (`UARD`, a GENI serial engine) is left by the firmware packing four bytes in each FIFO word. The packing
  registers are not where the clean-room specification puts them; `uart-geni` sends one byte per command instead, as
  OpenBSD's `qcuart` does.

## 5. Linux as ground truth

Radxa's Ubuntu (7.0.11-qcom; `github.com/radxa/kernel` branch `linux-7.0.11`; `live.dts` from `/proc/device-tree`) is on
NVMe p1–p3 and is the baseline for register diffs and benchmarks (no STRICT_DEVMEM).

**Booting Ubuntu once from FreeBSD:** UEFI boot variables live in TrustZone, so `efibootmgr -n` says "Function not
implemented". Instead FreeBSD's loader chain-loads Ubuntu's systemd-boot (`EFI/BOOT/BOOTAA64.EFI` on the NVMe ESP,
`disk2p2`), once:

- `/boot/loader.conf.local` on the NVMe root: `exec="include /boot/chain-once.lua"`;
- `/boot/chain-once` holds `once="YES"` and then the command; `chain-once.lua` overwrites the first line with `once="NO" `
  in place before running it, so the next boot is FreeBSD's. `once="TEST"` checks the write without chaining
  (`kenv chain_once`).
- Arm: `printf 'once="YES"\nchain disk2p2:/EFI/BOOT/BOOTAA64.EFI\n' > /boot/chain-once`, reboot. From Ubuntu,
  `sudo reboot` returns to FreeBSD.

Does not work: `local.lua` on the NVMe root (the loader runs the stick's), and `exec=` in `nextboot.conf` (runs before the
file is marked used). FreeBSD's `ext2fs` refuses an ext4 needing recovery; `debugfs` reads it but not journal-only entries.

## 6. AbyssBSD

- **Boots from a USB stick** in a USB-A port (`cargo xtask image --arch aarch64 --root stick`). The firmware starts the
  stick by itself after a five-second countdown, though it prints `Boot Device : NVME`, and it does so after a restart
  too. The console is on serial and on the HDMI display.
- **Works:** 8 CPUs, the ITS, NVMe (only ever read), USB-A with hubs, storage, keyboard and mouse, both
  2.5 GbE ports (`tcx`), the temperature sensors (`tsens`), CPU frequency (`epss`), the firmware's framebuffer.
- **`fsx`** on the stick (seven runs of 1,500 to 3,000 operations, four of them at once) and `fsck_ffs -f -n` after a restart find
  nothing wrong.
- **The device tree** has every device of FreeBSD's `devinfo -v` (`dumps/freebsd/q8b-dmesg.txt`) but the 46 whose `_STA`
  says absent and those the kernel serves itself ([deviations](../../overview/deviations.md)). `uart0` is `UAR3`,
  attached but with no terminal; the console is `uart1` (`UARD`, `ttyu1`). FreeBSD's port attaches only `UARD`, as `uart0`.
- **No driver:** GPU, sound, SD, USB-C, the fan and the clock (time starts at 1970).
- **PCI addresses are not CPU addresses** (`_TRA` in each bridge's `_CRS`): PCI `0x40000000` is CPU `0x510000000` on
  segment 2 and `0x490000000` on segment 4. Using a BAR's value as a CPU address resets the SoC.
- The ITS takes 20-bit device IDs and the NVMe is `0xa0100`, so the device table needs 64 KiB pages.
- USB-A is not cache-coherent (`_CCA` 0): receive buffers that share a cache line are bounced.
- The SMMUv3 at `0x14f80000` is the firmware's; `platform/qualcomm/sc8280xp` keeps every driver off it.
