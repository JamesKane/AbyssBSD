// SPDX-License-Identifier: MIT
// Copyright 2014 Advanced Micro Devices, Inc.
// Copyright 2016-2019 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The two-stage training of Navi 22's GDDR6 memory, which the security
//! processor's bootloader does for the driver (the reference's
//! `psp_v11_0_memory_training`): a long one at the first start, whose result
//! the driver keeps, and after a reset of the chip a short one from that
//! result. It must come before the secure OS, which ends the bootloader.

use alloc::vec::Vec;

use crate::navi::secure_os::{C2PMSG_35, C2PMSG_36, running};
use crate::regs::Window;
use crate::vbios::Image;

/// Video memory by offset, in words.
pub trait VideoMemory {
    fn read(&self, at: u64) -> u32;
    fn write(&self, at: u64, value: u32);
    /// Makes the writes visible to the chip.
    fn flush(&self);
}

/// Of the video BIOS's firmware table: the capabilities and the bit for this
/// training, and how much it reserves at the end of memory, in KiB.
const FIRMWARE_TABLE: usize = 4;
const CAPABILITIES: usize = 0x10;
const TWO_STAGES: u32 = 0x400;
const RESERVED_KIB: usize = 0x54;
/// What is reserved when the table does not say.
const RESERVED_DEFAULT: u64 = 64 << 10;

/// The security processor's database: from the end of memory, its cookie,
/// the most entries it has, the entry for the boot, and the bit in it.
pub const DATABASE: u64 = 1 << 20;
const COOKIE: u32 = 0x0ed5;
const ENTRIES: u32 = 0x40;
const BOOT_ENTRY: u32 = 5;
const BOOT_ENTRY_BYTES: u32 = 8;
const BOOT_TWO_STAGES: u32 = 2;

/// Where the bootloader leaves its result, from the end of memory; the
/// result's size, and the word it begins with.
pub const RESULT: u64 = 0x8000;
const RESULT_WORDS: usize = 0x1000 / 4;
const SIGNATURE: u32 = 0x5453_4942;
/// What the long training overwrites at the start of memory.
const OVERWRITTEN: u64 = 32 << 20;
/// It is kept in pieces of this size.
const PIECE: u64 = 1 << 20;

const LONG: u32 = 0x10_0000;
const SHORT: u32 = 0x20_0000;
/// How long a training may take.
const WAIT_US: u32 = 3_000_000;
const POLL_US: u32 = 100;

/// Where the results are, as offsets in video memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The bootloader's.
    pub from_chip: u64,
    /// The one it is given back, aligned to 1 MiB.
    pub to_chip: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No memory for what the long training overwrites.
    NoMemory,
    /// The bootloader did not finish.
    Unfinished { long: bool },
}

/// What was done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    /// The secure OS runs: too late, and not needed.
    NotNeeded,
    Long,
    Short,
}

/// Whether the board's memory of `bytes` is trained this way, and where the
/// results are.
pub fn place<V: VideoMemory + ?Sized>(image: &Image, v: &V, bytes: u64) -> Option<Place> {
    let table = image
        .data_table(FIRMWARE_TABLE)
        .and_then(|at| image.bytes.get(at..))?;
    let word = |at: usize| Some(u32::from_le_bytes(*table.get(at..)?.first_chunk::<4>()?));
    let &[_, _, major, minor, ..] = table else {
        return None;
    };
    if major != 3 || word(CAPABILITIES)? & TWO_STAGES == 0 || !in_database(v, bytes)? {
        return None;
    }
    let reserved = match minor {
        4 | 5 => u64::from(word(RESERVED_KIB)?) << 10,
        _ => 0,
    };
    let reserved = if reserved == 0 {
        RESERVED_DEFAULT
    } else {
        reserved
    };
    let mib = 1 << 20;
    Some(Place {
        from_chip: bytes.checked_sub(RESULT)?,
        to_chip: bytes
            .checked_sub(reserved)?
            .checked_sub(mib)?
            .next_multiple_of(mib),
    })
}

/// Whether the security processor's database asks for it; without one, or
/// without the entry, it is done. `None` if the memory is too small for one.
fn in_database<V: VideoMemory + ?Sized>(v: &V, bytes: u64) -> Option<bool> {
    let base = bytes.checked_sub(DATABASE)?;
    if v.read(base) & 0xffff != COOKIE {
        return Some(true);
    }
    // The count, then entries of a type, an offset and a size.
    let count = v.read(base + 4) & 0xffff;
    if count >= ENTRIES {
        return Some(true);
    }
    for i in 0..u64::from(count) {
        let entry = base + 8 + 8 * i;
        let place = v.read(entry + 4);
        if v.read(entry) == BOOT_ENTRY {
            let (offset, size) = (place & 0xffff, place >> 16);
            if size < BOOT_ENTRY_BYTES {
                return Some(true);
            }
            // Offsets are in bytes, and of words.
            return Some(v.read(base + u64::from(offset & !3)) & BOOT_TWO_STAGES != 0);
        }
    }
    Some(true)
}

fn send<W: Window + ?Sized>(
    w: &W,
    place: Place,
    long: bool,
    pause_us: &dyn Fn(u32),
) -> Result<(), Error> {
    w.write32(C2PMSG_36, u32::try_from(place.to_chip >> 20).unwrap_or(0));
    w.write32(C2PMSG_35, if long { LONG } else { SHORT });
    for _ in 0..WAIT_US / POLL_US {
        let v = w.read32(C2PMSG_35);
        if v != u32::MAX && v >> 31 != 0 {
            return Ok(());
        }
        pause_us(POLL_US);
    }
    Err(Error::Unfinished { long })
}

/// The long training, with what it overwrites kept and put back.
fn long<W: Window + ?Sized, V: VideoMemory + ?Sized>(
    w: &W,
    v: &V,
    place: Place,
    pause_us: &dyn Fn(u32),
) -> Result<(), Error> {
    let mut kept: Vec<Vec<u32>> = Vec::new();
    for start in (0..OVERWRITTEN / PIECE).map(|i| i * PIECE) {
        let mut piece = Vec::new();
        piece
            .try_reserve_exact(1 << 18)
            .map_err(|_| Error::NoMemory)?;
        piece.extend((start..start + PIECE).step_by(4).map(|at| v.read(at)));
        kept.push(piece);
    }
    let sent = send(w, place, true, pause_us);
    for (at, value) in (0..).step_by(4).zip(kept.iter().flatten()) {
        v.write(at, *value);
    }
    v.flush();
    sent
}

/// Trains the memory as it has to be: `kept` is the result of the last one,
/// `None` at the first start.
///
/// # Errors
///
/// [`Error`]; the memory is then not to be relied on.
pub fn train<W: Window + ?Sized, V: VideoMemory + ?Sized>(
    w: &W,
    v: &V,
    place: Place,
    kept: &mut Option<Vec<u32>>,
    pause_us: &dyn Fn(u32),
) -> Result<Done, Error> {
    if running(w) {
        return Ok(Done::NotNeeded);
    }
    let (first, mark) = (v.read(place.from_chip), v.read(place.from_chip + 12));
    let valid = kept
        .as_ref()
        .is_some_and(|k| k.len() == RESULT_WORDS && k[0] == SIGNATURE);
    // The long one at the first start, or when neither side has a result.
    let is_long = kept.is_none() || (!valid && first != SIGNATURE);
    if is_long {
        long(w, v, place, pause_us)?;
    }
    let newer = first == SIGNATURE && kept.as_ref().is_none_or(|k| !valid || k[3] != mark);
    if is_long || newer {
        *kept = Some(
            (0..RESULT_WORDS as u64)
                .map(|i| v.read(place.from_chip + 4 * i))
                .collect(),
        );
    }
    if is_long {
        return Ok(Done::Long);
    }
    for (at, value) in (place.to_chip..).step_by(4).zip(kept.iter().flatten()) {
        v.write(at, *value);
    }
    v.flush();
    send(w, place, false, pause_us)?;
    Ok(Done::Short)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navi::secure_os::running as os_runs;
    use alloc::collections::BTreeMap;
    use core::cell::RefCell;
    use std::vec;

    const BYTES: u64 = 12_272 << 20;

    /// A chip whose bootloader trains: the long one overwrites the start of
    /// memory and leaves a result, the short one looks for one.
    #[derive(Default)]
    struct Chip {
        memory: RefCell<BTreeMap<u64, u32>>,
        sent: RefCell<Vec<u32>>,
        address: RefCell<u32>,
        os: bool,
        dead: bool,
    }

    impl VideoMemory for Chip {
        fn read(&self, at: u64) -> u32 {
            assert!(at < BYTES && at.is_multiple_of(4));
            self.memory.borrow().get(&at).copied().unwrap_or(0)
        }
        fn write(&self, at: u64, value: u32) {
            assert!(at < BYTES);
            // Zero is what memory has anyway.
            if value == 0 {
                self.memory.borrow_mut().remove(&at);
            } else {
                self.memory.borrow_mut().insert(at, value);
            }
        }
        fn flush(&self) {}
    }

    impl Window for Chip {
        fn read32(&self, o: usize) -> u32 {
            match o {
                C2PMSG_35 if !self.dead => 1 << 31,
                C2PMSG_35 => 0,
                // The secure OS's sign.
                _ => u32::from(self.os),
            }
        }
        fn write32(&self, o: usize, v: u32) {
            if o == C2PMSG_36 {
                *self.address.borrow_mut() = v;
                return;
            }
            self.sent.borrow_mut().push(v);
            let mut m = self.memory.borrow_mut();
            if v == LONG {
                m.insert(0x100, 0xbad);
                m.insert(BYTES - RESULT, SIGNATURE);
                m.insert(BYTES - RESULT + 12, 77);
            } else {
                let at = u64::from(*self.address.borrow()) << 20;
                assert_eq!(m.get(&at), Some(&SIGNATURE));
                assert_eq!(m.get(&(at + 12)), Some(&77));
            }
        }
    }

    fn image(capabilities: u32, reserved_kib: u32) -> Image {
        let mut b = vec![0u8; 0x400];
        b[0] = 0x55;
        b[1] = 0xaa;
        b[0x48] = 0x60;
        b[0x64..0x68].copy_from_slice(b"ATOM");
        // The lists of command and data tables.
        b[0x60 + 0x1e..0x60 + 0x20].copy_from_slice(&0x100u16.to_le_bytes());
        b[0x60 + 0x20..0x60 + 0x22].copy_from_slice(&0x180u16.to_le_bytes());
        b[0x100] = 0x10;
        b[0x180] = 0x40;
        b[0x184 + 8..0x184 + 10].copy_from_slice(&0x200u16.to_le_bytes());
        b[0x200..0x204].copy_from_slice(&[0x70, 0, 3, 4]);
        b[0x210..0x214].copy_from_slice(&capabilities.to_le_bytes());
        b[0x254..0x258].copy_from_slice(&reserved_kib.to_le_bytes());
        Image::parse(b).unwrap()
    }

    fn the_place() -> Place {
        place(&image(TWO_STAGES, 0x5800), &Chip::default(), BYTES).unwrap()
    }

    #[test]
    fn the_video_bios_and_the_database_say_whether_and_where() {
        assert_eq!(
            the_place(),
            Place {
                from_chip: BYTES - 0x8000,
                to_chip: BYTES - (0x5800 << 10) - (1 << 20),
            }
        );
        let c = Chip::default();
        assert_eq!(place(&image(0, 0), &c, BYTES), None);
        // Nothing said to be reserved: 64 KiB, and the rest is rounded up.
        let p = place(&image(TWO_STAGES, 0), &c, BYTES).unwrap();
        assert_eq!(p.to_chip, BYTES - (1 << 20));
        // A database with an entry for the boot decides.
        let base = BYTES - DATABASE;
        c.write(base, 0x0100_0ed5);
        c.write(base + 4, 2);
        c.write(base + 8, 1);
        c.write(base + 16, BOOT_ENTRY);
        c.write(base + 20, 8 << 16 | 0x200);
        assert_eq!(place(&image(TWO_STAGES, 0), &c, BYTES), None);
        c.write(base + 0x200, BOOT_TWO_STAGES);
        assert!(place(&image(TWO_STAGES, 0), &c, BYTES).is_some());
        assert_eq!(place(&image(TWO_STAGES, 0), &c, 1 << 19), None);
    }

    #[test]
    fn the_first_start_trains_long_and_a_reset_short_from_its_result() {
        let c = Chip::default();
        c.write(0x100, 0x1234);
        let mut kept = None;
        let p = the_place();
        assert_eq!(train(&c, &c, p, &mut kept, &|_| {}), Ok(Done::Long));
        // The picture is as it was.
        assert_eq!(VideoMemory::read(&c, 0x100), 0x1234);
        assert_eq!(kept.as_ref().unwrap()[..4], [SIGNATURE, 0, 0, 77]);
        // The reset lost the memory.
        c.memory.borrow_mut().clear();
        assert_eq!(train(&c, &c, p, &mut kept, &|_| {}), Ok(Done::Short));
        assert_eq!(*c.sent.borrow(), [LONG, SHORT]);
    }

    #[test]
    fn a_result_that_is_none_is_not_given_back() {
        let c = Chip::default();
        let mut kept = Some(vec![0; RESULT_WORDS]);
        let done = train(&c, &c, the_place(), &mut kept, &|_| {});
        assert_eq!(done, Ok(Done::Long));
        assert_eq!(kept.unwrap()[0], SIGNATURE);
    }

    #[test]
    fn a_running_secure_os_is_left_alone_and_a_dead_bootloader_given_up() {
        let c = Chip {
            os: true,
            ..Chip::default()
        };
        assert!(os_runs(&c));
        let mut kept = None;
        let done = train(&c, &c, the_place(), &mut kept, &|_| {});
        assert_eq!(done, Ok(Done::NotNeeded));
        assert!(c.sent.borrow().is_empty() && kept.is_none());
        let c = Chip {
            dead: true,
            ..Chip::default()
        };
        assert_eq!(
            train(&c, &c, the_place(), &mut kept, &|_| {}),
            Err(Error::Unfinished { long: true })
        );
        assert!(kept.is_none());
    }
}
