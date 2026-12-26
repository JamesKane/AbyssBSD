# Z690-A ground truth

The build server (MSI PRO Z690-A, Core i7-12700KF, Radeon RX 6750 XT) as FreeBSD 15.1 sees it.

## `freebsd/amdgpu/` (2026-11-24)

How FreeBSD 15.1-RELEASE with drm-kmod's `amdgpu` (Display Core v3.2.301) sees the Navi 22
(`1002:73df`, subsystem `1458:2408`, revision `c0`, at `03:00.0`), for the amd-rdna2 specification:
`pciconf -lvbc` (its BARs and capabilities, Resizable BAR on), `devinfo -rv`, the whole `dmesg` (the driver's
initialisation: IP blocks, firmware loads, VRAM and GART, PSP TMR, SMU and DMUB versions), the decoded ACPI
tables (`acpidump -t`, which lists a `VFCT`), the firmware module hashes, and what `linsysfs` shows.

Not captured: the video BIOS and the driver's debugfs files. A second capture that read those (with the
driver's `lindebugfs` mounted, plus `acpidump -dt`) **reset the build server**, so no dump of the ROM, the
firmware information, or the sensors exists for this card; do not read those files on this machine.

## `abyssbsd/navi22-as-found.txt` (2026-12-25)

The card as the firmware leaves it, before any driver starts it, read by AbyssBSD's `dev.drmn.0` triggers: the
discovery table and the registers of the bus interface, host data path, interrupt handler, security processor, power
firmware, translation hubs, display (all six pipes) and graphics. The display shows 2560x1440 on pipe 0. The video
BIOS was read too (`vbios_dump`: 43,520 bytes, `113-D5270300-KXT`); it is AMD's and is not kept here.

`navi22-start.txt` is the log of its first start by hand, each step in turn, with the clocks and temperatures at rest.

`navi22-reset.txt` has its automatic start and what keeps it from starting, and resets of the ring and of the whole chip, with the console and under Sway.

`navi22-render.txt` is from the first start of its render node: the test programs of `tests/graphics`, the rates of `glrate`, and the clocks and temperatures in some of its tests.
