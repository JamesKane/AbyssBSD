// SPDX-License-Identifier: BSD-2-Clause
//! The registers used, and their bits (`if_rlreg.h`).

/// The station address, six bytes in two words; written unlocked.
pub const IDR0: usize = 0x00;
pub const IDR4: usize = 0x04;
/// The multicast hash.
pub const MAR0: usize = 0x08;
pub const MAR4: usize = 0x0c;
pub const TXLIST_LO: usize = 0x20;
pub const TXLIST_HI: usize = 0x24;
/// 8 bits.
pub const COMMAND: usize = 0x37;
/// `RL_GTXSTART`, the transmit doorbell, 8 bits.
pub const TXSTART: usize = 0x38;
/// 16 bits.
pub const IMR: usize = 0x3c;
/// 16 bits; written ones clear.
pub const ISR: usize = 0x3e;
pub const TXCFG: usize = 0x40;
pub const RXCFG: usize = 0x44;
/// The timer's count: any write starts it from 0.
pub const TIMERCNT: usize = 0x48;
pub const MISSEDPKT: usize = 0x4c;
/// The configuration registers' lock, 8 bits.
pub const EECMD: usize = 0x50;
pub const CFG1: usize = 0x52;
pub const CFG2: usize = 0x53;
pub const CFG3: usize = 0x54;
pub const CFG4: usize = 0x55;
pub const CFG5: usize = 0x56;
/// Where the timer's interrupt comes, in 125 MHz ticks; 0 is never.
pub const TIMERINT: usize = 0x58;
/// MII access.
pub const PHYAR: usize = 0x60;
/// The link's state, 8 bits.
pub const GMEDIASTAT: usize = 0x6c;
/// The microcontroller's FIFO status, 8 bits (8168G and later).
pub const MCU_CMD: usize = 0xd3;
/// 16 bits.
pub const MAXRXPKTLEN: usize = 0xda;
/// 16 bits.
pub const CPLUS_CMD: usize = 0xe0;
/// 16 bits.
pub const INTRMOD: usize = 0xe2;
pub const RXLIST_LO: usize = 0xe4;
pub const RXLIST_HI: usize = 0xe8;
/// 8 bits.
pub const EARLY_TX_THRESH: usize = 0xec;
pub const MISC: usize = 0xf0;

/// `COMMAND`.
pub mod cmd {
    pub const TX_ENB: u8 = 0x04;
    pub const RX_ENB: u8 = 0x08;
    pub const RESET: u8 = 0x10;
    /// Never written: on the 8168G and later it "can leave the MAC wedged".
    pub const STOPREQ: u8 = 0x80;
}

/// `TXSTART`: start the normal queue.
pub const TXSTART_START: u8 = 0x40;

/// `ISR` and `IMR`.
pub mod isr {
    pub const RX_OK: u16 = 0x0001;
    pub const RX_ERR: u16 = 0x0002;
    pub const TX_OK: u16 = 0x0004;
    pub const TX_ERR: u16 = 0x0008;
    pub const RX_OVERRUN: u16 = 0x0010;
    pub const LINKCHG: u16 = 0x0020;
    pub const FIFO_OFLOW: u16 = 0x0040;
    pub const TX_DESC_UNAVAIL: u16 = 0x0080;
    pub const TIMEOUT: u16 = 0x4000;
    pub const SYSTEM_ERR: u16 = 0x8000;

    /// What says frames came in.
    pub const RX: u16 = RX_OK | RX_ERR | FIFO_OFLOW | RX_OVERRUN;
    /// What says frames went out.
    pub const TX: u16 = TX_OK | TX_ERR | TX_DESC_UNAVAIL;
    /// Those enabled (`RL_INTRS_CPLUS`).
    pub const ENABLED: u16 = RX | TX_OK | TX_ERR | LINKCHG | TIMEOUT | SYSTEM_ERR;
}

/// `TXCFG`.
pub mod txcfg {
    /// The chip's revision (`RL_TXCFG_HWREV`).
    pub const HWREV: u32 = 0x7cc0_0000;
    /// The MAC's, within it.
    pub const MACREV: u32 = 0x0070_0000;
    pub const QUEUE_EMPTY: u32 = 0x0000_0800;
    /// `RL_TXCFG_CONFIG`: the standard gap between frames, 2048-byte DMA
    /// bursts.
    pub const CONFIG: u32 = 0x0300_0000 | 0x0000_0700;
}

/// `RL_HWREV_8168H`.
pub const HWREV_8168H: u32 = 0x5400_0000;

/// `RXCFG`.
pub mod rxcfg {
    pub const ALLPHYS: u32 = 0x01;
    pub const INDIV: u32 = 0x02;
    pub const MULTI: u32 = 0x04;
    pub const BROAD: u32 = 0x08;
    /// `RL_RXCFG_CONFIG`: no FIFO threshold, unlimited DMA bursts, and the
    /// buffer size bits.
    pub const CONFIG: u32 = 0x0000_e000 | 0x0000_0700 | 0x0000_1800;
    /// Early receive off, the 8168G's way.
    pub const EARLYOFFV2: u32 = 0x0000_0800;
}

/// `EECMD`: the configuration registers (and the station address) take
/// writes, or not.
pub const EEMODE_WRITECFG: u8 = 0xc0;
pub const EEMODE_OFF: u8 = 0x00;

pub const CFG1_PME: u8 = 0x01;
pub const CFG1_DRVLOAD: u8 = 0x20;
pub const CFG2_MSI: u8 = 0x20;
pub const CFG3_JUMBO_EN0: u8 = 0x04;
pub const CFG4_JUMBO_EN1: u8 = 0x02;
pub const CFG5_PME_STS: u8 = 0x01;

/// `PHYAR`: the data, the register's shift, and the bit that a read sets
/// when done and a write clears.
pub const PHYAR_DATA: u32 = 0xffff;
pub const PHYAR_REG_SHIFT: u32 = 16;
pub const PHYAR_BUSY: u32 = 0x8000_0000;

/// `GMEDIASTAT`.
pub mod media {
    pub const FDX: u8 = 0x01;
    pub const LINK: u8 = 0x02;
    pub const M10: u8 = 0x04;
    pub const M100: u8 = 0x08;
    pub const M1000: u8 = 0x10;
}

/// `MCU_CMD`.
pub const MCU_TXFIFO_EMPTY: u8 = 0x20;
pub const MCU_RXFIFO_EMPTY: u8 = 0x10;

/// `CPLUS_CMD`.
pub mod cplus {
    pub const PCI_MRW: u16 = 0x0008;
    pub const RXCSUM: u16 = 0x0020;
    pub const VLANSTRIP: u16 = 0x0040;
    pub const MACSTAT_DIS: u16 = 0x0080;
    /// `re_init_locked`'s "magic" for chips with the former.
    pub const MAGIC: u16 = 0x0001;
}

/// `MISC`: frames are kept from the receiver (the RXDV gate).
pub const MISC_RXDV_GATED: u32 = 0x0008_0000;

/// `INTRMOD`: "Magic from vendor."
pub const INTRMOD_VENDOR: u16 = 0x5100;

/// The receive interrupt's hold-off in microseconds (`RL_TIMER_DEFAULT`,
/// `dev.re.0.int_rx_mod`), and the timer's ticks in each.
pub const RX_MOD_US: u32 = 65;
pub const TIMER_MHZ: u32 = 125;
