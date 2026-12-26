# Q8B: Toshiba TC956x Ethernet

Status: reference

Two 2.5 GbE ports. PCIe segment 4 holds a TC9563 switch (`1179:0623`, configured by UEFI); behind port 3 are two TC956x
functions (`1179:0220`, subsystem `1179:0001`) at `pci4:3:0:0` and `:1`, each a Synopsys XGMAC2 (3.01a, SNPSVER 0x30, user
ID 0x76) with XPCS, PMA and a Qualcomm QCA8081 PHY at MDIO `0x1c`. No public datasheet; the sources (Radxa's kernel,
RISCstar's upstream series, Toshiba's TC956X host driver) are **GPL, reference only**. The sibling project's `tcx(4)`
iflib driver reaches about 2.2 Gbit/s each way at 2.5G/1G/100M/10M. AbyssBSD's
`tcx` (`drivers/net/tcx`) is written from the clean-room specification.

## 1. Chip facts

- **BARs per function:** BAR0 16K bridge config with TAMAP at +0x800 (fn0 programs it); BAR2 M3 SRAM (unused); BAR4 2M
  SFR. Clock, reset and GPIO registers go through **fn0's** BAR4; each MAC through its own.
- **SFR:** NCID `0x0`; NCLKCTRL0 `0x1004`, NRSTCTRL0 `0x1008` (chip + MAC0); NCLKCTRL1 `0x100C`, NRSTCTRL1 `0x1010`;
  NEMAC0CTL `0x1070`, NEMAC1CTL `0x1074`; GPIO `0x1200-0x1214`; MSIGEN `0xF000`/`0xF100`; XGMAC `0x40000`/`0x48000`; XPCS
  = XGMAC+`0x3A00` (1K indirect window, viewport `0xFF*4`); PMA = XGMAC+`0x4000`.
- **DMA address offset:** TAMAP entry 0 is SRC_LO `0x47`, SRC_HI `0x10`, TRSL 0: the MAC sees host *x* at
  `0x10_0000_0000 + x`, so **add `0x1000000000` to every DMA address** (descriptors, buffers, tails). Host limit 36 bits.
  Align queues to 16K so buffers do not cross 4 GB.
- **Interrupts:** one MSI per function though it advertises 32 (take exactly one; iflib needs `IFLIB_SKIP_MSIX`). MSIGEN:
  OUT_EN `0x0`, MASK_SET `0x8`, MASK_CLR `0xC`, INT_STS `0x10`. Sources 0 LPI, 1 PMT, 2 MAC, 3–10 TX, 11–18 RX, 19 XPCS,
  20 PHY. DMA_MODE INTM=1.
- **EMACxCTL SP_SEL[3:0]:** 4 = 2500BASE-X, 5 = SGMII 1G, 6 = 100M, 7 = 10M. Resets to 8 (invalid): **set it before the
  first PMA init or 1G never links.** Also PHY_INF_SEL=1, LPIHWCLKEN (bit 8).
- **PMA init**, at every speed change: assert PMA reset; write 0 to +0x1B8; for i in 0..4 write 0 to +0x1080+i·0x14 and
  +0x1090+i·0x14, `0x1EF04` to +0x1888+i·8; deassert; poll EMACxCTL bit 21 (INIT_DONE, to 1 s).
- **XPCS:** soft reset, PCS_TYPE_SEL=4 (MMD3 reg 7) when STAT2 shows 10GBR; SGMII: AN_CTRL mode 2 + MAC_AUTO_SW, AN on;
  2500BASE-X: 2G5_EN, AN off, SPEED1000.
- **MAC:** 3.01a erratum needs RxDESC_RING_LEN OWRQ[25:24]=3. PBL 32×8, store-and-forward, SYSBUS `0x1f1f087f`. RX FIFO
  32K on one queue (8K capped RX at 240 Mbit/s).
- **Receive buffer size** (`DMA_CH_RX_CONTROL` RBSZ) is in bits 14 to 1: write the byte count shifted left by one. With it
  unshifted, as the clean-room specification says, frames over half a buffer are split.
- **Flow control makes RX line rate:** MTL EHFC with RFA=14, RFD=22; TX pause TFE + PT `0xffff`, RX RFE, resolved from
  ANAR/ANLPAR.
- **Moderation:** RX watchdog (`DMA_CH_RX_WATCHDOG` `0x313c`) unit 256 cycles of 125 MHz, about 2 µs (inferred); default
  RIWT 64; TX IOC every 128.
- **PHY:** QCA8081 ID `0x004dd101`; reset is TC956x GPIO0/GPIO1, active low: 11 ms asserted, wait 70 ms; speed/link status
  in register `0x11` (`0x3e0c` = up, full, 2.5G). On a port UEFI did not bring up, **no traffic passes until the SerDes
  FIFO is reset**: MDIO `0x1d`, C45 MMD1 `0x9072` bit 11, toggled at each link change.
- **MAC addresses:** UEFI programs `88:12:4e:00:02:00`/`:01`, also in the EEPROM at I²C12 `0x50` offsets `0x9E`/`0xA4`. A
  MAC reset clears the address: read it first; if none, generate a locally administered one.

## 2. Driver notes and results

- One link state machine; keep what the stack was last *told* (not the last poll), or cold init looks dead. Poll PHY
  register `0x11` and reconfigure the SerDes on speed change.
- A frame with error status is passed up without checksum flags and counted (an `EBADMSG` from `pkt_get` makes iflib reset).
- TSO max size includes the VLAN header.
- IPv4/TCP/UDP checksums both ways, TSO, jumbo to 9000, hardware multicast hash. **No RSS** (HW_FEATURE1 `0x01857a69`): only
  TX would gain from multiqueue.
- To test two ports on one board, put one in a vnet jail (`jail -c name=p0 vnet persist vnet.interface=tcx0`).
