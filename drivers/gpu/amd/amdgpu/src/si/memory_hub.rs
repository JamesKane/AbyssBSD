// SPDX-License-Identifier: MIT
// Copyright 2014 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The memory controller's address space and its translation
//! (`gmc_v6_0.c`): where video memory is, the table that maps system memory
//! for the driver (the GART, context 0), and the page tables of processes
//! (contexts 1 to 15, [`super::page_table`]).
//!
//! The reference programs the address space ([`program`]), loads the memory
//! engine ([`super::memory_engine`]) and then turns translation on
//! ([`enable`]).

use core::ops::RangeInclusive;

use super::CONFIG_MEMSIZE;
use super::page_table::{BLOCK_BITS, SPACE_PAGES};
use crate::regs::Window;

/// Dword indices.
mod reg {
    pub(super) const VGA_RENDER_CONTROL: u32 = 0xc0;
    pub(super) const VGA_HDP_CONTROL: u32 = 0xca;
    pub(super) const SRBM_STATUS: u32 = 0x394;
    pub(super) const L2_CNTL: u32 = 0x500;
    pub(super) const L2_CNTL2: u32 = 0x501;
    pub(super) const L2_CNTL3: u32 = 0x502;
    pub(super) const CONTEXT0_CNTL: u32 = 0x504;
    pub(super) const CONTEXT1_CNTL: u32 = 0x505;
    pub(super) const CONTEXT0_CNTL2: u32 = 0x50c;
    pub(super) const CONTEXT1_CNTL2: u32 = 0x50d;
    pub(super) const CONTEXT8_BASE: u32 = 0x50e;
    pub(super) const FAULT_STATUS: u32 = 0x537;
    pub(super) const FAULT_ADDR: u32 = 0x53f;
    pub(super) const CONTEXT0_FAULT_DEFAULT: u32 = 0x546;
    pub(super) const CONTEXT1_FAULT_DEFAULT: u32 = 0x547;
    pub(super) const CONTEXT0_BASE: u32 = 0x54f;
    pub(super) const CONTEXT0_START: u32 = 0x557;
    pub(super) const CONTEXT1_START: u32 = 0x558;
    pub(super) const CONTEXT0_END: u32 = 0x55f;
    pub(super) const CONTEXT1_END: u32 = 0x560;
    /// Three the reference clears without naming them.
    pub(super) const UNNAMED: [u32; 3] = [0x575, 0x576, 0x577];
    pub(super) const FB_LOCATION: u32 = 0x809;
    pub(super) const AGP_TOP: u32 = 0x80a;
    pub(super) const AGP_BOT: u32 = 0x80b;
    pub(super) const AGP_BASE: u32 = 0x80c;
    pub(super) const APERTURE_LOW: u32 = 0x80d;
    pub(super) const APERTURE_HIGH: u32 = 0x80e;
    pub(super) const APERTURE_DEFAULT: u32 = 0x80f;
    pub(super) const L1_TLB_CNTL: u32 = 0x819;
    /// The host data path's surfaces: 32 of them, 6 apart, 5 registers each.
    pub(super) const HDP_SURFACES: u32 = 0xb05;
    pub(super) const HDP_DEBUG0: u32 = 0xbcc;
    pub(super) const HDP_MEM_FLUSH: u32 = 0x1520;
    pub(super) const HDP_REG_FLUSH: u32 = 0x1528;
}

/// `VM_INVALIDATE_REQUEST`, a bit for each context: a ring writes it too.
pub const INVALIDATE_REQUEST: u32 = 0x51e;

/// The registers behind [`flush_host_writes`] and [`invalidate_host_reads`],
/// which a ring writes too.
pub const HOST_WRITES: u32 = reg::HDP_MEM_FLUSH;
pub const HOST_READS: u32 = reg::HDP_DEBUG0;

/// What the address space's registers count in.
const PAGE_SHIFT: u32 = 12;
/// `SRBM_STATUS`: the memory controllers or the translation cache are busy.
const MEMORY_BUSY: u32 = 0x1f00;
/// The memory controller's addresses are 40 bits.
const ADDRESS_BITS: u32 = 40;
/// The driver's table maps this much.
pub const GART_BYTES: u64 = 1 << 30;
/// How long the reference waits for the memory controller, in microseconds.
const TIMEOUT_US: u32 = 100_000;

/// The low word of what a page number is written as.
#[allow(clippy::cast_possible_truncation, reason = "40-bit addresses")]
const fn page(address: u64) -> u32 {
    (address >> PAGE_SHIFT) as u32
}

/// Where things are in the memory controller's address space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Map {
    /// Video memory: its first address and its size.
    pub vram: u64,
    pub vram_bytes: u64,
    /// The driver's window on system memory ([`GART_BYTES`] of it).
    pub gart: u64,
}

impl Map {
    /// The map from what the video BIOS set up. Reads two registers.
    ///
    /// `None` if they do not make sense: no memory, or no room beside it.
    #[must_use]
    pub fn read(registers: &dyn Window) -> Option<Self> {
        let location = registers.read32(reg::FB_LOCATION as usize * 4);
        let mib = registers.read32(CONFIG_MEMSIZE);
        if location == u32::MAX || mib == u32::MAX || mib == 0 {
            return None;
        }
        Self::new(u64::from(location & 0xffff) << 24, u64::from(mib) << 20)
    }

    /// The reference's placement (`amdgpu_gmc_gart_location`): the window
    /// goes at the start of the last 4 GiB if there is more room after video
    /// memory than before it, or if it does not fit before; else at 0.
    #[must_use]
    pub fn new(vram: u64, vram_bytes: u64) -> Option<Self> {
        const FOUR_GIB: u64 = 1 << 32;
        let top = 1u64 << ADDRESS_BITS;
        let end = vram.checked_add(vram_bytes)?;
        if vram_bytes == 0 || end > top {
            return None;
        }
        let before = vram;
        let after = top - end.next_multiple_of(FOUR_GIB);
        if before.max(after) < GART_BYTES {
            return None;
        }
        let gart = if (before >= GART_BYTES && before < after) || after < GART_BYTES {
            0
        } else {
            (top - GART_BYTES) & !(FOUR_GIB - 1)
        };
        Some(Self {
            vram,
            vram_bytes,
            gart,
        })
    }

    /// The memory controller's address of video memory's byte `offset`.
    #[must_use]
    pub fn vram_address(&self, offset: u64) -> Option<u64> {
        (offset < self.vram_bytes).then(|| self.vram + offset)
    }
}

/// What translation needs memory for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub map: Map,
    /// The driver's table, an entry of 8 bytes for each page of the window:
    /// the memory controller's address of it, in video memory.
    pub table: u64,
    /// A page of video memory (the memory controller's address) that
    /// accesses outside every window reach.
    pub scratch: u64,
    /// A page of system memory (its bus address) that faulting accesses
    /// reach.
    pub dummy: u64,
}

/// Why nothing was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupError {
    /// The table or the scratch page is outside video memory, or an address
    /// is not that of a page.
    Address,
}

impl Setup {
    /// The driver's table's size.
    pub const TABLE_BYTES: u64 = (GART_BYTES >> PAGE_SHIFT) * 8;

    /// Checks the addresses.
    ///
    /// # Errors
    ///
    /// [`SetupError::Address`].
    pub fn check(&self) -> Result<(), SetupError> {
        let Map {
            vram, vram_bytes, ..
        } = self.map;
        let inside = |address: u64, bytes: u64| {
            address >= vram
                && address
                    .checked_add(bytes)
                    .is_some_and(|end| end <= vram + vram_bytes)
        };
        let whole = |address: u64| address.is_multiple_of(1 << PAGE_SHIFT);
        if inside(self.table, Self::TABLE_BYTES)
            && inside(self.scratch, 1 << PAGE_SHIFT)
            && [self.table, self.scratch, self.dummy]
                .into_iter()
                .all(whole)
            && self.dummy >> ADDRESS_BITS == 0
        {
            Ok(())
        } else {
            Err(SetupError::Address)
        }
    }
}

fn wait_idle(registers: &dyn Window, delay_us: &dyn Fn(u64)) -> bool {
    for _ in 0..TIMEOUT_US {
        if registers.read32(reg::SRBM_STATUS as usize * 4) & MEMORY_BUSY == 0 {
            return true;
        }
        delay_us(1);
    }
    false
}

/// Programs the address space (`gmc_v6_0_mc_program`): the host data path's
/// surfaces off, VGA's access to memory off, and the windows. Returns
/// whether the memory controller was idle before and after; like the
/// reference, it goes on if it was not.
///
/// # Errors
///
/// [`SetupError`]: nothing was written.
pub fn program(
    registers: &dyn Window,
    delay_us: &dyn Fn(u64),
    setup: &Setup,
) -> Result<bool, SetupError> {
    setup.check()?;
    let read = |r: u32| registers.read32(r as usize * 4);
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);

    for surface in 0..32 {
        for r in 0..5 {
            write(reg::HDP_SURFACES + surface * 6 + r, 0);
        }
    }
    write(reg::HDP_REG_FLUSH, 0);
    let before = wait_idle(registers, delay_us);
    // VGA's window on memory off, then its rendering.
    write(reg::VGA_HDP_CONTROL, read(reg::VGA_HDP_CONTROL) | 1 << 4);
    write(
        reg::VGA_RENDER_CONTROL,
        read(reg::VGA_RENDER_CONTROL) & 0x3_0000,
    );
    let Map {
        vram, vram_bytes, ..
    } = setup.map;
    write(reg::APERTURE_LOW, page(vram));
    write(reg::APERTURE_HIGH, page(vram + vram_bytes - 1));
    write(reg::APERTURE_DEFAULT, page(setup.scratch));
    // No untranslated window on system memory: its end is before its start.
    write(reg::AGP_BASE, 0);
    write(reg::AGP_TOP, 0);
    write(reg::AGP_BOT, 0x3ff_ffff);
    let after = wait_idle(registers, delay_us);
    Ok(before && after)
}

/// The bits of a context's control that send a faulting access of each of
/// the six kinds to the dummy page.
const FAULTS_TO_DUMMY: u32 = 0x9_2490;
/// Those that raise an interrupt for it.
const FAULT_INTERRUPTS: u32 = 0x4_9248;

/// The run size the second level cache's part for large pages is set for, as
/// the reference's: 2 MiB. Setting it to the page tables' own changed no rate
/// on a D700.
const LARGE_PAGES: u32 = 9;

/// Turns translation on (`gmc_v6_0_gart_enable`): the driver's table for
/// context 0, and the others on the same table until each is given its own.
///
/// The driver's table must hold what it maps, or zeroes, by now.
///
/// # Errors
///
/// [`SetupError`]: nothing was written.
pub fn enable(registers: &dyn Window, setup: &Setup) -> Result<(), SetupError> {
    setup.check()?;
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);

    // The first level cache on, fragments used, everything outside the
    // system aperture translated.
    write(reg::L1_TLB_CNTL, 0xa << 7 | 1 << 6 | 3 << 3 | 1 << 1 | 1);
    write(
        reg::L2_CNTL,
        1 << 19 | 7 << 15 | 1 << 10 | 1 << 9 | 1 << 1 | 1,
    );
    write(reg::L2_CNTL2, 1 << 1 | 1);
    write(reg::L2_CNTL3, 1 << 20 | LARGE_PAGES << 15 | LARGE_PAGES);

    // Context 0: one flat table.
    let Map { gart, .. } = setup.map;
    write(reg::CONTEXT0_START, page(gart));
    write(reg::CONTEXT0_END, page(gart + GART_BYTES - 1));
    write(reg::CONTEXT0_BASE, page(setup.table));
    write(reg::CONTEXT0_FAULT_DEFAULT, page(setup.dummy));
    write(reg::CONTEXT0_CNTL2, 0);
    write(reg::CONTEXT0_CNTL, 1 << 4 | 1);
    for r in reg::UNNAMED {
        write(r, 0);
    }

    // The others: a directory and its tables.
    write(reg::CONTEXT1_START, 0);
    write(reg::CONTEXT1_END, SPACE_PAGES - 1);
    for context in PROCESS_CONTEXTS {
        write(base_register(context), page(setup.table));
    }
    write(reg::CONTEXT1_FAULT_DEFAULT, page(setup.dummy));
    write(reg::CONTEXT1_CNTL2, 4);
    let control = (BLOCK_BITS - 9) << 24 | 1 << 1 | 1;
    write(reg::CONTEXT1_CNTL, control);
    let held = registers.read32(reg::CONTEXT1_CNTL as usize * 4);
    write(reg::CONTEXT1_CNTL, held | FAULTS_TO_DUMMY);
    invalidate(registers, 0);
    Ok(())
}

/// Turns translation off (`gmc_v6_0_gart_disable`).
pub fn disable(registers: &dyn Window) {
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);
    write(reg::CONTEXT0_CNTL, 0);
    write(reg::CONTEXT1_CNTL, 0);
    write(reg::L1_TLB_CNTL, 3 << 3);
    write(reg::L2_CNTL, 1 << 19 | 7 << 15 | 1 << 10 | 1 << 9);
    write(reg::L2_CNTL2, 0);
    write(reg::L2_CNTL3, 1 << 20);
}

/// The contexts there are for processes.
pub const PROCESS_CONTEXTS: RangeInclusive<u32> = 1..=15;

/// The register that holds the page number of context `context`'s table.
///
/// # Panics
///
/// If there is no such context.
#[must_use]
pub const fn base_register(context: u32) -> u32 {
    assert!(context < 16);
    if context < 8 {
        reg::CONTEXT0_BASE + context
    } else {
        reg::CONTEXT8_BASE + context - 8
    }
}

/// Empties the translation caches of what `context` had in them. The
/// reference does not wait for it from the processor.
pub fn invalidate(registers: &dyn Window, context: u32) {
    registers.write32(INVALIDATE_REQUEST as usize * 4, 1 << (context & 15));
}

/// Makes what the processor wrote through the video memory window visible to
/// the engines (`si_flush_hdp`).
pub fn flush_host_writes(registers: &dyn Window) {
    registers.write32(reg::HDP_MEM_FLUSH as usize * 4, 1);
    registers.read32(reg::HDP_MEM_FLUSH as usize * 4);
}

/// Drops what the host data path had read ahead, so that the processor reads
/// what the engines wrote (`si_invalidate_hdp`).
pub fn invalidate_host_reads(registers: &dyn Window) {
    registers.write32(reg::HDP_DEBUG0 as usize * 4, 1);
    registers.read32(reg::HDP_DEBUG0 as usize * 4);
}

/// Has faults raise interrupts, or not.
pub fn fault_interrupts(registers: &dyn Window, on: bool) {
    for r in [reg::CONTEXT0_CNTL, reg::CONTEXT1_CNTL] {
        let held = registers.read32(r as usize * 4) & !FAULT_INTERRUPTS;
        let bits = if on { FAULT_INTERRUPTS } else { 0 };
        registers.write32(r as usize * 4, held | bits);
    }
}

/// An access that had no translation, or not that kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    /// The page's number in the context's address space.
    pub page: u32,
    pub context: u8,
    pub write: bool,
    /// Which of the protections it hit.
    pub protections: u8,
    /// The number of the unit that made the access.
    pub client: u8,
}

/// Takes the fault the interrupt was for, and lets the next be recorded.
/// `None` if there is none.
pub fn take_fault(registers: &dyn Window) -> Option<Fault> {
    let page = registers.read32(reg::FAULT_ADDR as usize * 4);
    let status = registers.read32(reg::FAULT_STATUS as usize * 4);
    let control = registers.read32(reg::CONTEXT1_CNTL2 as usize * 4);
    registers.write32(reg::CONTEXT1_CNTL2 as usize * 4, control | 1);
    if page == 0 && status == 0 {
        return None;
    }
    let bits = |shift: u32, mask: u32| ((status >> shift) & mask).to_le_bytes()[0];
    Some(Fault {
        page,
        context: bits(25, 0xf),
        write: bits(24, 1) != 0,
        protections: bits(0, 0xff),
        client: bits(12, 0xff),
    })
}

#[cfg(test)]
mod tests {
    use core::cell::RefCell;
    use std::collections::BTreeMap;

    use super::*;

    struct Held(RefCell<BTreeMap<u32, u32>>);

    impl Held {
        fn new(values: &[(u32, u32)]) -> Self {
            Self(RefCell::new(values.iter().copied().collect()))
        }
        fn at(&self, register: u32) -> u32 {
            self.0.borrow().get(&register).copied().unwrap_or(0)
        }
    }

    impl Window for Held {
        fn read32(&self, offset: usize) -> u32 {
            self.at(u32::try_from(offset / 4).unwrap())
        }
        fn write32(&self, offset: usize, value: u32) {
            let register = u32::try_from(offset / 4).unwrap();
            self.0.borrow_mut().insert(register, value);
        }
    }

    const D700: Map = Map {
        vram: 0xf4_0000_0000,
        vram_bytes: 6 << 30,
        gart: 0xff_0000_0000,
    };

    #[test]
    fn the_map_is_the_one_the_reference_logged() {
        let read = |location, mib| {
            Map::read(&Held::new(&[
                (reg::FB_LOCATION, location),
                (u32::try_from(CONFIG_MEMSIZE / 4).unwrap(), mib),
            ]))
        };
        // The register's high half is the end, in the same units.
        assert_eq!(read(0xf57f_f400, 6144), Some(D700));
        assert_eq!(read(u32::MAX, 6144), None);
        assert_eq!(read(0xf57f_f400, u32::MAX), None);
        assert_eq!(read(0xf57f_f400, 0), None);
        // Beyond the 40 bits.
        assert_eq!(read(0xffff, 6144), None);
    }

    #[test]
    fn the_window_goes_where_there_is_room() {
        // More room after: before it if it fits there.
        assert_eq!(Map::new(1 << 32, 1 << 30).unwrap().gart, 0);
        assert_eq!(Map::new(0, 6 << 30).unwrap().gart, 0xff_0000_0000);
        // Room on neither side.
        assert_eq!(Map::new(0, 1 << 40), None);
        assert_eq!(D700.vram_address(0x1000), Some(0xf4_0000_1000));
        assert_eq!(D700.vram_address(6 << 30), None);
    }

    #[test]
    fn a_setup_outside_video_memory_writes_nothing() {
        let good = Setup {
            map: D700,
            table: D700.vram,
            scratch: D700.vram + Setup::TABLE_BYTES,
            dummy: 0x400_0000,
        };
        assert_eq!(good.check(), Ok(()));
        let end = D700.vram + D700.vram_bytes;
        for bad in [
            Setup { table: 0, ..good },
            Setup {
                table: end - 0x1000,
                ..good
            },
            Setup {
                scratch: end,
                ..good
            },
            Setup {
                dummy: 0x400_0010,
                ..good
            },
            Setup {
                dummy: 1 << 40,
                ..good
            },
        ] {
            let w = Held::new(&[]);
            assert_eq!(program(&w, &|_| {}, &bad), Err(SetupError::Address));
            assert_eq!(enable(&w, &bad), Err(SetupError::Address));
            assert!(w.0.borrow().is_empty());
        }
    }

    #[test]
    fn a_busy_controller_is_reported_and_programmed() {
        let w = Held::new(&[(reg::SRBM_STATUS, 0x100)]);
        let setup = Setup {
            map: D700,
            table: D700.vram,
            scratch: D700.vram + Setup::TABLE_BYTES,
            dummy: 0,
        };
        assert_eq!(program(&w, &|_| {}, &setup), Ok(false));
        assert_eq!(w.at(reg::APERTURE_LOW), 0xf40_0000);
    }

    #[test]
    fn the_contexts_tables_are_in_two_runs_of_registers() {
        assert_eq!(base_register(1), 0x550);
        assert_eq!(base_register(7), 0x556);
        assert_eq!(base_register(8), 0x50e);
        assert_eq!(base_register(15), 0x515);
    }

    #[test]
    fn a_fault_is_decoded_once_and_the_next_let_in() {
        // Context 3, a write, client 0x12, protection 4.
        let status = 3 << 25 | 1 << 24 | 0x12 << 12 | 4;
        let w = Held::new(&[
            (reg::FAULT_ADDR, 0x1234),
            (reg::FAULT_STATUS, status),
            (reg::CONTEXT1_CNTL2, 4),
        ]);
        assert_eq!(
            take_fault(&w),
            Some(Fault {
                page: 0x1234,
                context: 3,
                write: true,
                protections: 4,
                client: 0x12,
            })
        );
        assert_eq!(w.at(reg::CONTEXT1_CNTL2), 5);
        assert_eq!(take_fault(&Held::new(&[])), None);
    }

    #[test]
    fn the_fault_interrupts_leave_the_other_bits() {
        let w = Held::new(&[(reg::CONTEXT0_CNTL, 0x11), (reg::CONTEXT1_CNTL, 0x109_2493)]);
        fault_interrupts(&w, true);
        assert_eq!(w.at(reg::CONTEXT0_CNTL), 0x4_9259);
        assert_eq!(w.at(reg::CONTEXT1_CNTL), 0x10d_b6db);
        fault_interrupts(&w, false);
        assert_eq!(w.at(reg::CONTEXT0_CNTL), 0x11);
        assert_eq!(w.at(reg::CONTEXT1_CNTL), 0x109_2493);
    }
}
