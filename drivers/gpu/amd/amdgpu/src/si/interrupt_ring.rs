// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The ring the GPU writes its interrupts to (`si_ih.c`): entries of 16
//! bytes, the write pointer copied to memory. RDNA2's
//! ([`crate::rdna2::ih`]) has entries of 32 bytes and other registers.

use crate::regs::Window;

/// Dword indices.
mod reg {
    pub(super) const RING_CNTL: u32 = 0xf80;
    pub(super) const RING_BASE: u32 = 0xf81;
    pub(super) const RING_READ: u32 = 0xf82;
    pub(super) const RING_WRITE: u32 = 0xf83;
    pub(super) const WRITE_BACK_HIGH: u32 = 0xf84;
    pub(super) const WRITE_BACK_LOW: u32 = 0xf85;
    pub(super) const CNTL: u32 = 0xf86;
    pub(super) const BUS_CNTL: u32 = 0x151a;
    pub(super) const BUS_CNTL2: u32 = 0x151b;
}

/// `IH_RB_CNTL`'s bits.
const RING_ENABLE: u32 = 1 << 0;
const WRITE_BACK: u32 = 1 << 8;
const OVERFLOW_ENABLE: u32 = 1 << 16;
const OVERFLOW_CLEAR: u32 = 1 << 31;
/// `IH_CNTL`'s bits.
const ENABLE: u32 = 1 << 0;
const REARM: u32 = 1 << 4;

/// The size of an entry in bytes.
pub const ENTRY_BYTES: u32 = 16;

/// Who raised an interrupt: an entry's source number.
pub mod source {
    /// Translation faults: two numbers for the same thing.
    pub const FAULT: [u8; 2] = [146, 147];
    /// A command ring's fence was written; the entry's ring says whose.
    pub const END_OF_PIPE: u8 = 181;
    /// A command stream touched a register, or ran an instruction, that it
    /// may not.
    pub const PRIVILEGED_REGISTER: u8 = 184;
    pub const PRIVILEGED_INSTRUCTION: u8 = 185;
    /// The two DMA engines' trap packets.
    pub const DMA: [u8; 2] = [224, 244];
}

/// The ring's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ring {
    /// The memory controller's address, of 256 bytes' alignment.
    pub address: u64,
    /// Its size in bytes, a power of two.
    pub bytes: u32,
    /// The memory controller's address of the write pointer's copy.
    pub write_back: u64,
    /// The bus address of a page of system memory that nothing else uses.
    pub dummy: u64,
}

impl Ring {
    /// Whether the hardware takes it.
    #[must_use]
    pub fn valid(&self) -> bool {
        self.bytes.is_power_of_two()
            && (256..=1 << 18).contains(&self.bytes)
            && self.address.is_multiple_of(256)
            && self.address >> 40 == 0
            && self.write_back.is_multiple_of(4)
            && self.write_back >> 40 == 0
            && self.dummy.is_multiple_of(4096)
            && self.dummy >> 40 == 0
    }
}

/// Interrupts off, the ring forgotten.
pub fn disable(registers: &dyn Window) {
    let read = |r: u32| registers.read32(r as usize * 4);
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);
    let ring = read(reg::RING_CNTL) & !RING_ENABLE;
    let control = read(reg::CNTL) & !ENABLE;
    write(reg::RING_CNTL, ring);
    write(reg::CNTL, control);
    write(reg::RING_READ, 0);
    write(reg::RING_WRITE, 0);
}

/// Sets the ring up and turns interrupts on, message-signalled ones. The
/// ring's memory is zeroed and the PCI function may master the bus by now.
/// Returns whether it did: not for a ring the hardware does not take.
#[must_use]
pub fn enable(registers: &dyn Window, ring: &Ring) -> bool {
    if !ring.valid() {
        return false;
    }
    let read = |r: u32| registers.read32(r as usize * 4);
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);
    #[allow(clippy::cast_possible_truncation, reason = "40-bit addresses, checked")]
    let low = |v: u64| v as u32;

    disable(registers);
    write(reg::BUS_CNTL2, low(ring.dummy >> 8));
    // The dummy read as the bus asks for it, and requests snooped.
    write(reg::BUS_CNTL, read(reg::BUS_CNTL) & !(1 << 3 | 1));
    write(reg::RING_BASE, low(ring.address >> 8));
    write(reg::WRITE_BACK_LOW, low(ring.write_back));
    write(reg::WRITE_BACK_HIGH, low(ring.write_back >> 32));
    let size = (ring.bytes / 4).ilog2() << 1;
    write(
        reg::RING_CNTL,
        OVERFLOW_ENABLE | OVERFLOW_CLEAR | size | WRITE_BACK,
    );
    write(reg::RING_READ, 0);
    write(reg::RING_WRITE, 0);
    write(reg::CNTL, 0x10 << 15 | 0x10 << 20 | REARM);

    let control = read(reg::CNTL) | ENABLE;
    let cntl = read(reg::RING_CNTL) | RING_ENABLE;
    write(reg::CNTL, control);
    write(reg::RING_CNTL, cntl);
    true
}

/// Tells the GPU how far the ring was read, which lets it raise the next
/// interrupt.
pub fn set_read(registers: &dyn Window, read: u32) {
    registers.write32(reg::RING_READ as usize * 4, read);
}

/// Lets the next overflow be told, after one was.
pub fn clear_overflow(registers: &dyn Window) {
    let at = reg::RING_CNTL as usize * 4;
    let control = registers.read32(at);
    registers.write32(at, control | OVERFLOW_CLEAR);
    registers.write32(at, control & !OVERFLOW_CLEAR);
}

/// An interrupt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// See [`source`].
    pub source: u8,
    pub ring: u8,
    pub context: u8,
    pub data: u32,
}

impl Entry {
    /// From the ring's four words.
    #[must_use]
    pub fn decode(words: [u32; 4]) -> Self {
        let [ring, context, ..] = words[2].to_le_bytes();
        Self {
            source: words[0].to_le_bytes()[0],
            ring,
            context,
            data: words[1] & 0xfff_ffff,
        }
    }
}

/// What [`drain`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drained {
    /// How far the ring is read, for [`set_read`].
    pub read: u32,
    /// Interrupts were lost: [`clear_overflow`], and look at everything.
    pub overflowed: bool,
}

/// Handles the entries from `read` up to the write pointer's copy, `write`.
/// `word` reads the ring's word at a byte offset. At most a ring's worth of
/// entries is handled, whatever the write pointer says.
pub fn drain(
    bytes: u32,
    read: u32,
    write: u32,
    word: &dyn Fn(u32) -> u32,
    handle: &mut dyn FnMut(Entry),
) -> Drained {
    let mask = bytes - 1;
    let overflowed = write & 1 != 0;
    let end = write & mask & !(ENTRY_BYTES - 1);
    // After an overflow the oldest entry is the one after the write pointer.
    let mut read = if overflowed {
        (end + ENTRY_BYTES) & mask
    } else {
        read & mask & !(ENTRY_BYTES - 1)
    };
    while read != end {
        handle(Entry::decode([0, 4, 8, 12].map(|n| word(read + n))));
        read = (read + ENTRY_BYTES) & mask;
    }
    Drained { read, overflowed }
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;

    #[test]
    fn a_ring_the_hardware_does_not_take_is_refused() {
        struct Untouched;
        impl Window for Untouched {
            fn read32(&self, offset: usize) -> u32 {
                panic!("read {offset:#x}");
            }
            fn write32(&self, offset: usize, _: u32) {
                panic!("write {offset:#x}");
            }
        }
        let good = Ring {
            address: 0xff_0060_9000,
            bytes: 64 << 10,
            write_back: 0xff_0040_1000,
            dummy: 0x400_0000,
        };
        assert!(good.valid());
        for bad in [
            Ring {
                bytes: 3000,
                ..good
            },
            Ring { bytes: 0, ..good },
            Ring {
                address: 1 << 40,
                ..good
            },
            Ring {
                address: 0x80,
                ..good
            },
            Ring {
                write_back: 2,
                ..good
            },
            Ring {
                dummy: 0x100,
                ..good
            },
        ] {
            assert!(!enable(&Untouched, &bad));
        }
    }

    /// Drains a ring of 256 bytes whose entry `n` has source `n`.
    fn sources(read: u32, write: u32) -> (Vec<u8>, Drained) {
        let mut seen = Vec::new();
        let drained = drain(
            256,
            read,
            write,
            &|at| match at % 16 {
                0 => (at / 16) | 0xabcd_ef00,
                4 => 0xf000_0007,
                8 => 0x0302,
                _ => 0,
            },
            &mut |e| {
                assert_eq!((e.ring, e.context, e.data), (2, 3, 7));
                seen.push(e.source);
            },
        );
        (seen, drained)
    }

    #[test]
    fn the_ring_is_read_to_the_write_pointer_and_round_its_end() {
        assert_eq!(sources(0, 0).0, []);
        let (seen, drained) = sources(0xe0, 0x20);
        assert_eq!(seen, [14, 15, 0, 1]);
        assert_eq!(
            drained,
            Drained {
                read: 0x20,
                overflowed: false
            }
        );
    }

    #[test]
    fn an_overflow_reads_everything_from_the_oldest() {
        let (seen, drained) = sources(0x40, 0x41);
        assert_eq!(seen, [5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 3]);
        assert!(drained.overflowed);
        assert_eq!(drained.read, 0x40);
    }

    #[test]
    fn a_wild_write_pointer_stays_in_the_ring() {
        let (seen, drained) = sources(0, 0xffff_fffe);
        assert_eq!(seen.len(), 15);
        assert_eq!(drained.read, 0xf0);
    }
}
