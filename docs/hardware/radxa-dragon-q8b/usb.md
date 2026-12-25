# Q8B: USB

Status: reference

Three xHCI controllers, left by UEFI in host mode with GDSCs and clocks on:

| Controller | ACPI | Base | Notes |
|---|---|---|---|
| USB-C port 0 | `URS0` `QCOM068B`, `_CID PNP0CA1` | `0xA600000` | DWC3 3.10a; IRQ from child `USB0` (`_ADR 0`), GSIV `0x343` |
| USB-C port 1 | `URS1` `QCOM068C`, `_CID PNP0CA1` | `0xA800000` | Same shape |
| Multiport (USB-A) | plain xHCI | `0xA400000` | |

Match `PNP0CA1` (role switch) and take the IRQ from its `_ADR 0` child.

## 1. DWC3 throughput fix

USB-C ran at 35 MB/s against 110 on USB-A. UEFI enables the DWC_usb31 RX packet threshold (GRXTHRCFG bit 26 PKTCNTSEL,
value `0x04f30000`); clearing it gives 112 MB/s. Detect the core from GSNPSID and clear bit 26 (usb31/32) or bit 29
(usb3). Other Linux-differing values (GUSB3PIPECTL, GUCTL1, GUSB2PHYCFG, GCTL) were not needed.

## 2. Plug orientation

UEFI puts each USB-C PHY's lanes under software control (`DP_COM_TYPEC_CTRL` = `SW_PORTSELECT_MUX`, 0x02) and selects them
once at boot, so a plug turned over later comes up at USB 2 only. PHYs are QMP USB43DP combo PHYs: port 0 `0x88eb000`,
port 1 `0x8903000` (common block +0, USB3 PCS +0x1400).

The ADSP runs Type-C and PD and reports over GLINK channel `PMIC_RTR_ADSP_APPS` (Linux's pmic_glink):

- Send `USBC_CMD_WRITE_REQ` (0x15) with `ALTMODE_PAN_EN` (owner `USBC_PAN` 32780). After the ack each change arrives as
  `USBC_NOTIFY_IND` (0x16, SVID in the opcode's top half): port, orientation (0 normal, 1 reversed, 2 empty), mux (1 = USB3
  only). The message is **32 bytes** (Linux's struct ends in a reserved word).
- On a notification set `SW_PORTSELECT_VAL` for reversed (0x03) or clear it (0x02) and pulse the USB3 PCS `SW_RESET`
  (lane tables are the same for both pairs, so no full PHY reinit).
- Answer each with `ALTMODE_PAN_ACK` (0x11, port as argument) from a task queue, not GLINK's receive callback.
- DSP port numbers match the PHYs. A driver built into the kernel loads before ACPI, so read `\_SB.SOID` when the channel
  opens.

Power delivery is the ADSP's (bus-powered drives work); no device/OTG mode.

## 3. DisplayPort alternate mode (not built)

- Wiring (`dumps/dt/live.dts`): port 0 is MDSS0 DP0 (`0xae90000`) through PHY `0x88eb000`; port 1 is DP1 (`0xae98000`)
  through `0x8903000`. DP2 (`0xae9a000`) is HDMI through the CH7218A.
- The ADSP negotiates the mode; notifications say mux 2 (DP, 4 lanes) or 3 (USB3 + DP, 2), SVID `0xff01`, and in the first
  byte of extended data the pin assignment (bits 0–5: 1 = A … 6 = F), HPD (bit 6), HPD IRQ (bit 7).

Needed: (1) lanes in the combo PHY's common block; (2) the PHY's DP PLL and TX setup per link rate (RBR–HBR3) and AUX PHY
(UEFI leaves it unset unless a display was present at boot; Linux's QMP combo DP tables); (3) DP0/DP1 link and pixel clocks
in dispcc from the PHY PLL (UEFI set up only DP2's); (4) a second output (pipe, mixer, control path, interface, controller
from reset, sink caps, training, hotplug), or msm's DP driver, which needs the same PHY and clock support.
