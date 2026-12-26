// SPDX-License-Identifier: BSD-2-Clause
//! The TC956x's registers, by the specification's sections.

// The first memory window: the address translation of the port's DMA (01 §5).
/// Entry 0 of the translation table; entries are [`TAMAP_ENTRY`] apart.
pub const TAMAP: usize = 0x800;
pub const TAMAP_ENTRY: usize = 0x20;
/// Enabled, 2^36 bytes.
pub const TAMAP_ON_64G: u32 = 0x47;
/// Where the MAC sees the host's memory.
pub const AXI_HOST: u64 = 0x10_0000_0000;

// The third window, chip-wide: decoded by the first function only (01 §3, §4).
pub const NCLKCTRL0: usize = 0x1004;
pub const NRSTCTRL0: usize = 0x1008;
pub const NCLKCTRL1: usize = 0x100c;
pub const NRSTCTRL1: usize = 0x1010;
/// The clock and reset of both ports' interrupt generators.
pub const MSIGEN_BIT: u32 = 1 << 18;
/// A port's clocks: transmit, receive, and all.
pub const CLK_PORT: u32 = 1 << 7 | 1 << 14 | 1 << 31;
/// Port 1's reference clock, besides.
pub const CLK_PORT1_REF: u32 = 1 << 15;
pub const RST_MAC: u32 = 1 << 7;
pub const RST_PMA: u32 = 1 << 30;
pub const RST_XPCS: u32 = 1 << 31;
/// `NEMAC0CTL`; port 1's follows.
pub const NEMACCTL: usize = 0x1070;
/// Interface speed, clock from the PHY, clock gating by hardware.
pub const EMAC_MODE: u32 = 0x17f;
pub const EMAC_BASE: u32 = 0x110;
pub const EMAC_INIT_DONE: u32 = 1 << 21;
/// Pin directions (a set bit is an input) and output levels.
pub const GPIOE0: usize = 0x1208;
pub const GPIOO0: usize = 0x1210;

// The port's interrupt generator (01 §6).
pub const MSIGEN: usize = 0xf000;
pub const MSIGEN_PORT: usize = 0x100;
pub const MSI_OUT_EN: usize = 0x00;
pub const MSI_MASK_SET: usize = 0x08;
pub const MSI_MASK_CLR: usize = 0x0c;
pub const MSI_VECT_SET0: usize = 0x20;
/// Transmit and receive channel 0.
pub const MSI_TX0_RX0: u32 = 1 << 3 | 1 << 11;

// The port's MAC (02), by offset from its base.
pub const XGMAC: usize = 0x4_0000;
pub const XGMAC_PORT: usize = 0x8000;
pub const TX_CONFIG: usize = 0x0000;
pub const TX_TE: u32 = 1;
/// Jabber timer off.
pub const TX_JD: u32 = 1 << 16;
pub const TX_SS_SHIFT: u32 = 29;
pub const RX_CONFIG: usize = 0x0004;
pub const RX_RE: u32 = 1;
/// Strip padding and the CRC, and check checksums.
pub const RX_ACS_CST_IPC: u32 = 1 << 1 | 1 << 2 | 1 << 9;
pub const PACKET_FILTER: usize = 0x0008;
pub const PF_PR: u32 = 1;
pub const PF_HMC: u32 = 1 << 2;
pub const PF_PM: u32 = 1 << 4;
pub const HASH_TAB: usize = 0x0010;
pub const VLAN_TAG: usize = 0x0050;
pub const VLAN_INCL: usize = 0x0060;
pub const TX_FLOW: usize = 0x0070;
/// The longest pause, and pause frames sent.
pub const TX_FLOW_ON: u32 = 0xffff_0002;
pub const RX_FLOW: usize = 0x0090;
pub const RX_FLOW_ON: u32 = 1;
pub const RXQ_CTRL0: usize = 0x00a0;
pub const VERSION: usize = 0x0110;
pub const MDIO_ADDR: usize = 0x0200;
pub const MDIO_DATA: usize = 0x0204;
pub const MDIO_BUSY: u32 = 1 << 22;
pub const MDIO_SKIP_ADDR: u32 = 1 << 18;
pub const MDIO_WRITE: u32 = 1 << 16;
pub const MDIO_READ: u32 = 3 << 16;
pub const MDIO_C22P: usize = 0x0220;
pub const ADDR0_HIGH: usize = 0x0300;
pub const ADDR0_LOW: usize = 0x0304;
pub const ADDR_ENABLE: u32 = 1 << 31;
pub const RXQ_DMA_MAP0: usize = 0x1030;
pub const TXQ0_MODE: usize = 0x1100;
/// 32 KiB, enabled, store and forward.
pub const TXQ0_ON: u32 = 0x007f_000a;
pub const RXQ0_MODE: usize = 0x1140;
/// 32 KiB, flow control by the fill level, store and forward.
pub const RXQ0_ON: u32 = 0x007f_00a0;
pub const RXQ0_FLOW: usize = 0x1150;
/// Pause with 8 KiB left, go on with 12.
pub const RXQ0_LEVELS: u32 = 0x002c_001c;
pub const DMA_MODE: usize = 0x3000;
pub const DMA_SWR: u32 = 1;
/// Per-channel interrupts. (Descriptor posted writes, bit 8, stay off:
/// erratum 1.)
pub const DMA_INTM: u32 = 1 << 12;
pub const DMA_SYSBUS: usize = 0x3004;
pub const DMA_SYSBUS_ON: u32 = 0x1f1f_087f;
pub const CH_CONTROL: usize = 0x3100;
pub const CH_PBLX8: u32 = 1 << 16;
pub const CH_TX_CONTROL: usize = 0x3104;
/// Bursts of 32, and the next frame fetched before the last one's status.
pub const CH_TX_ON: u32 = 0x0020_0011;
pub const CH_RX_CONTROL: usize = 0x3108;
pub const CH_RX_ON: u32 = 0x0020_0001;
/// A receive buffer's size, 2048 bytes (`ring::SLOT`), in bits 14 to 1. (The
/// specification has the byte count unshifted; the chip then splits frames
/// longer than half of it.)
pub const CH_RX_BUF_2K: u32 = 2048 << 1;
pub const CH_START: u32 = 1;
pub const CH_TX_RING: usize = 0x3110;
pub const CH_RX_RING: usize = 0x3118;
pub const CH_TX_TAIL: usize = 0x3124;
pub const CH_RX_TAIL: usize = 0x312c;
pub const CH_TX_LEN: usize = 0x3130;
pub const CH_RX_LEN: usize = 0x3134;
/// Outstanding descriptor write-backs held down (erratum 2).
pub const CH_RX_OWRQ: u32 = 3 << 24;
pub const CH_INT_EN: usize = 0x3138;
/// Normal, abnormal, bus error, no receive buffer, receive, transmit.
pub const CH_INT_ON: u32 = 0xd0c1;
/// Normal and abnormal, which only sum the others up.
pub const CH_SUMMARY: u32 = 1 << 15 | 1 << 14;
pub const CH_STATUS: usize = 0x3160;
pub const CH_FBE: u32 = 1 << 12;

// The coding sublayer and the SerDes, from the MAC's base (03 §2, §3).
pub const XPCS: usize = 0x3a00;
pub const XPCS_PAGE: usize = 0x3fc;
pub const PMA: usize = 0x4000;
pub const PMA_CML: usize = 0x01b8;
pub const PMA_SLICES: usize = 5;
pub const PMA_REFCK_EN: usize = 0x1080;
pub const PMA_REFCK_TERM: usize = 0x1090;
pub const PMA_REFCK_STEP: usize = 0x14;
pub const PMA_COMMON: usize = 0x1888;
pub const PMA_COMMON_STEP: usize = 8;
/// The reference clock from inside the chip.
pub const PMA_CLK_REF_I: u32 = 0x0001_ef04;

/// XPCS registers, `mmd << 16 | register`.
pub const PCS_CTRL2: u32 = 0x03_0007;
pub const PCS_TYPE_SEL: u16 = 0xf;
pub const PCS_STAT2: u32 = 0x03_0008;
pub const PCS_STAT2_10GBR: u16 = 1;
pub const PCS_DIG_CTRL1: u32 = 0x03_8000;
pub const PCS_VR_RST: u16 = 1 << 15;
pub const PCS_USXG_EN: u16 = 1 << 9;
/// The same bit in [`MII_DIG_CTRL1`].
pub const EN_2_5G: u16 = 1 << 2;
pub const MII_CTRL: u32 = 0x1f_0000;
pub const MII_CTRL_1000FD: u16 = 0x0140;
pub const MII_CTRL_100FD: u16 = 0x2100;
pub const MII_CTRL_10FD: u16 = 0x0100;
pub const MII_CTRL_AN: u16 = 1 << 12;
pub const MII_DIG_CTRL1: u32 = 0x1f_8000;
pub const MII_AUTO_SW: u16 = 1 << 9;
pub const MII_AN_CTRL: u32 = 0x1f_8001;
/// Framing (0 is 2500BASE-X's, 2 SGMII's), and which side of SGMII.
pub const MII_AN_MODE: u16 = 0xe;
pub const MII_AN_SGMII: u16 = 4;

// The QCA8081 PHY (03 §5).
pub const PHY: u8 = 0x1c;
/// Its SerDes answers at the next address.
pub const PHY_SERDES: u8 = 0x1d;
pub const PHY_ID1: u16 = 0x004d;
pub const PHY_ID2: u16 = 0xd100;
pub const PHY_DBG_ADDR: u8 = 0x0b;
pub const PHY_DBG_DATA: u8 = 0x0c;
pub const PHY_STATUS: u8 = 0x11;
pub const PHY_ST_RESOLVED_UP: u16 = 1 << 11 | 1 << 10;
/// Full duplex at every speed, and pause both ways.
pub const PHY_ANAR: u16 = 0x0d41;
pub const PHY_GTCR: u16 = 0x0200;
pub const MMD_PMA: u8 = 1;
pub const MMD_PCS: u8 = 3;
pub const MMD_AN: u8 = 7;
pub const PHY_SERDES_FIFO: u16 = 0x9072;
pub const PHY_SERDES_FIFO_RUN: u16 = 1 << 11;
pub const PHY_PCS_FIFO: u16 = 0x901d;
/// What the PHY's analogue part needs for 2.5 Gb/s (03 §5.3), and the
/// 2.5 Gb/s advertisement: device, register, bits to change, their values.
pub const PHY_SETUP: [(u8, u16, u16, u16); 12] = [
    (MMD_AN, 0x807e, 0x0001, 0x0001),
    (MMD_AN, 0x801a, 0x0001, 0x0001),
    (MMD_AN, 0x0020, 0x00a1, 0x00a1),
    (MMD_PMA, 0xa101, 0xffff, 0x0529),
    (MMD_PMA, 0xa10c, 0xffff, 0x0341),
    (MMD_PMA, 0xa10e, 0xffff, 0x0419),
    (MMD_PMA, 0xa111, 0xffff, 0x03a5),
    (MMD_PMA, 0xa100, 0x00ff, 0x00f0),
    (MMD_PCS, 0x8063, 0x0f00, 0x0c00),
    (MMD_PCS, 0x8065, 0x07f8, 0x0248),
    (MMD_PCS, 0x8062, 0x7f00, 0x2000),
    (MMD_PCS, 0x8078, 0x0001, 0x0001),
];

// Descriptors (02 §6), by word 3 unless said.
pub const DES_OWN: u32 = 1 << 31;
pub const DES_CTXT: u32 = 1 << 30;
pub const DES_FIRST: u32 = 1 << 29;
pub const DES_LAST: u32 = 1 << 28;
/// Transmit, word 2: interrupt when sent.
pub const TDES2_IOC: u32 = 1 << 31;
/// Receive, posted: interrupt when filled.
pub const RDES_IOC: u32 = 1 << 30;
pub const RDES_LEN: u32 = 0x3fff;
pub const RDES_ERROR: u32 = 1 << 15;
pub const RDES_TYPE_SHIFT: u32 = 16;
pub const RDES_L34_SHIFT: u32 = 20;
