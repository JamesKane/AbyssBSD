// SPDX-License-Identifier: BSD-2-Clause
//! The card protocol: commands, status bits, and the registers a card
//! describes itself with (CID, CSD, SCR, SD status).
//!
//! Behavior reference: sys/dev/mmc/mmcreg.h and mmc.c's `mmc_decode_*`.

use alloc::format;
use alloc::string::String;

/// The sector a card's data is addressed in (`MMC_SECTOR_SIZE`).
pub const SECTOR: usize = 512;

/// Commands. Those of `acmd` follow [`APP_CMD`].
pub mod cmd {
    pub const GO_IDLE_STATE: u8 = 0;
    pub const ALL_SEND_CID: u8 = 2;
    pub const SEND_RELATIVE_ADDR: u8 = 3;
    pub const SWITCH_FUNC: u8 = 6;
    pub const SELECT_CARD: u8 = 7;
    pub const SEND_IF_COND: u8 = 8;
    pub const SEND_CSD: u8 = 9;
    pub const STOP_TRANSMISSION: u8 = 12;
    pub const SEND_STATUS: u8 = 13;
    pub const SET_BLOCKLEN: u8 = 16;
    pub const READ_SINGLE_BLOCK: u8 = 17;
    pub const READ_MULTIPLE_BLOCK: u8 = 18;
    pub const WRITE_BLOCK: u8 = 24;
    pub const WRITE_MULTIPLE_BLOCK: u8 = 25;
    pub const ERASE_WR_BLK_START: u8 = 32;
    pub const ERASE_WR_BLK_END: u8 = 33;
    pub const ERASE: u8 = 38;
    pub const APP_CMD: u8 = 55;
}

/// Application commands, sent after [`cmd::APP_CMD`].
pub mod acmd {
    pub const SET_BUS_WIDTH: u8 = 6;
    pub const SD_STATUS: u8 = 13;
    pub const SD_SEND_OP_COND: u8 = 41;
    pub const SET_CLR_CARD_DETECT: u8 = 42;
    pub const SEND_SCR: u8 = 51;
}

/// Card status bits (response R1).
pub mod r1 {
    pub const OUT_OF_RANGE: u32 = 1 << 31;
    pub const ADDRESS_ERROR: u32 = 1 << 30;
    pub const BLOCK_LEN_ERROR: u32 = 1 << 29;
    pub const WP_VIOLATION: u32 = 1 << 26;
    pub const CARD_IS_LOCKED: u32 = 1 << 25;
    pub const CARD_ECC_FAILED: u32 = 1 << 21;
    pub const CC_ERROR: u32 = 1 << 20;
    pub const ERROR: u32 = 1 << 19;
    pub const APP_CMD: u32 = 1 << 5;
    /// What a card says of a transfer that failed.
    pub const TRANSFER_ERRORS: u32 = OUT_OF_RANGE
        | ADDRESS_ERROR
        | BLOCK_LEN_ERROR
        | WP_VIOLATION
        | CARD_ECC_FAILED
        | CC_ERROR
        | ERROR;

    pub const STATE_TRAN: u32 = 4;
    pub const STATE_DATA: u32 = 5;
    pub const STATE_RCV: u32 = 6;

    /// The state the card was in when it took the command.
    #[must_use]
    pub const fn state(status: u32) -> u32 {
        (status >> 9) & 0xf
    }
}

/// Operating conditions (`MMC_OCR_*`).
pub mod ocr {
    /// The voltage window's bits, as FreeBSD's mask has them.
    pub const VOLTAGE: u32 = 0x3fff_ffff;
    pub const V290_300: u32 = 1 << 17;
    pub const V300_310: u32 = 1 << 18;
    pub const V320_330: u32 = 1 << 20;
    pub const V330_340: u32 = 1 << 21;
    /// High capacity: the host takes such cards, or the card is one.
    pub const CCS: u32 = 1 << 30;
    /// The card has finished powering up.
    pub const READY: u32 = 1 << 31;
}

/// `size` bits from bit `start` of a register of `bits.len()` words, the
/// most significant word first (`mmc_get_bits`).
#[must_use]
pub fn bits(words: &[u32], start: usize, size: usize) -> u32 {
    let mut v = 0u32;
    for b in (start..start + size).rev() {
        let word = words.len().checked_sub(b / 32 + 1).map_or(0, |i| words[i]);
        v = v << 1 | (word >> (b % 32) & 1);
    }
    v
}

/// The card identification register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cid {
    pub manufacturer: u8,
    pub oem: u16,
    pub product: [u8; 5],
    pub revision: u8,
    pub serial: u32,
    pub year: u16,
    pub month: u8,
}

impl Cid {
    /// Decodes an SD card's.
    #[must_use]
    pub fn parse(raw: &[u32; 4]) -> Self {
        let b = |start, size| bits(raw, start, size);
        let byte = |start| b(start, 8).to_le_bytes()[0];
        let half = |v: u32| u16::try_from(v).unwrap_or(0);
        Self {
            manufacturer: byte(120),
            oem: half(b(104, 16)),
            product: core::array::from_fn(|i| byte(96 - i * 8)),
            revision: byte(56),
            serial: b(24, 32),
            year: half(b(12, 8) + 2000),
            month: b(8, 4).to_le_bytes()[0],
        }
    }

    /// The card's serial number, its disk's `ident`.
    #[must_use]
    pub fn serial_string(&self) -> String {
        format!("{:08X}", self.serial)
    }

    /// The card as `mmcsd` names it (`mmc_format_card_id_string`):
    /// `SDHC SD16G 8.0 SN 0028FF59 MFG 08/2018 by 3 SD`.
    #[must_use]
    pub fn describe(&self, high_capacity: bool) -> String {
        let printable = |c: u8| (0x20..0x7f).contains(&c);
        let [a, b] = self.oem.to_be_bytes();
        let oem = if printable(a) && printable(b) {
            format!("{}{}", char::from(a), char::from(b))
        } else {
            format!("0x{:04x}", self.oem)
        };
        // The name ends at a NUL, and is printed on the console.
        let product: String = self
            .product
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| if printable(c) { char::from(c) } else { '?' })
            .collect();
        format!(
            "SD{} {product} {}.{} SN {:08X} MFG {:02}/{:04} by {} {oem}",
            if high_capacity { "HC" } else { "" },
            self.revision >> 4,
            self.revision & 0xf,
            self.serial,
            self.month,
            self.year,
            self.manufacturer,
        )
    }
}

/// What is used of the card-specific data register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Csd {
    /// Version 2: a high-capacity card.
    pub high_capacity: bool,
    /// The fastest clock without high speed, in Hz.
    pub tran_speed: u32,
    /// The command classes the card has.
    pub classes: u32,
    pub read_block: u32,
    pub write_block: u32,
    /// Bytes.
    pub capacity: u64,
    /// The smallest erase, in sectors.
    pub erase_sectors: u32,
}

impl Csd {
    /// Decodes version 1 or 2; `None` for another.
    #[must_use]
    pub fn parse(raw: &[u32; 4]) -> Option<Self> {
        const EXP: [u32; 8] = [1, 10, 100, 1000, 10_000, 100_000, 1_000_000, 10_000_000];
        const MANT: [u32; 16] = [
            0, 10, 12, 13, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 70, 80,
        ];
        let b = |start, size| bits(raw, start, size);
        let at = |v: u32| v as usize;
        let version = b(126, 2);
        let read_block = 1u32 << b(80, 4);
        let write_block = 1u32 << b(22, 4);
        let capacity = match version {
            0 => ((u64::from(b(62, 12)) + 1) << (b(47, 3) + 2)) * u64::from(read_block),
            1 => (u64::from(b(48, 22)) + 1) * 512 * 1024,
            _ => return None,
        };
        Some(Self {
            high_capacity: version == 1,
            tran_speed: EXP[at(b(96, 3))]
                .saturating_mul(10_000)
                .saturating_mul(MANT[at(b(99, 4))]),
            classes: b(84, 12),
            read_block,
            write_block,
            capacity,
            erase_sectors: ((b(39, 7) + 1).saturating_mul(write_block) / 512).max(1),
        })
    }
}

/// What is used of the SD configuration register.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scr {
    /// The physical layer's version: 1 and later have the switch command.
    pub version: u32,
    /// The data bus widths the card has.
    pub widths: u32,
}

impl Scr {
    /// It has a four-bit bus (`SD_SCR_BUS_WIDTH_4`).
    pub const WIDTH_4: u32 = 1 << 2;

    /// Decodes the register's eight bytes; all zero for a structure that
    /// is not known.
    #[must_use]
    pub fn parse(raw: &[u8; 8]) -> Self {
        let words = [be32(raw, 0), be32(raw, 4)];
        if bits(&words, 60, 4) != 0 {
            return Self::default();
        }
        Self {
            version: bits(&words, 56, 4),
            widths: bits(&words, 48, 4),
        }
    }
}

/// The erase sector the SD status gives, in sectors: its allocation unit
/// (`AU_SIZE`, bits 431 to 428), if it says.
#[must_use]
pub fn allocation_unit(status: &[u8; 64]) -> Option<u32> {
    let au = u32::from(status[10] >> 4);
    (au != 0).then(|| 16 << au)
}

/// The big-endian word at `at` (zero past the end).
fn be32(raw: &[u8], at: usize) -> u32 {
    raw.get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_be_bytes)
}

/// A card's size as `mmcsd` prints it: decimal units, rounded
/// (`mmcsd_pretty_size`).
#[must_use]
pub fn pretty_size(bytes: u64) -> String {
    let (mut n, mut unit) = (bytes, "");
    for u in ["k", "M", "G"] {
        if n < 1000 {
            break;
        }
        n = (n + 499) / 1000;
        unit = u;
    }
    format!("{n}{unit}B")
}
