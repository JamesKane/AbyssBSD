// SPDX-License-Identifier: MIT
// Copyright 2012-15 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The board's outputs, as its video BIOS lists them (`bios_parser2.c`): a
//! path from each connector to the encoder block behind it, with the plug
//! line and the side channel that go with it. Nothing here touches the chip.

use alloc::vec::Vec;

use displayport::dpcd::Rate;

use crate::rdna2::dmcub::Wires;
use crate::vbios::Image;

/// Data tables, with the versions this knows.
const PINS: (usize, [u8; 2]) = (12, [2, 1]);
const OBJECTS: (usize, [u8; 2]) = (22, [1, 4]);

/// `mmDC_GPIO_HPD_A`, and which of its bits is whose.
const PLUG_PINS: u32 = 0x5db5;
const PLUG_BITS: [u8; 6] = [0, 8, 16, 24, 26, 28];
/// `mmDC_GPIO_DDC1_A`; the next line's is four on.
const CHANNEL_PINS: u32 = 0x5d91;

/// What a connector is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    DisplayPort,
    Hdmi,
}

/// One of the board's outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    pub kind: Kind,
    /// The connector's object number.
    pub connector: u8,
    /// The encoder block, whose number its physical layer shares, from 0.
    pub block: u8,
    /// The plug line, from 0.
    pub pin: u8,
    /// The side channel, or the I2C line of the same number, from 0.
    pub channel: u8,
    /// The fastest link the board is made for.
    pub rate: Rate,
}

impl Output {
    /// Its transmitter, for the display microcontroller's commands.
    #[must_use]
    pub const fn wires(&self) -> Wires {
        Wires {
            phy: self.block,
            pin: self.pin,
            connector: self.connector,
        }
    }
}

fn bytes<const N: usize>(image: &Image, at: usize) -> Option<[u8; N]> {
    let b = image.bytes.get(at..at.checked_add(N)?)?;
    b.try_into().ok()
}

fn half(image: &Image, at: usize) -> Option<u16> {
    bytes(image, at).map(u16::from_le_bytes)
}

/// Where a table of the wanted version is, and its size.
fn table(image: &Image, (index, version): (usize, [u8; 2])) -> Option<(usize, usize)> {
    let at = image.data_table(index)?;
    (bytes::<2>(image, at + 2)? == version).then_some(())?;
    Some((at, usize::from(half(image, at)?)))
}

/// The register index and the bit of the pin table's entry `id`.
fn pin(image: &Image, id: u8) -> Option<(u32, u8)> {
    let (at, size) = table(image, PINS)?;
    let entries = image.bytes.get(at + 4..at.checked_add(size)?)?;
    let e = entries.as_chunks::<8>().0.iter().find(|e| e[6] == id)?;
    Some((u32::from_le_bytes([e[0], e[1], e[2], e[3]]), e[4]))
}

fn plug_line(image: &Image, id: u8) -> Option<u8> {
    let (register, bit) = pin(image, id)?;
    let line = (0..).zip(PLUG_BITS).find(|(_, b)| *b == bit)?.0;
    (register == PLUG_PINS).then_some(line)
}

fn channel_line(image: &Image, id: u8) -> Option<u8> {
    let (register, _) = pin(image, id)?;
    let line = register.checked_sub(CHANNEL_PINS)?;
    (line % 4 == 0 && line < 24).then_some(())?;
    u8::try_from(line / 4).ok()
}

/// The first record of kind `kind` in the list at `at`, without its header.
fn record<const N: usize>(image: &Image, mut at: usize, kind: u8) -> Option<[u8; N]> {
    const END: u8 = 0xff;
    // More than any object has: a damaged list must end too.
    for _ in 0..32 {
        let [found, size] = bytes::<2>(image, at)?;
        if found == END || size < 2 {
            return None;
        }
        if found == kind && usize::from(size) >= N + 2 {
            return bytes(image, at + 2);
        }
        at += usize::from(size);
    }
    None
}

/// The encoder block of an encoder object (`UNIPHY`, `UNIPHY1` and
/// `UNIPHY2`, each with two links).
fn block(encoder: u16) -> Option<u8> {
    let first = match encoder & 0xff {
        0x1e => 0,
        0x20 => 2,
        0x21 => 4,
        _ => return None,
    };
    match encoder >> 8 & 0xf {
        1 => Some(first),
        2 => Some(first + 1),
        _ => None,
    }
}

/// The board's outputs in the video BIOS's order. Those of other kinds, or
/// not wholly described, are left out.
#[must_use]
pub fn outputs(image: &Image) -> Vec<Output> {
    const PATH: usize = 16;
    let Some((at, size)) = table(image, OBJECTS) else {
        return Vec::new();
    };
    let count = usize::from(image.bytes.get(at + 6).copied().unwrap_or(0));
    let room = size.saturating_sub(8) / PATH;
    (0..count.min(room))
        .filter_map(|n| output(image, at, at + 8 + PATH * n))
        .collect()
}

fn output(image: &Image, table: usize, path: usize) -> Option<Output> {
    /// The kinds of record: the I2C line, the plug line, and what the encoder
    /// can do, with its bits.
    const LINE: u8 = 1;
    const PLUG: u8 = 2;
    const ABILITIES: u8 = 20;
    const FAST_2: u32 = 1 << 1;
    const FAST_3: u32 = 1 << 3;
    let connector = half(image, path)?;
    let kind = match connector & 0xff {
        0x13 => Kind::DisplayPort,
        0x0c => Kind::Hdmi,
        _ => return None,
    };
    let records = table + usize::from(half(image, path + 2)?);
    let encoder = half(image, path + 4)?;
    let encoder_records = table + usize::from(half(image, path + 8)?);
    let [line, _] = record::<2>(image, records, LINE)?;
    let [plug, _] = record::<2>(image, records, PLUG)?;
    let abilities = record::<4>(image, encoder_records, ABILITIES).map_or(0, u32::from_le_bytes);
    let rate = match abilities {
        a if a & FAST_3 != 0 => Rate::Hbr3,
        a if a & FAST_2 != 0 => Rate::Hbr2,
        _ => Rate::Hbr,
    };
    Some(Output {
        kind,
        connector: connector.to_le_bytes()[0],
        block: block(encoder)?,
        pin: plug_line(image, plug)?,
        channel: channel_line(image, line)?,
        rate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// The two tables of the build server's card, byte for byte.
    const BOARD_OBJECTS: &str = "\
        88000104 88060400 13314800 21210000 6c000000 08000000 13325100 1e210000 \
        73000000 80000000 0c315a00 20210000 7a000000 00020000 0c326300 20220000 \
        81000000 00040000 01049500 02040600 ff010493 00020401 00ff0104 91000204 \
        0400ff01 04900002 040200ff 14060f0e 0000ff14 060f0e00 00ff1406 0f0e0000 \
        ff14060f 0e0000ff";
    const BOARD_PINS: [[u8; 8]; 13] = {
        const fn plug(bit: u8, mask: u8, id: u8) -> [u8; 8] {
            [0xb5, 0x5d, 0, 0, bit, mask, id, 0]
        }
        const fn line(register: u8, id: u8) -> [u8; 8] {
            [register, 0x5d, 0, 0, 8, 8, id, 0]
        }
        [
            plug(0, 0, 1),
            plug(8, 8, 2),
            plug(16, 16, 3),
            plug(24, 20, 4),
            plug(26, 24, 5),
            plug(28, 28, 6),
            line(0x91, 0x90),
            line(0x95, 0x91),
            line(0x99, 0x92),
            line(0x9d, 0x93),
            line(0xa1, 0x94),
            line(0xa5, 0x95),
            line(0xa9, 0x97),
        ]
    };

    fn hex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text
            .bytes()
            .filter_map(|b| char::from(b).to_digit(16))
            .map(|d| u8::try_from(d).unwrap())
            .collect();
        digits.chunks(2).map(|c| c[0] << 4 | c[1]).collect()
    }

    fn board() -> Vec<u8> {
        let mut rom = vec![0u8; 0x400];
        let mut put = |at: usize, b: &[u8]| rom[at..at + b.len()].copy_from_slice(b);
        put(0, &[0x55, 0xaa]);
        put(0x48, &[0x50, 0]);
        put(0x54, b"ATOM");
        // The two lists of tables: no commands, and data up to number 22.
        put(0x6e, &[0x80, 0, 0x90, 0]);
        put(0x80, &[4, 0]);
        put(0x90, &[50, 0]);
        put(0x94 + 2 * 12, &[0x00, 0x01]);
        put(0x94 + 2 * 22, &[0x00, 0x02]);
        put(0x100, &[108, 0, 2, 1]);
        put(0x104, BOARD_PINS.as_flattened());
        put(0x200, &hex(BOARD_OBJECTS));
        rom
    }

    fn found(rom: Vec<u8>) -> Vec<Output> {
        outputs(&Image::parse(rom).unwrap())
    }

    #[test]
    fn the_boards_outputs_are_the_ones_its_registers_show() {
        let of = |kind, connector, block, pin, channel| Output {
            kind,
            connector,
            block,
            pin,
            channel,
            rate: Rate::Hbr3,
        };
        assert_eq!(
            found(board()),
            [
                // The monitor's, as the firmware had it running: encoder 4,
                // plug line 5, side channel 5.
                of(Kind::DisplayPort, 0x13, 4, 5, 5),
                of(Kind::DisplayPort, 0x13, 0, 0, 3),
                of(Kind::Hdmi, 0x0c, 2, 3, 1),
                of(Kind::Hdmi, 0x0c, 3, 1, 0),
            ]
        );
    }

    #[test]
    fn a_damaged_table_gives_fewer_outputs_and_no_panic() {
        // Another version.
        let mut rom = board();
        rom[0x203] = 5;
        assert!(found(rom).is_empty());
        // More paths than there is room for.
        let mut rom = board();
        rom[0x206] = 0xff;
        assert_eq!(found(rom).len(), 4);
        // Every byte of either table wrong, one at a time.
        for at in (0x100..0x16c).chain(0x200..0x288) {
            for value in [0, 1, 0x7f, 0xff] {
                let mut rom = board();
                rom[at] = value;
                assert!(found(rom).len() <= 8);
            }
        }
        // A list that is cut off.
        let mut rom = board();
        rom.truncate(0x24a);
        assert!(found(rom).is_empty());
    }
}
