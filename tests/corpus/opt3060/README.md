# Dell OptiPlex 3060 Micro ground truth

How stock FreeBSD sees the OptiPlex 3060 Micro (docs/overview/roadmap.md §6), captured before its first AbyssBSD
boot.

`freebsd/` is FreeBSD 15.2-RELEASE GENERIC (`releng/15.2-n286809-188a89823921`), installed on the
internal SSD, 2026-12-16. It was a verbose boot with `kern.msgbufsize=1M`, so `dmesg.boot.txt` is
complete. `tools/capture/freebsd-ground-truth.sh` made every file and lists the command behind each.
The stages `acpi` and `firmware` read `/dev/mem`; this machine took that without trouble.

The ACPI tables are in [`../acpi/opt3060/`](../acpi/opt3060/).

## Withheld

Serial numbers (the service tag and its numeric form, the board, memory module and disk), the disk's
WWN, the system UUID, the host ID, and the last three bytes of the Ethernet address, also where they
appear inside partition GUIDs and the IPv6 address. `MSDM` and `SLIC` (the machine's Windows
licence) were deleted on the machine; `acpidump-dt.txt` has only their headers.

## The machine

| Item | Measured | AbyssBSD (2026-12-16, main `d03391c3` from the USB stick; blank: not looked at) |
|---|---|---|
| Firmware | Dell 1.28.0 (2023-12-13), AMI, UEFI 2.70, SMBIOS 3.1; GOP 1920x1080 | |
| CPU | Core i3-8100T, 4 cores, no SMT, 3.1 GHz; Speed Shift (`hwpstate_intel`), C1-C3 by `mwait` | `hwpstate_intel` (2026-12-23): the registers and `epp` as stock's, on all four cores. No idle states beyond C1 |
| RAM | 8 GiB, one SK hynix module | |
| Storage | Intel SATA in **RAID mode**: `8086:2822`, class `01_04_00`, AHCI 1.31; FreeBSD's `ahci0` attaches. One LITEON CV8 128 GB SSD, 512-byte sectors. No NVMe drive fitted | `ahci` matches it by its ID, as FreeBSD's does (class `01_04_00` alone is not enough). Reads 420-450 MB/s; never written |
| Ethernet | `re0`: RTL8168H (`10ec:8168` rev 0x15, chip rev. 0x54000000), one MSI-X vector | `re` (`drivers/net/re`), written for this revision. DHCP, 118 MB/s in and 117 MB/s out, no errors; recovers from `ifconfig re0 down` and `up` |
| Wi-Fi, Bluetooth | Qualcomm QCA9377: `168c:0042`, no driver in FreeBSD; `0cf3:e009` on USB (`ubt0`) | |
| Graphics | Intel UHD Graphics 630, `8086:3e91`; DisplayPort and HDMI | `i915kms` (2026-12-24): display over HDMI, OpenGL, Vulkan and video decoding, as fast as `drm-kmod`; DisplayPort not tried. Its register values are in `abyssbsd/i915-registers.txt`. docs/graphics/intel-uhd630.md |
| Sound | `8086:a348`: Realtek ALC255 at address 0, Intel HDMI/DP (`8086:280b`) at address 2 | `hdac` (2026-12-24): both codecs' nodes, mixers and sound devices as on stock (`freebsd/hda-full.txt`). The front analog output takes a 10-second tone in 10.0 s with no underrun, under load and beside the HDMI device too. The front headphone jack, which stock leaves off, is grouped with the line-out (`freebsd/hda-headphones.txt` is stock set up that way by hand); the tone was heard on it. The line-out was heard too. HDMI: the tone was heard at the monitor's audio output; by the registers it goes out at two modes and after the screen was off |
| USB | One xHCI, `8086:a36d`. Like the SATA and graphics, it names the power engine `PEPD` in `_DEP` | `xhci`: the stick, a keyboard and a mouse |
| Serial | `uart0` at port 0x3f8, IRQ 4; `DBG2` names the same port; no `SPCR`. Whether the case has a connector is not known | `uart0` (`uart2` until 2026-12-23, when its `_STA` failed: one method acquires the Super I/O's mutex and another releases it) |
| IOMMU | VT-d, two units (`DMAR`) | |
| WMI | `acpi_wmi0` to `4` (`freebsd/wmistat.txt`: the blocks each lists, and its description's length and checksum) | The same (2026-12-23). Two lists come from system management calls. No method was called and no block but the descriptions read |
| Other | TPM 2.0 (`tpmtis0`), `ichsmb0`, `pchtherm0` | `pchtherm` (2026-12-23): stock's nodes and levels, 61-66 °C. `ichsmb` (2026-12-23): byte, word and block reads of the memory module's EEPROM (address `0xa4`) answer as on stock, errors included; no write was tried. `tpmtis` (2026-12-23): a Nuvoton NPCT75x, firmware 7.2, polled; properties and PCRs as on stock (PCR 4 measures the boot loader, so it differs), 3.1 ms for 16 random bytes against 3.0; after our shutdown the next start is orderly. No command that changes the TPM was tried |
| Not attached in FreeBSD | `8086:1911` (GMM), `a36f` (shared SRAM), `a360` (HECI), `a324` (SPI), `168c:0042` (Wi-Fi) | |

Speed Shift under FreeBSD 15.2 (2026-12-23): CPUID 6 is `27f5 2 9 0`, so there is no package-level
request (MSR `0x772` faults). `IA32_PM_ENABLE` 1, `IA32_HWP_CAPABILITIES` `0x01091f1f` (the efficient
level moves; 9 and 10 seen), `IA32_HWP_REQUEST` `0x80001f01`; `dev.hwpstate_intel.0.epp` reads 50.

The SSD holds the FreeBSD install: a 260 MiB ESP, a boot partition, 2 GiB of swap, and a ZFS pool on
the rest, with no free space. The firmware still lists a Windows boot entry from before the install.
