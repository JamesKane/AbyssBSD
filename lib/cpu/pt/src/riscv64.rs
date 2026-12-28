// SPDX-License-Identifier: BSD-2-Clause
//! RISC-V page tables, Sv39 and Sv48 (the Privileged Architecture's
//! "Supervisor-Level ISA": Sv39, Sv48, Svpbmt).
//!
//! The two modes have the same entries and leaves; Sv48 has one level more.
//! Which one a machine runs in is found at boot (`satp` takes the mode or
//! does not), so [`Riscv64`] asks [`set_levels`]'s answer; [`Sv39`] and
//! [`Sv48`] are fixed.
//!
//! One root maps both halves. Memory types are the platform's (its physical
//! memory attributes) unless the CPU has Svpbmt and the firmware turned it on
//! ([`set_page_memory_types`]); the entry's software bits keep the type asked
//! for in either case.

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::{Attrs, Cache, Format, Level, PageSize, PhysAddr, VirtAddr};

const VALID: u64 = 1 << 0;
const READ: u64 = 1 << 1;
const WRITE: u64 = 1 << 2;
const EXEC: u64 = 1 << 3;
const USER: u64 = 1 << 4;
const GLOBAL: u64 = 1 << 5;
const ACCESSED: u64 = 1 << 6;
const DIRTY: u64 = 1 << 7;
/// The two bits left to software hold the [`Cache`] type.
const SOFT_COMBINING: u64 = 1 << 8;
const SOFT_DEVICE: u64 = 1 << 9;
/// `PBMT`: NC (non-cacheable, idempotent, weakly ordered).
const PBMT_NC: u64 = 1 << 61;
/// `PBMT`: IO (non-cacheable, non-idempotent, strongly ordered).
const PBMT_IO: u64 = 1 << 62;
/// The physical page number, bits 10 to 53.
const PPN: u64 = ((1 << 44) - 1) << 10;

/// The levels of the tables in use (3 or 4).
static LEVELS: AtomicU8 = AtomicU8::new(4);
/// Whether entries carry the memory type (Svpbmt).
static MEMORY_TYPES: AtomicBool = AtomicBool::new(false);

/// Sets how many levels [`Riscv64`]'s tables have: 3 (Sv39) or 4 (Sv48).
/// Before the first table is made, and never after.
pub fn set_levels(levels: u8) {
    assert!(matches!(levels, 3 | 4), "Sv39 or Sv48");
    LEVELS.store(levels, Ordering::Relaxed);
}

/// The levels [`Riscv64`]'s tables have.
#[inline]
#[must_use]
pub fn levels() -> u8 {
    LEVELS.load(Ordering::Relaxed)
}

/// Has the entries made from now on carry the memory type. Only where every
/// CPU has Svpbmt and the firmware lets the kernel use it: elsewhere the bits
/// are reserved, and an access through such an entry faults.
pub fn set_page_memory_types(on: bool) {
    MEMORY_TYPES.store(on, Ordering::Relaxed);
}

/// Whether entries carry the memory type.
#[must_use]
pub fn page_memory_types() -> bool {
    MEMORY_TYPES.load(Ordering::Relaxed)
}

/// How many levels a format's tables have.
pub trait Mode {
    /// 3 or 4.
    fn levels() -> u8;
}

/// The mode the machine runs in ([`set_levels`]).
#[derive(Debug)]
pub enum Current {}
/// Three levels, 39-bit addresses.
#[derive(Debug)]
pub enum Three {}
/// Four levels, 48-bit addresses.
#[derive(Debug)]
pub enum Four {}

impl Mode for Current {
    #[inline]
    fn levels() -> u8 {
        levels()
    }
}
impl Mode for Three {
    #[inline]
    fn levels() -> u8 {
        3
    }
}
impl Mode for Four {
    #[inline]
    fn levels() -> u8 {
        4
    }
}

/// The RISC-V entry format, in the paging mode `M`.
#[derive(Debug)]
pub struct Paged<M: Mode>(core::marker::PhantomData<M>);

/// The format of the machine's paging mode.
pub type Riscv64 = Paged<Current>;
/// Sv39.
pub type Sv39 = Paged<Three>;
/// Sv48.
pub type Sv48 = Paged<Four>;

impl<M: Mode> Format for Paged<M> {
    /// A CPU may use either translation until the flush; it never faults for
    /// having seen both.
    const BREAK_BEFORE_MAKE: bool = false;

    #[inline]
    fn root() -> Level {
        Level(M::levels())
    }

    fn table(next: PhysAddr) -> u64 {
        ((next.get() >> 2) & PPN) | VALID
    }

    fn leaf(pa: PhysAddr, _size: PageSize, a: Attrs) -> u64 {
        // A CPU may fault where these two are clear instead of setting them,
        // so they are set from the start.
        let mut e = ((pa.get() >> 2) & PPN) | VALID | READ | ACCESSED;
        if a.write {
            e |= WRITE | DIRTY;
        }
        if a.exec {
            e |= EXEC;
        }
        if a.user {
            e |= USER;
        }
        if a.global {
            e |= GLOBAL;
        }
        let (soft, hard) = match a.cache {
            Cache::WriteBack => (0, 0),
            Cache::WriteCombining => (SOFT_COMBINING, PBMT_NC),
            Cache::Device => (SOFT_DEVICE, PBMT_IO),
        };
        e |= soft;
        if page_memory_types() {
            e |= hard;
        }
        e
    }

    fn is_valid(entry: u64) -> bool {
        entry & VALID != 0
    }

    fn is_table(entry: u64, _level: Level) -> bool {
        entry & (READ | WRITE | EXEC) == 0
    }

    fn address(entry: u64, _level: Level) -> PhysAddr {
        // A large leaf's low bits are zero, or it would fault.
        PhysAddr::new((entry & PPN) << 2)
    }

    fn attrs(entry: u64, _level: Level) -> Attrs {
        Attrs {
            write: entry & WRITE != 0,
            exec: entry & EXEC != 0,
            user: entry & USER != 0,
            global: entry & GLOBAL != 0,
            cache: match entry & (SOFT_COMBINING | SOFT_DEVICE) {
                0 => Cache::WriteBack,
                SOFT_COMBINING => Cache::WriteCombining,
                _ => Cache::Device,
            },
        }
    }

    fn is_canonical(va: VirtAddr) -> bool {
        let sign = 11 + 9 * u32::from(M::levels());
        let top = va.get() >> sign;
        top == 0 || top == u64::MAX >> sign
    }

    fn referenced(entry: u64) -> bool {
        entry & ACCESSED != 0
    }

    fn with_referenced(entry: u64, on: bool) -> u64 {
        if on {
            entry | ACCESSED
        } else {
            entry & !ACCESSED
        }
    }

    // They may (Svadu), or fault (Svade).
    const MARKS: bool = false;

    fn written(entry: u64) -> bool {
        entry & WRITE == 0 || entry & DIRTY != 0
    }

    fn with_written(entry: u64, on: bool) -> u64 {
        match on {
            _ if entry & WRITE == 0 => entry,
            true => entry | DIRTY,
            false => entry & !DIRTY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let last = |bits: u32| VirtAddr::new((1 << (bits - 1)) - 4096);
        let first = |bits: u32| VirtAddr::new(u64::MAX << (bits - 1));
        assert!(Sv39::is_canonical(last(39)) && Sv39::is_canonical(first(39)));
        assert!(!Sv39::is_canonical(last(39) + 4096));
        assert!(!Sv39::is_canonical(VirtAddr::new(first(39).get() - 4096)));
        assert!(Sv48::is_canonical(last(48)) && Sv48::is_canonical(first(48)));
        assert!(!Sv48::is_canonical(last(48) + 4096));
        assert_eq!((Sv39::root(), Sv48::root()), (Level(3), Level(4)));
    }

    /// Entries as the manual's figures have them.
    #[test]
    fn entries() {
        let pa = PhysAddr::new(0x8020_3000);
        assert_eq!(Sv48::table(pa), (0x80203 << 10) | 1);
        let e = Sv48::leaf(pa, PageSize::Size4K, Attrs::KERNEL_RX);
        // V, R, X, G, A.
        assert_eq!(e, (0x80203 << 10) | 0b0110_1011);
        let e = Sv48::leaf(pa, PageSize::Size4K, Attrs::KERNEL_RW);
        // V, R, W, G, A, D.
        assert_eq!(e, (0x80203 << 10) | 0b1110_0111);
        assert!(!Sv48::is_table(e, Level(1)));
        assert!(Sv48::is_table(Sv48::table(pa), Level(4)));
        assert_eq!(Sv48::address(e, Level(1)), pa);
    }
}
