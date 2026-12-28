# Sky1 display

Status: partly built

The display path of the CIX Sky1 (Orange Pi 6 Plus): the Linlon-D6 display processor (`CIXH5010`), the DisplayPort transmitter (`CIXH502F`) and the USB-C/DisplayPort combo PHY (`CIXH2033`). The general design is [overview.md](overview.md). Specifications: `linlon-dpu`, `sky1-dp-tx`, `sky1-soc` in `~/Projects/OS/chinese-wall/specs/`.

## 1. Crates and state

| Crate | Role |
|---|---|
| `drivers/gpu/arm/linlondp` | Display processor logic and its ACPI driver `komeda` (arm64 driver table) |
| `drivers/gpu/cix/sky1-dp-tx` | Transmitter logic: AUX, link training, stream |
| `drivers/gpu/cix/sky1-dp` | ACPI driver for `CIXH502F`: hot-plug thread, encoder, connector |
| `drivers/gpu/cix/sky1-usbdp-phy` | Combo PHY |

Sway runs on the card at 1920x1080 on HDMI (unit 4) and on DisplayPort monitors up to 3840x2160 (`Hbr2 x4`).

## 2. Display processor

- Register model, block discovery, mode-to-timing (modes that overflow a field are refused, not truncated), one display's data path with a two-phase stop, interrupt decode; one card with one controller per pipeline, one plane per layer, linear buffers 1:1, non-coherent dumb buffers.
- The driver pins `aclk` from the firmware property, takes pipeline clocks by their `CLKT` names (`pipeline@0`, `pipeline@1`), maps registers and interrupt, takes a non-coherent 40-bit DMA tag, and builds the card. Scan-out memory maps through the unit's translation domain, or as one contiguous run if the stream bypasses translation (`Gem::frames`).
- It waits for the transmitter of its number before touching the hardware and registers the card when that output attaches. Pipeline 0 only.
- A mode is offered already adjusted for the core (back porch at least 12 pixels) with sync polarities inverted (`Config::invert_sync`), so processor and transmitter get the same timing.

Not built: second pipeline, scalers, rotation, compressed buffers, colour management, write-back, side-by-side composition; formats RGBA1010102, BGRA1010102, RGBA5551, ABGR1555, X0L2.

## 3. DisplayPort transmitter

- Register model, the AUX (sideband) channel (chunking, defer and timeout retries, I2C over AUX, EDID), sink capability parsing, rate, lane and depth selection, link training (clock recovery, equalization with TPS2/3/4, rate fallback), video stream registers, bring-up and teardown of one single-stream link. The PHY is the trait `link::Phy`.
- The driver holds one sleeping lock (`sky1 dp channel`, level 242) over each use of the sink (commit, hot-plug thread, first read), since the AUX channel is one register set. A connector query only tries the lock and otherwise answers from the hot-plug line.
- The transmitter's register windows are revocable (`Window` in `sky1-dp/src/lib.rs`): given back at stop whichever of encoder and display unit detaches first; later reads give 0.
- A lost link (the sink's attention pulse or lane status with the plug line unchanged) is relit. This path has not been seen to run on hardware.

Not built: the eDP PHY and panel (unit 2, declined), Type-C lane muxing, the second pipeline's stream and YCbCr output, multi-stream, audio, secondary data packets, panel self refresh, VRR, HDCP, fast retraining, bandwidth checks beyond the mode list's.

## 4. Combo PHY

- Initialization tables for DP only, USB+DP in both orientations, and USB only; powering the shared core in the specified order (orientation first, clock retried); controller-side handshakes (prepare, init, power state); rate change (PLL1 bracket, per-rate values, lane selection by mode and orientation); drive levels.
- Powering sleeps (clocks and resets go through firmware), under its own sleeping lock (`sky1 phy power`, level 245).
- **Power the core at the first rate change of link training, not before.** Sink transfers before it work with the core down; powering it just before them failed the first transfer of every one of 21 enables. `Phy::Cx` passes the thread's `Sleepable` through, so `sky1-dp-tx` does not depend on the scheduler.
- A registry keyed by unit hands the PHY object to the transmitter.

Not built: USB 3's use of the same core (shared-user accounting), the Type-C controller feeding mode and orientation (`rts5453` exists for the PD side), the S5 orientation write and reset and clock handles (a `Platform` trait stands for them), the eDP PHY of unit 2, the firmware-handover byte.

## 5. Firmware tables

From the board's ACPI tables (`tests/corpus/opi6p/freebsd/acpidump-dt.txt`):

- `CIXH5010`: main clock `aclk` pinned at 800 MHz (`aclk_freq_fixed`); `enabled_by_gop` 0; `_CCA` 0 (not coherent); power is an ACPI power resource the ACPI bus switches on before attach.
- `CIXH502F` (DP 4): memory 0 `dp` `0x14224000`, 1 `dsc`, 2 `dp_phy` `0x1422FF00` (256 B), 3 `dp_rcsu` `0x14210000` (`0x304` B); clocks `vid_clk0`, `vid_clk1`, `apb_clk` (SCMI 57, 58, 63); reset `dp_reset` (index 28); `_DSD` `dp_phy` references `\_SB.UCP3.UDPP`; graph ports 0 and 1 lead to `DPU4` `pipeline@0` and `pipeline@1`. `dp_phy` is a required dependency edge.
- `CIXH2033` (PHY 3): `_DSD` `id` 3, `default_conf` 2 (DP only), `cix,usbphy_syscon` references `CRU0` (the specification wrongly says ACPI has no syscon reference), `phy-status` `"usb"`; clock `pclk` (119); resets `preset` (54) and `reset` (58); children `USBP`, `UDPP`.
- Firmware leaves DPU 4 (DisplayPort 4) running 1920x1080. That boot display is PHY 3 in DP-only mode.

## 6. Adoption of the firmware's display

A unit or link that firmware left running is taken over, not declined.

- **Display processor.** A pipeline whose timing generator runs is marked running and not reset; its pixel clock is joined unchanged. The first mode set keeps the display (no stop, no clock change) if the mode has exactly the running timing and a pixel clock within 1%; unused layers are hidden in the same latch. Otherwise it stops in two phases and starts again.
- **Transmitter.** A running stream is adopted without reset, PHY preparation or training; only the interrupt mask is written. The first encoder enable keeps the stream if the registers already hold exactly what the mode would write (timing, polarities, depth); otherwise it resets block and PHY and trains.
- If no layer's buffer could be mapped, the firmware's picture is left as it is.
- **Memory path.** Firmware's scan-out streams bypass the SMMU (IORT reserved-memory nodes). The unit gets one translated context for all five streams, and the reserved range (`0x84800000`, 8 MiB) is mapped to itself in that domain before any stream leaves bypass, so the display keeps scanning. Code: `Domain::identity_map`, `Iommu::group_context` (one domain and ASID for many streams, released once), `SmmuNode::identity_for` ([IOMMU](../drivers/iommu.md)).

## 7. Hardware rules

| # | Rule |
|---|---|
| 1 | Firmware releases only the unit it uses at boot. Release `rcsu_reset`, then `ip_reset`, before the first register access, or the interconnect reports a non-secure access error |
| 2 | Reading a block's own `MAX_LINE_SIZE` (offset 8 of the first block) is refused on this part; use the global line size for every block |
| 3 | A bypassed SMMU stream is switched to translated with one 64-bit store of word 0 after the other words, with no invalid window (an invalid entry faults the display, `C_BAD_STE`) |
| 4 | The USB-C PHY's control window (`UCRU`) lies inside the FCH reset controller's window, and the audio one (`ACRU`) is shared with three audio devices. Declare both as shared |
| 5 | Retire the firmware card once the connector sees a monitor, so only `card1` remains; the console keeps drawing on the framebuffer memory the display scans |
| 6 | Bring-up after a link shutdown re-initializes the host side with a reset first (a flag set at shutdown), or a mode switch leaves the link dead |
| 7 | An I2C-over-AUX read can reply with the channel reply code DEFER while the I2C field reads ACK. The native field applies first; a DEFER is retried (32 tries for an I2C request). Continue short I2C replies |
| 8 | A sink that NACKs the E-DDC segment pointer (`0x30`) ends the read, and what was read stands. Close a failed I2C-over-AUX transaction with a bare address packet. A failed link bring-up (`Aux(Nack)` after a shutdown) is retried after a pause, then once from a full re-initialization |
| 9 | A flip can take effect a frame after its event: release a buffer only once three newer commits replaced it (`retire` in `linlondp/src/card.rs`). Earlier releases, and an event sent at the vertical-blank line instead of the latch, showed as `F_TRANSLATION` faults |
| 10 | `aclk` also runs the unit's translation unit (TBU) in front of the SMMU. **Never gate it while the unit scans out:** it then never answers an invalidation, and every `CMD_SYNC` on `smmu1` times out, for the other units too. Ask for the transmitter before touching hardware, and after a failed attach leave the clock on unless the unit is dark |

## 8. Verified on hardware

EDID read on three monitors; a mode firmware never ran (1680x1050) is stable; a 4K monitor steps through 2160p60 (`Hbr2 x4`), 1080p60 (`Rbr x4`), 1080p120 (`Hbr x4`), 720p60 (`Rbr x2`) and back with every bring-up taking; ten Sway starts in a row, on the GPU and with the software renderer, ended by `SIGTERM` and by `SIGKILL`, leave no translation fault (2026-12-28); unplugging and replugging sends the hot-plug notice, restores the link and Sway re-enables the output. The mode list reads CTA-861 extensions (video data block codes and detailed timings); the base block's first timing is preferred.

## 9. Not built and open

- Backlight (`CIXH5041`) and eDP panel (`CIXH5040`): skipped, the board has no panel.
- DisplayID, YCbCr 4:2:0-only modes, interlaced modes and audio blocks are not read; the connector does not report link rate and lanes.
- Unconfirmed: sync polarities and porches match what firmware set, and the pixel clock reads back as the SCMI rate (a mismatch only costs a blank); the sync inversion for a sink that honours polarity bits; whether a second config-valid write before the first latches is safe; whether config-valid readback holds on the D6; where `BS_PROG_LINE` counts from; whether the 5 stream IDs take one translation; the `DATA_CONTROL` and `TU_CONFIG` field meanings; whether the interrupt cause clears on read; whether all lanes take lane 0's drive.
- PHY: the 8.1 Gb/s `SS_CTRL3`/`SS_CTRL4` writes (taken as `0x0062` to control 3 and `0x0004` to control 4; the vendor text writes control 3 twice); whether PLL1's lock bit (`0xE001` bit 7) is valid; the PMA lane map on a flipped cable in DP-only mode; whether orientation reaches the S5 bit after a hot plug.
- The Mesa driver name for this display processor is `komeda` (FreeBSD's port and the specification); not checked against the 15.1 Mesa.
