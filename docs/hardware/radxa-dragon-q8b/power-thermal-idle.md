# Q8B: CPU frequency, thermal, deep idle and power

Status: reference

ACPI gives none of this (no `_CPC`, `_PSS`, `_TMP`), so all are native drivers with SoC tables keyed on PEP0's
`_HID QCOM0617`. Addresses come from the firmware devicetree and were checked by reading registers.

## 1. CPU frequency: EPSS

| Domain | Base | CPUs | Levels |
|---|---|---|---|
| 0 | `0x18591000` | 0–3 (A78C) | 21 steps, 300–2438.4 MHz, 572–952 mV |
| 1 | `0x18592000` | 4–7 (X1C) | 21 steps, 825.6–2995.2 MHz, 568–1084 mV |

- Registers: enable `0x0`; `domain_state` `0x20` (bits 7:0 current lval); `dcvs_ctrl` `0xb0` (bit 0 per-core); frequency LUT
  `0x100+4i`, voltage LUT `0x200+4i`; `perf_state` `0x320` (+4·core if per-core), write a LUT index.
- LUT: source bits 31:30 (0 = 300 MHz GPLL0/2, else lval × 19.2 MHz); `core_count` 18:16; table ends with a repeat.
- **Firmware leaves both domains at the top step** (CPU 4 votes for index 8, the others for the top), so without a
  driver the CPUs run flat out.
- Two cpufreq devices (under each domain's first core). FreeBSD's `cpufreq` set every device when one was set (flag
  domain-independent), and powerd must sum load per domain.
- **AbyssBSD's driver is `epss`** (`platform/qualcomm/sc8280xp/epss`). At each step of both domains, a timed loop
  measures the clock the table gives. Detaching gives the firmware's votes back. `powerd(8)` knows
  only CPU 0, a small core; what it asks for there, the big cores get as the same share of their highest step, so the two
  groups move together.
- `powerd` (hiadaptive, its default without an AC line sensor) measured on AbyssBSD with the ADSP running: idle at 300/825 MHz,
  the mean of all sensors 34.6 °C and the hottest 35.6, against 35.9 and 38.0 at the top steps. One busy core brings both
  groups to the top within 0.5 s; back at the lowest 20 s after. Added time: 0.2 to 0.3 s on a job of 0.1 s, 0.15 to
  0.25 s on one of 1 s, under 1% on one of 15 s or more.
- The registers and tables are in `dumps/freebsd/qcpeek-out.txt`.
- **Panic hazard:** `cpu_get_pcpu(dev)` reads the ivar from the parent; for the cpu device itself match
  `pcpu->pc_device`.

## 2. Thermal: TSENS v2

| TM base | SROT base | Sensors |
|---|---|---|
| `0xc263000` | `0xc222000` | 14 |
| `0xc265000` | `0xc223000` | 16 |
| `0xc251000` | `0xc224000` | 11 |
| `0xc252000` | `0xc225000` | 5 |

- SROT ctrl `0x4`: EN, SENSOR_EN (18:3), mode (21); firmware sets all. `Sn_STATUS` `0xa0+4n`: bits 11:0 signed deci-°C, bit
  21 VALID. Thresholds unprogrammed, interrupts off.
- Names (controller.channel): cpu0-0..cpu7-0 = 0.1–0.8, cluster0 0.9, cpu0-1..cpu7-1 1.1–1.8, cluster1 1.9; gpuss 2.1–2.4,
  3.1–3.4; mem 1.15, 2.6; pcie 1.14, 2.5; aoss 0.0/1.0/2.0/3.0, audio 2.7, video 2.8, nsp, smss, camss. 0.11, 1.11 and
  2.10 have none. `drivers/monitoring/tsens` has them all.
- Every controller's version is `0x30000000`; the other values are in `dumps/freebsd/qcpeek-out.txt`.
- Trip points: CPU/SoC 110 °C, GPU 85, memory 90. Critical power-off default 110 (two readings in a row) shuts down cleanly
  through PSCI.
- Measured: idle 29–35 °C; four big cores at 3 GHz 31→80 °C in 30 s; all cores level near 95 °C with the hardware (LMh)
  clipping big cores to 2.80–2.90 GHz. Under AbyssBSD, all eight cores in an integer loop for 60 s: 92 °C
  after 3 s, then 91 to 94 °C, the big cores between 2688 and 2995 MHz with 2995 asked for, the small ones at 2438 MHz
  throughout; 49 °C 5 s after.

## 3. GPU frequency

msm scales the Adreno through devfreq: 50 ms poll of busy time (GMU 19.2 MHz counter), simple_ondemand (top OPP above 50%
busy, hold to 40%, else scale down), OPPs 270–690 MHz (8 levels), PM QoS minimum for boost after idle. The change is a GMU
HFI perf vote moving GPU clock and RPMh `gfx.lvl` together. Idle 270 MHz; a vsync-bound client runs at 270 MHz with the
same frame rate. No GPU thermal cooling; the a690 has no GMU bandwidth votes.

## 4. Deep idle: `_LPI`

States: per CPU C1 WFI, C2 retention `0x2` (disabled), C3 `0x40000003`, C4 `0x40000004` (power-down, context lost, ~4 ms
residency); cluster D4 `0x40` and DRIPS `0xC300` compose C4 = `0x40000044`, C5 = `0x4000C344`.

- Enter PSCI `CPU_SUSPEND`; save/restore TCR, MAIR, TTBRs, SCTLR, VBAR, `tpidr`, `sp_el0`, APIA key, CPACR, CNTKCTL,
  debug and ICC registers, PAN. Restore x18 first.
- **Per-core timers stop in power-down.** Use the always-on MMIO timer (one-shot) as the event timer; its SPI does **not
  wake a powered-down core**, so bind its IRQ to CPU 0 and never give CPU 0 a C3-type state.
- **Interrupts delivered to powered-down cores cost frames:** SPIs spread across CPUs, a 910 µs exit each. Bind frame-paced
  interrupts (vsync, GPU) to CPU 0.
- ACPI-bus `bus_set_resource(SYS_RES_IRQ)` takes the **raw GSIV**; mapping it first double-maps.
- Result: idle cores 85–99% in C3; ping 0.55→2.4 ms; throughput unchanged; C4/C5 no measurable gain (C3 is enough).

## 5. Fan

**The OS does not drive it.** Radxa's ADSP firmware runs the fan loop from the TSENS sensors and drives the PMC8280C LPG PWM
(channel 3, 25 kHz, PMIC GPIO 8). **Without the ADSP running the fan is at full speed (hardware fail-safe).** UEFI does not
start the ADSP. **Never enable the PMIC LPG** (Linux `pmc8280c_lpg`): a PWM driver would fight the ADSP and wind the fan to
100%.

ADSP start, ACPI `\_SB.ADSP` (`QCOM061B`, only an IRQ), after root mount and SCM:
carveout `0x86c00000` (32 MB, reserved by UEFI), PAS id 1: `init_image` (ELF header + hash segment), `mem_setup` for the
relocatable image (linked `0x86a00000`–`0x88a00000`), copy 24 loadable segments, `auth_and_reset`. No RPMh votes, SMP2P or
GLINK needed for the fan. Firmware `qcom/sc8280xp/radxa/dragon-q8b/qcadsp8280.mbn` (linux-firmware, `LICENSE.qcom`,
`ADSP.HT.5.6.c2-00037-MAKENA-1`; too big for firmware(9)'s 8 MB cap as a raw file). The driver must not detach while the
ADSP runs ([lessons.md §2](lessons.md#2-things-that-panic-or-hang)). AbyssBSD's drivers are `qcom_scm` and `qcom_adsp`
(`platform/qualcomm/{scm,adsp}`); the image goes to `/boot/firmware/` under its linux-firmware name. Fan mode and duty are reachable over GLINK
`RADXA_SVC_ADSP_APPS`.

With the DSP running, measured under AbyssBSD: idle settles at 38–40 °C (30–35 °C without it), and all cores busy reach
94 °C in 4 s (12 s without it), where the hardware's limit holds them. The secure world answers "no" to "can you start the
ADSP?" (PAS `is_supported`) and starts it.

## 6. Power profiles

| | power-saver | balanced (default) | performance |
|---|---|---|---|
| Idle depth | Cmax | C3 | C1 |
| powerd | adaptive | hiadaptive (adaptive on battery) | maximum (hiadaptive on battery) |
| GPU | devfreq | devfreq | pinned 690 MHz |

Balanced is within 5–13% of performance in glmark2 1080p; adaptive powerd is 20–47% behind.
