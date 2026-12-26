// SPDX-License-Identifier: BSD-2-Clause
//! The controller's registers (specification section 3.3): byte offsets
//! into the memory BAR, and the bit fields the driver uses.

#![allow(
    clippy::cast_possible_truncation,
    reason = "each cast takes one field of a register"
)]

/// Global capabilities (16 bits).
pub const GCAP: usize = 0x00;
/// Global control (32 bits).
pub const GCTL: usize = 0x08;
/// Wake enable (16 bits).
pub const WAKEEN: usize = 0x0c;
/// State change status (16 bits): one bit per codec address that came out
/// of reset.
pub const STATESTS: usize = 0x0e;
/// Interrupt control (32 bits).
pub const INTCTL: usize = 0x20;
/// Interrupt status (32 bits).
pub const INTSTS: usize = 0x24;
/// Command output ring buffer, lower base (32 bits).
pub const CORBLBASE: usize = 0x40;
/// Command output ring buffer, upper base (32 bits).
pub const CORBUBASE: usize = 0x44;
/// Command output ring buffer, write pointer (16 bits).
pub const CORBWP: usize = 0x48;
/// Command output ring buffer, read pointer (16 bits).
pub const CORBRP: usize = 0x4a;
/// Command output ring buffer, control (8 bits).
pub const CORBCTL: usize = 0x4c;
/// Command output ring buffer, size (8 bits).
pub const CORBSIZE: usize = 0x4e;
/// Response input ring buffer, lower base (32 bits).
pub const RIRBLBASE: usize = 0x50;
/// Response input ring buffer, upper base (32 bits).
pub const RIRBUBASE: usize = 0x54;
/// Response input ring buffer, write pointer (16 bits).
pub const RIRBWP: usize = 0x58;
/// Response interrupt count (16 bits).
pub const RINTCNT: usize = 0x5a;
/// Response ring status (one byte): a write of 1 clears a bit.
pub const RIRBSTS: usize = 0x5d;
/// `RIRBSTS`: `RINTCNT` responses have come since it was last cleared.
pub const RIRBSTS_RINTFL: u8 = 1 << 0;
/// Response input ring buffer, control (8 bits).
pub const RIRBCTL: usize = 0x5c;
/// Response input ring buffer, size (8 bits).
pub const RIRBSIZE: usize = 0x5e;
/// DMA position buffer, lower base (32 bits).
pub const DPLBASE: usize = 0x70;
/// DMA position buffer, upper base (32 bits).
pub const DPUBASE: usize = 0x74;
/// The first stream descriptor.
pub const SD_BASE: usize = 0x80;
/// The distance between stream descriptors.
pub const SD_STEP: usize = 0x20;

/// `GCTL`: controller reset is released (the controller is running).
pub const GCTL_CRST: u32 = 1 << 0;
/// `GCTL`: accept unsolicited responses.
pub const GCTL_UNSOL: u32 = 1 << 8;

/// `CORBRP`: reset the read pointer.
pub const CORBRP_RST: u16 = 1 << 15;
/// `CORBCTL`: the DMA engine runs.
pub const CORBCTL_RUN: u8 = 1 << 1;
/// `RIRBWP`: reset the write pointer.
pub const RIRBWP_RST: u16 = 1 << 15;
/// `RIRBCTL`: `RIRBSTS_RINTFL` is set, and an interrupt asked for.
pub const RIRBCTL_RINTCTL: u8 = 1 << 0;
/// `RIRBCTL`: the DMA engine runs.
pub const RIRBCTL_DMAEN: u8 = 1 << 1;

/// What `GCAP` says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// Output streams.
    pub output_streams: u8,
    /// Input streams.
    pub input_streams: u8,
    /// Bidirectional streams.
    pub bidirectional_streams: u8,
    /// Serial data output signals, as the field's power of two.
    pub serial_data_out: u8,
    /// Whether 64-bit addresses are supported.
    pub addr64: bool,
}

impl Caps {
    /// Decodes `GCAP`.
    #[must_use]
    pub const fn of(gcap: u16) -> Self {
        Self {
            output_streams: (gcap >> 12) as u8 & 0xf,
            input_streams: (gcap >> 8) as u8 & 0xf,
            bidirectional_streams: (gcap >> 3) as u8 & 0x1f,
            serial_data_out: (gcap >> 1) as u8 & 0x3,
            addr64: gcap & 1 != 0,
        }
    }

    /// The streams in all.
    #[must_use]
    pub const fn streams(self) -> usize {
        self.output_streams as usize
            + self.input_streams as usize
            + self.bidirectional_streams as usize
    }
}

/// A ring's size, from its `SIZE` register: the largest the capability
/// bits (7:4) offer. `None` if it offers none, which FreeBSD treats as
/// 256 entries and writes back.
#[must_use]
pub const fn ring_entries(size_reg: u8) -> Option<u16> {
    let cap = size_reg >> 4 & 0xf;
    if cap & 0b100 != 0 {
        Some(256)
    } else if cap & 0b010 != 0 {
        Some(16)
    } else if cap & 0b001 != 0 {
        Some(2)
    } else {
        None
    }
}

/// The `SIZE` register's size-selection field (bits 1:0) for a ring of
/// `entries` (2, 16 or 256).
#[must_use]
pub const fn ring_size_select(entries: u16) -> u8 {
    match entries {
        256 => 2,
        16 => 1,
        _ => 0,
    }
}

/// Whether codec address `cad` came out of reset, by `STATESTS`.
#[must_use]
pub const fn codec_present(statests: u16, cad: u8) -> bool {
    cad < 15 && statests & (1 << cad) != 0
}

/// The most codec addresses (`HDAC_CODEC_MAX`).
pub const CODEC_MAX: usize = 15;

/// Bytes of the 32-bit word at `word` (a multiple of 4) that are status
/// bits a write of 1 clears: `STATESTS` beside `WAKEEN`, `CORBSTS` beside
/// `CORBCTL`, `RIRBSTS` beside `RIRBCTL`, and each stream's status beside
/// its control bytes. A controller that takes only whole-word accesses
/// writes them as 0 when it changes a neighbour, so a narrow write never
/// clears status it did not mean to (clean-room `sky1-audio` 02 §2.2.1).
#[must_use]
pub const fn w1c_bytes(word: usize) -> u32 {
    match word {
        0x0c => 0xffff_0000,
        0x4c | 0x5c => 0x0000_ff00,
        // The 30 stream descriptors at most (`GCAP`'s counts are 4 bits
        // each, 15 + 15); nothing past them.
        w if w >= SD_BASE
            && w < SD_BASE + 30 * SD_STEP
            && (w - SD_BASE).is_multiple_of(SD_STEP) =>
        {
            0xff00_0000
        }
        _ => 0,
    }
}

/// A narrow register's place in its word: the word's offset, the shift,
/// and the mask of `width` bytes (1 or 2) at `offset`.
#[must_use]
pub const fn narrow(offset: usize, width: usize) -> (usize, u32, u32) {
    let shift = (offset & 3) as u32 * 8;
    let mask = if width >= 4 {
        u32::MAX
    } else {
        ((1u32 << (width * 8)) - 1) << shift
    };
    (offset & !3, shift, mask)
}

/// The word to write so that the `width` bytes at `offset` become `value`
/// and the rest of `current` (the word read back) stays as it is, but for
/// the word's write-1-to-clear status bytes, written as 0 unless they are
/// the ones meant.
#[must_use]
pub const fn merge(current: u32, offset: usize, width: usize, value: u32) -> u32 {
    let (word, shift, mask) = narrow(offset, width);
    let keep = current & !w1c_bytes(word) & !mask;
    keep | (value << shift) & mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_registers_in_their_words() {
        assert_eq!(narrow(GCAP, 2), (0x00, 0, 0xffff));
        assert_eq!(narrow(STATESTS, 2), (0x0c, 16, 0xffff_0000));
        assert_eq!(narrow(CORBRP, 2), (0x48, 16, 0xffff_0000));
        assert_eq!(narrow(RIRBCTL, 1), (0x5c, 0, 0xff));
        assert_eq!(narrow(CORBSIZE, 1), (0x4c, 16, 0x00ff_0000));
        assert_eq!(narrow(SD_BASE + 0x23, 1), (SD_BASE + 0x20, 24, 0xff00_0000));
        assert_eq!(narrow(GCTL, 4), (GCTL, 0, u32::MAX));
    }

    #[test]
    fn a_narrow_write_spares_its_neighbours_status() {
        // WAKEEN beside STATESTS with two codecs' bits set: writing WAKEEN
        // must not clear them.
        let cur = 0x0005_0000;
        assert_eq!(merge(cur, WAKEEN, 2, 0), 0);
        // Writing STATESTS itself clears exactly what is asked.
        assert_eq!(merge(cur, STATESTS, 2, 0x0005), 0x0005_0000);
        // RIRBCTL beside a stuck RIRBSTS and a RIRBSIZE: the size stays.
        let cur = 0x0042_0103;
        assert_eq!(merge(cur, RIRBCTL, 1, 0x02), 0x0042_0002);
        // CORBSIZE keeps CORBCTL, drops CORBSTS.
        assert_eq!(merge(0x0002_0102, CORBSIZE, 1, 0x02), 0x0002_0002);
        // A stream's control byte keeps the other control bytes and drops
        // the status byte; its status byte is written as asked.
        let sd = SD_BASE + 3 * SD_STEP;
        assert_eq!(merge(0x1c10_0002, sd, 1, 0x06), 0x0010_0006);
        assert_eq!(merge(0x1c10_0002, sd + 3, 1, 0x1c), 0x1c10_0002);
        // Words without status are merged plainly.
        assert_eq!(merge(0x1234_5678, CORBWP, 2, 0x00ff), 0x1234_00ff);
        // The last descriptor has status; the alias space past them none.
        assert_eq!(w1c_bytes(SD_BASE + 29 * SD_STEP), 0xff00_0000);
        assert_eq!(w1c_bytes(SD_BASE + 30 * SD_STEP), 0);
        assert_eq!(w1c_bytes(0x2080), 0);
    }

    #[test]
    fn caps_of_a_controller_with_four_streams_each_way() {
        let c = Caps::of(0x4401);
        assert_eq!(c.output_streams, 4);
        assert_eq!(c.input_streams, 4);
        assert_eq!(c.bidirectional_streams, 0);
        assert!(c.addr64);
        assert_eq!(c.streams(), 8);
    }

    #[test]
    fn ring_sizes() {
        assert_eq!(ring_entries(0x40), Some(256));
        assert_eq!(ring_entries(0x70), Some(256));
        assert_eq!(ring_entries(0x20), Some(16));
        assert_eq!(ring_entries(0x10), Some(2));
        assert_eq!(ring_entries(0x00), None);
        assert_eq!(ring_size_select(256), 2);
        assert_eq!(ring_size_select(16), 1);
        assert_eq!(ring_size_select(2), 0);
    }

    #[test]
    fn codecs_by_state_change_bit() {
        assert!(codec_present(0b101, 0));
        assert!(!codec_present(0b101, 1));
        assert!(codec_present(0b101, 2));
        // Address 15 does not exist.
        assert!(!codec_present(0xffff, 15));
    }
}
