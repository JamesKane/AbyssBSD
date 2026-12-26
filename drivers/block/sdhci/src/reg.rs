// SPDX-License-Identifier: BSD-2-Clause
//! The registers of the SD Host Controller standard (sys/dev/sdhci/sdhci.h).

/// Access to a slot's registers.
pub trait Regs: Send + Sync {
    fn read8(&self, at: usize) -> u8;
    fn read16(&self, at: usize) -> u16;
    fn read32(&self, at: usize) -> u32;
    fn write8(&self, at: usize, v: u8);
    fn write16(&self, at: usize, v: u16);
    fn write32(&self, at: usize, v: u32);
}

impl Regs for bus::MmioGrant<regs::Bytes> {
    fn read8(&self, at: usize) -> u8 {
        (**self).read8(at)
    }
    fn read16(&self, at: usize) -> u16 {
        (**self).read16(at)
    }
    fn read32(&self, at: usize) -> u32 {
        (**self).read32(at)
    }
    fn write8(&self, at: usize, v: u8) {
        (**self).write8(at, v);
    }
    fn write16(&self, at: usize, v: u16) {
        (**self).write16(at, v);
    }
    fn write32(&self, at: usize, v: u32) {
        (**self).write32(at, v);
    }
}

/// The bytes of a slot's register window.
pub const WINDOW: usize = 0x100;

pub const DMA_ADDRESS: usize = 0x00;
pub const BLOCK_SIZE: usize = 0x04;
pub const BLOCK_COUNT: usize = 0x06;
pub const ARGUMENT: usize = 0x08;
pub const TRANSFER_MODE: usize = 0x0c;
/// The flags in the low byte, the command in the high one.
pub const COMMAND: usize = 0x0e;
pub const RESPONSE: usize = 0x10;
pub const BUFFER: usize = 0x20;
pub const PRESENT_STATE: usize = 0x24;
pub const HOST_CONTROL: usize = 0x28;
pub const POWER_CONTROL: usize = 0x29;
pub const BLOCK_GAP_CONTROL: usize = 0x2a;
pub const WAKE_UP_CONTROL: usize = 0x2b;
pub const CLOCK_CONTROL: usize = 0x2c;
pub const TIMEOUT_CONTROL: usize = 0x2e;
pub const SOFTWARE_RESET: usize = 0x2f;
pub const INT_STATUS: usize = 0x30;
pub const INT_ENABLE: usize = 0x34;
pub const SIGNAL_ENABLE: usize = 0x38;
pub const ACMD12_ERR: usize = 0x3c;
pub const HOST_CONTROL2: usize = 0x3e;
pub const CAPABILITIES: usize = 0x40;
pub const CAPABILITIES2: usize = 0x44;
pub const MAX_CURRENT: usize = 0x48;
pub const ADMA_ERR: usize = 0x54;
pub const ADMA_ADDRESS_LO: usize = 0x58;
pub const SLOT_INT_STATUS: usize = 0xfc;
pub const HOST_VERSION: usize = 0xfe;

/// [`TRANSFER_MODE`].
pub mod mode {
    pub const DMA: u16 = 0x01;
    pub const BLOCK_COUNT: u16 = 0x02;
    pub const ACMD12: u16 = 0x04;
    pub const READ: u16 = 0x10;
    pub const MULTI: u16 = 0x20;
}

/// [`COMMAND`]'s flags.
pub mod flag {
    pub const LONG: u16 = 0x01;
    pub const SHORT: u16 = 0x02;
    pub const SHORT_BUSY: u16 = 0x03;
    pub const CRC: u16 = 0x08;
    pub const INDEX: u16 = 0x10;
    pub const DATA: u16 = 0x20;
    pub const ABORT: u16 = 0xc0;
}

/// [`PRESENT_STATE`].
pub mod state {
    pub const CMD_INHIBIT: u32 = 0x0000_0001;
    pub const DAT_INHIBIT: u32 = 0x0000_0002;
    pub const SPACE_AVAILABLE: u32 = 0x0000_0400;
    pub const DATA_AVAILABLE: u32 = 0x0000_0800;
    pub const CARD_PRESENT: u32 = 0x0001_0000;
    /// Set for a card that may be written.
    pub const WRITE_PROTECT: u32 = 0x0008_0000;
}

/// [`HOST_CONTROL`].
pub mod ctrl {
    pub const LED: u8 = 0x01;
    pub const FOUR_BIT: u8 = 0x02;
    pub const HIGH_SPEED: u8 = 0x04;
    pub const ADMA2: u8 = 0x10;
    pub const DMA_MASK: u8 = 0x18;
}

/// [`POWER_CONTROL`].
pub mod power {
    pub const ON: u8 = 0x01;
    pub const V180: u8 = 0x0a;
    pub const V300: u8 = 0x0c;
    pub const V330: u8 = 0x0e;
}

/// [`CLOCK_CONTROL`].
pub mod clock {
    pub const CARD: u16 = 0x0004;
    pub const STABLE: u16 = 0x0002;
    pub const INTERNAL: u16 = 0x0001;
}

/// [`SOFTWARE_RESET`].
pub mod reset {
    pub const ALL: u8 = 0x01;
    pub const CMD: u8 = 0x02;
    pub const DATA: u8 = 0x04;
}

/// [`INT_STATUS`], [`INT_ENABLE`] and [`SIGNAL_ENABLE`].
pub mod int {
    pub const RESPONSE: u32 = 0x0000_0001;
    pub const DATA_END: u32 = 0x0000_0002;
    pub const DMA_END: u32 = 0x0000_0008;
    pub const SPACE_AVAIL: u32 = 0x0000_0010;
    pub const DATA_AVAIL: u32 = 0x0000_0020;
    pub const CARD_INSERT: u32 = 0x0000_0040;
    pub const CARD_REMOVE: u32 = 0x0000_0080;
    /// Some error bit is set.
    pub const ERROR: u32 = 0x0000_8000;
    pub const TIMEOUT: u32 = 0x0001_0000;
    pub const CRC: u32 = 0x0002_0000;
    pub const END_BIT: u32 = 0x0004_0000;
    pub const INDEX: u32 = 0x0008_0000;
    pub const DATA_TIMEOUT: u32 = 0x0010_0000;
    pub const DATA_CRC: u32 = 0x0020_0000;
    pub const DATA_END_BIT: u32 = 0x0040_0000;
    pub const BUS_POWER: u32 = 0x0080_0000;
    pub const ACMD12: u32 = 0x0100_0000;
    pub const ADMA: u32 = 0x0200_0000;

    pub const CARD: u32 = CARD_INSERT | CARD_REMOVE;
    pub const CMD_ERRORS: u32 = TIMEOUT | CRC | END_BIT | INDEX;
    pub const DATA_ERRORS: u32 = DATA_TIMEOUT | DATA_CRC | DATA_END_BIT;
    /// What a slot has on, besides the card's coming and going.
    pub const ON: u32 = CMD_ERRORS
        | DATA_ERRORS
        | BUS_POWER
        | ACMD12
        | ADMA
        | DATA_AVAIL
        | SPACE_AVAIL
        | DMA_END
        | DATA_END
        | RESPONSE;
}

/// [`CAPABILITIES`].
pub mod caps {
    pub const TIMEOUT_CLOCK: u32 = 0x0000_003f;
    pub const TIMEOUT_MHZ: u32 = 0x0000_0080;
    pub const ADMA2: u32 = 0x0008_0000;
    pub const HIGH_SPEED: u32 = 0x0020_0000;
    pub const VDD_330: u32 = 0x0100_0000;
    pub const VDD_300: u32 = 0x0200_0000;
    pub const VDD_180: u32 = 0x0400_0000;
    pub const SLOT_TYPE: u32 = 0xc000_0000;
    pub const SLOT_EMBEDDED: u32 = 0x4000_0000;
}

/// [`HOST_VERSION`]'s low byte from version 3 on.
pub const VERSION_3: u8 = 2;
