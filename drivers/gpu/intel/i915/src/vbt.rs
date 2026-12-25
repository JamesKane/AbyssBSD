// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The Video BIOS Table: what the board's maker wired to the GPU. Firmware
//! leaves it in the OpRegion, whose address is in PCI configuration space.
//! Everything in it is checked against the length of what was read.

use alloc::vec::Vec;
use displayport::dpcd::Rate;

/// The size of the OpRegion up to the end of mailbox 4.
pub const OPREGION_LEN: usize = 0x2000;
const OPREGION_SIGNATURE: &[u8] = b"IntelGraphicsMem";
/// Mailbox 4: the table itself, up to 6 KiB of it.
const MAILBOX4: usize = 0x400;
const MAILBOX4_END: usize = 0x1c00;
/// The block with the list of ports.
const GENERAL_DEFINITIONS: u8 = 2;

/// Why there is no table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The memory is not an OpRegion.
    NotOpRegion,
    /// Mailbox 4 has no Video BIOS Table.
    NoTable,
    /// The table runs past its end, or past the mailbox.
    Truncated,
    /// It has no list of ports, or entries too short to say anything.
    NoPorts,
}

/// A port of the display engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Port {
    A,
    B,
    C,
    D,
    E,
}

impl Port {
    pub const ALL: [Self; 5] = [Self::A, Self::B, Self::C, Self::D, Self::E];

    /// Its number in registers.
    #[must_use]
    pub const fn index(self) -> u32 {
        self as u32
    }

    /// Its letter.
    #[must_use]
    pub const fn letter(self) -> char {
        match self {
            Self::A => 'A',
            Self::B => 'B',
            Self::C => 'C',
            Self::D => 'D',
            Self::E => 'E',
        }
    }
}

/// A port the table lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    pub port: Port,
    pub hdmi: bool,
    pub display_port: bool,
    /// A panel inside the machine.
    pub internal: bool,
    /// The wires of the monitor's EDID, as the I2C controller numbers them.
    /// `None` for a number the table's own list does not have.
    pub ddc_pin: Option<u8>,
    /// The port whose DisplayPort side channel it uses.
    pub aux: Option<Port>,
    /// The transmitter's signal level for HDMI, by the table's numbers.
    pub hdmi_level: Option<u8>,
    /// Extra current for HDMI, and for DisplayPort.
    pub hdmi_boost: Option<u8>,
    pub dp_boost: Option<u8>,
    /// The fastest DisplayPort link the board takes.
    pub dp_rate: Rate,
}

/// The table, as far as it is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vbt {
    /// The version of its data blocks.
    pub version: u16,
    pub outputs: Vec<Output>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    let v = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(v.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let v = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(v.try_into().ok()?))
}

/// The table in the OpRegion `region`.
///
/// # Errors
///
/// As [`Error`] says.
pub fn from_opregion(region: &[u8]) -> Result<Vbt, Error> {
    if !region.starts_with(OPREGION_SIGNATURE) {
        return Err(Error::NotOpRegion);
    }
    let end = region.len().min(MAILBOX4_END);
    parse(region.get(MAILBOX4..end).ok_or(Error::NoTable)?)
}

/// The table at the start of `b`.
///
/// # Errors
///
/// As [`Error`] says.
pub fn parse(b: &[u8]) -> Result<Vbt, Error> {
    if !b.starts_with(b"$VBT") {
        return Err(Error::NoTable);
    }
    let size = usize::from(u16_at(b, 24).ok_or(Error::Truncated)?);
    let b = b.get(..size).ok_or(Error::Truncated)?;
    let bdb = u32_at(b, 28).ok_or(Error::Truncated)?;
    let bdb = usize::try_from(bdb).map_err(|_| Error::Truncated)?;
    let b = b.get(bdb..).ok_or(Error::Truncated)?;
    if !b.starts_with(b"BIOS_DATA_BLOCK") {
        return Err(Error::NoTable);
    }
    let version = u16_at(b, 16).ok_or(Error::Truncated)?;
    let header = usize::from(u16_at(b, 18).ok_or(Error::Truncated)?);
    let size = usize::from(u16_at(b, 20).ok_or(Error::Truncated)?);
    let b = b.get(..size).ok_or(Error::Truncated)?;
    let ports = block(b, header, GENERAL_DEFINITIONS)?.ok_or(Error::NoPorts)?;
    Ok(Vbt {
        version,
        outputs: outputs(ports, version)?,
    })
}

/// The data of block `id`, in the list of blocks at `at`.
fn block(b: &[u8], mut at: usize, id: u8) -> Result<Option<&[u8]>, Error> {
    while at < b.len() {
        let this = b[at];
        let len = usize::from(u16_at(b, at + 1).ok_or(Error::Truncated)?);
        let data = b.get(at + 3..at + 3 + len).ok_or(Error::Truncated)?;
        if this == id {
            return Ok(Some(data));
        }
        at += 3 + len;
    }
    Ok(None)
}

/// The ports in the general definitions: a header of five bytes, whose last
/// is the size of an entry, and the entries.
fn outputs(b: &[u8], version: u16) -> Result<Vec<Output>, Error> {
    const HEADER: usize = 5;
    /// Up to the side channel's byte.
    const ENTRY_MIN: usize = 26;
    let entry = usize::from(*b.get(4).ok_or(Error::NoPorts)?);
    if entry < ENTRY_MIN {
        return Err(Error::NoPorts);
    }
    Ok(b[HEADER..]
        .chunks_exact(entry)
        .filter_map(|e| output(e, version))
        .collect())
}

/// One entry, if it is in use and for a port this display engine has.
fn output(e: &[u8], version: u16) -> Option<Output> {
    const INTERNAL: u16 = 1 << 12;
    const NOT_HDMI: u16 = 1 << 11;
    const TMDS: u16 = 1 << 4;
    const DISPLAY_PORT: u16 = 1 << 2;
    const BOOST: u8 = 1 << 3;
    /// The versions that brought the signal level, and the boost.
    const LEVEL_SINCE: u16 = 158;
    const BOOST_SINCE: u16 = 196;
    /// The versions that brought the fastest link, and numbered it anew.
    const RATE_SINCE: u16 = 216;
    const RATE_ANEW: u16 = 230;
    let kind = u16_at(e, 2).filter(|&k| k != 0)?;
    let port = match e[16] {
        1 | 7 => Port::B,
        2 | 8 => Port::C,
        3 | 9 => Port::D,
        10 => Port::A,
        11 | 12 => Port::E,
        _ => return None,
    };
    let aux = match e[25] {
        0x40 => Some(Port::A),
        0x10 => Some(Port::B),
        0x20 => Some(Port::C),
        0x30 => Some(Port::D),
        _ => None,
    };
    // The current is by a list of three (`translate_iboost`).
    let boost = |shift: u32| {
        e.get(37)
            .filter(|_| version >= BOOST_SINCE && e[23] & BOOST != 0)
            .and_then(|b| [1, 3, 7].get(usize::from(b >> shift & 0xf)).copied())
    };
    let rate = e.get(38).map_or(0, |b| b & 7);
    Some(Output {
        port,
        hdmi: kind & TMDS != 0 && kind & NOT_HDMI == 0,
        display_port: kind & DISPLAY_PORT != 0,
        internal: kind & INTERNAL != 0,
        // The controllers of this chipset are 1, 2 and 4 (`cnp_ddc_pin_map`).
        ddc_pin: match e[19] {
            1 => Some(1),
            2 => Some(2),
            3 => Some(4),
            4 => Some(3),
            _ => None,
        },
        aux: aux.filter(|_| kind & DISPLAY_PORT != 0),
        hdmi_level: (version >= LEVEL_SINCE).then_some(e[7] & 0x1f),
        hdmi_boost: boost(4),
        dp_boost: boost(0),
        dp_rate: match (version, rate) {
            (RATE_SINCE..RATE_ANEW, 3) | (RATE_ANEW.., 1) => Rate::Rbr,
            (RATE_SINCE.., 2) => Rate::Hbr,
            (RATE_SINCE..RATE_ANEW, 1) | (RATE_ANEW.., 3) => Rate::Hbr2,
            _ => Rate::Hbr3,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    const ENTRY: usize = 38;

    /// An entry of the `OptiPlex` 3060's table: type, port, data pin, side channel.
    fn entry(kind: u16, port: u8, pin: u8, aux: u8) -> Vec<u8> {
        let mut e = vec![0; ENTRY];
        e[2..4].copy_from_slice(&kind.to_le_bytes());
        e[16] = port;
        e[19] = pin;
        e[25] = aux;
        e[7] = 8;
        e[37] = 0x20;
        e[23] = if port == 9 { 8 } else { 0 };
        e
    }

    fn table(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut defs = vec![2, 0, 0, 0, u8::try_from(ENTRY).unwrap()];
        entries.iter().for_each(|e| defs.extend(e));
        let mut bdb = b"BIOS_DATA_BLOCK ".to_vec();
        bdb.extend(212u16.to_le_bytes());
        bdb.extend(22u16.to_le_bytes());
        let blocks = 3 + 5 + 3 + defs.len();
        bdb.extend(u16::try_from(22 + blocks).unwrap().to_le_bytes());
        bdb.extend([1, 5, 0, 0, 0, 0, 0, 0]);
        bdb.push(2);
        bdb.extend(u16::try_from(defs.len()).unwrap().to_le_bytes());
        bdb.extend(defs);
        let mut b = b"$VBT SKYLAKE        ".to_vec();
        b.extend(100u16.to_le_bytes());
        b.extend(48u16.to_le_bytes());
        b.extend(u16::try_from(48 + bdb.len()).unwrap().to_le_bytes());
        b.extend([0, 0]);
        b.extend(48u32.to_le_bytes());
        b.resize(48, 0);
        b.extend(bdb);
        b
    }

    fn optiplex() -> Vec<u8> {
        table(&[
            entry(0x1806, 10, 3, 0x40),
            entry(0x60d2, 1, 1, 0),
            entry(0x60d6, 8, 2, 0x20),
            entry(0x60d6, 9, 3, 0x30),
            entry(0, 0, 0, 0),
        ])
    }

    /// What docs/graphics/intel-uhd630.md §2 says of the machine.
    fn check_optiplex(v: &Vbt) {
        assert_eq!(v.version, 212);
        let seen: Vec<_> = v
            .outputs
            .iter()
            .map(|o| (o.port, o.hdmi, o.display_port, o.internal, o.ddc_pin, o.aux))
            .collect();
        for want in [
            (Port::A, false, true, true, Some(4), Some(Port::A)),
            (Port::B, true, false, false, Some(1), None),
            (Port::C, true, true, false, Some(2), Some(Port::C)),
            (Port::D, true, true, false, Some(4), Some(Port::D)),
        ] {
            assert!(seen.contains(&want), "{want:?} not in {seen:?}");
        }
        assert_eq!(seen.len(), 4);
        for o in v.outputs.iter().filter(|o| o.hdmi) {
            let boost = (o.port == Port::D).then_some(7);
            assert_eq!((o.hdmi_level, o.hdmi_boost), (Some(8), boost));
            assert_eq!((o.dp_boost, o.dp_rate), (boost.map(|_| 1), Rate::Hbr3));
        }
    }

    #[test]
    fn the_optiplex_3060s_ports() {
        check_optiplex(&parse(&optiplex()).unwrap());
    }

    /// The machine's own OpRegion, which is not in the repository.
    #[test]
    fn the_captured_opregion() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../tests/corpus/opt3060/freebsd/opregion.bin"
        );
        if let Ok(b) = std::fs::read(path) {
            check_optiplex(&from_opregion(&b).unwrap());
        }
    }

    #[test]
    fn no_cut_or_changed_byte_panics() {
        let whole = optiplex();
        for n in 0..whole.len() {
            assert!(parse(&whole[..n]).is_err(), "{n}");
        }
        for at in 0..whole.len() {
            for v in [0, 1, 0x7f, 0xff] {
                let mut b = whole.clone();
                b[at] = v;
                let _ = parse(&b);
            }
        }
    }

    #[test]
    fn other_memory_is_refused() {
        assert_eq!(from_opregion(&[0; OPREGION_LEN]), Err(Error::NotOpRegion));
        let mut r = vec![0; OPREGION_LEN];
        r[..16].copy_from_slice(OPREGION_SIGNATURE);
        assert_eq!(from_opregion(&r), Err(Error::NoTable));
    }
}
