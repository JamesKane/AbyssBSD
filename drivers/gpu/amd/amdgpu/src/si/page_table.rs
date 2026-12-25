// SPDX-License-Identifier: MIT
// Copyright 2008 Advanced Micro Devices, Inc.
// Copyright 2008 Red Hat Inc.
// Copyright 2009 Jerome Glisse.
// Copyright (c) 2026 The AbyssBSD Project
//! A process's GPU address space (`amdgpu_vm.c` as `gmc_v6_0.c` sets it up):
//! one directory and its page tables, 4 KiB pages, 256 GiB. RDNA2's
//! ([`crate::rdna2::vm`]) has four levels and other bits.
//!
//! **Two kinds of address.** A directory's entry, and the register with the
//! directory's place, hold the memory controller's address of a table. A
//! page's entry holds a page of video memory by its offset from the start of
//! video memory, or a page of system memory by its bus address.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec;

/// A page's size.
pub const PAGE: u64 = 4096;
/// A page table maps `1 << BLOCK_BITS` pages: 4 MiB.
pub const BLOCK_BITS: u32 = 10;
/// The address space's pages: 256 GiB of them.
pub const SPACE_PAGES: u32 = 1 << 26;
/// The largest run of pages mapped as one: 8 MiB, as a power of two of pages.
///
/// The reference stops at 2 MiB. The first level cache holds some 32 runs of
/// any size, so that reads spread over more than 64 MiB missed it: over
/// 256 MiB they made 1.69 G/s on a D700, and make 2.16 with these. Programs
/// take their pools of small buffers in this size too, which is why it is no
/// larger.
pub const FRAGMENT: u32 = 11;
/// The bytes of the directory, and of a page table.
pub const DIRECTORY_BYTES: u64 = (SPACE_PAGES as u64 >> BLOCK_BITS) * 8;
pub const TABLE_BYTES: u64 = 8 << BLOCK_BITS;

const TABLE_PAGES: u32 = 1 << BLOCK_BITS;
/// The bits an address has in an entry.
const ADDRESS: u64 = 0xff_ffff_f000;

const VALID: u64 = 1 << 0;
const SYSTEM: u64 = 1 << 1;
const SNOOPED: u64 = 1 << 2;
const READABLE: u64 = 1 << 5;
const WRITEABLE: u64 = 1 << 6;
const FRAGMENT_SHIFT: u32 = 7;

/// Where a page is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    /// Video memory, by the offset from its start.
    Video(u64),
    /// System memory, by bus address. The processor's caches are snooped.
    System(u64),
    /// The same, which the processor does not keep in its caches.
    Uncached(u64),
}

impl Memory {
    const fn start(self) -> u64 {
        match self {
            Self::Video(start) | Self::System(start) | Self::Uncached(start) => start,
        }
    }

    /// The memory `bytes` on from it.
    const fn after(self, bytes: u64) -> Self {
        match self {
            Self::Video(start) => Self::Video(start + bytes),
            Self::System(start) => Self::System(start + bytes),
            Self::Uncached(start) => Self::Uncached(start + bytes),
        }
    }
}

/// What may be done with a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub read: bool,
    pub write: bool,
}

impl Access {
    pub const READ_WRITE: Self = Self {
        read: true,
        write: true,
    };
}

/// The entry of a page. The hardware has no bit for running shaders from it.
#[must_use]
pub fn page_entry(memory: Memory, access: Access, fragment: u32) -> u64 {
    let place = match memory {
        Memory::Video(offset) => offset & ADDRESS,
        Memory::System(address) => (address & ADDRESS) | SYSTEM | SNOOPED,
        Memory::Uncached(address) => (address & ADDRESS) | SYSTEM,
    };
    let mut entry = place | VALID | u64::from(fragment & 0x1f) << FRAGMENT_SHIFT;
    if access.read {
        entry |= READABLE;
    }
    if access.write {
        entry |= WRITEABLE;
    }
    entry
}

/// The directory's entry for the page table at `address` (the memory
/// controller's), in video memory.
#[must_use]
pub fn directory_entry(address: u64) -> u64 {
    (address & ADDRESS) | VALID
}

/// Why a range was not mapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not whole pages, nothing, or beyond the address space.
    Range,
    /// There is a page mapped in it.
    Busy,
    /// No memory for a page table.
    NoMemory,
}

/// Where the tables are kept, in video memory.
pub trait Tables {
    /// A table of `bytes`, all zeroes: its address (the memory controller's).
    fn allocate(&mut self, bytes: u64) -> Option<u64>;
    /// Writes the entry at `index` of the table at `table`.
    fn write(&mut self, table: u64, index: u32, entry: u64);
    /// Gives a table back.
    fn free(&mut self, table: u64, bytes: u64);
}

/// A page table, and the processor's copy of what is in it: reading video
/// memory back is slow.
#[derive(Debug)]
struct Table {
    address: u64,
    entries: Box<[u64]>,
}

/// An address space.
#[derive(Debug)]
pub struct Space<T: Tables> {
    tables: T,
    directory: u64,
    /// By the number of their entry in the directory.
    blocks: BTreeMap<u32, Table>,
}

/// The pages from `address`, or why not.
fn pages(address: u64, bytes: u64) -> Result<core::ops::Range<u32>, Error> {
    let end = address.checked_add(bytes).ok_or(Error::Range)?;
    if bytes == 0 || !address.is_multiple_of(PAGE) || !bytes.is_multiple_of(PAGE) {
        return Err(Error::Range);
    }
    let first = u32::try_from(address / PAGE).map_err(|_| Error::Range)?;
    let last = u32::try_from(end / PAGE).map_err(|_| Error::Range)?;
    if last > SPACE_PAGES {
        return Err(Error::Range);
    }
    Ok(first..last)
}

const fn split(page: u32) -> (u32, usize) {
    (page >> BLOCK_BITS, (page & (TABLE_PAGES - 1)) as usize)
}

/// The fragment of a page: the largest run it is in, aligned both in the
/// address space and in memory, that lies in the range whole.
fn fragment(page: u32, range: &core::ops::Range<u32>, contiguous: u32, memory_page: u64) -> u32 {
    let mut found = 0;
    for bits in 1..=FRAGMENT {
        let size = 1u32 << bits;
        let first = page & !(size - 1);
        // As far from the run's start in memory as in the address space.
        let into = u64::from(page - first);
        if first < range.start
            || first + size > range.end
            || size > contiguous
            || memory_page % u64::from(size) != into
        {
            break;
        }
        found = bits;
    }
    found
}

impl<T: Tables> Space<T> {
    /// An empty address space.
    ///
    /// # Errors
    ///
    /// [`Error::NoMemory`].
    pub fn new(mut tables: T) -> Result<Self, Error> {
        let directory = tables.allocate(DIRECTORY_BYTES).ok_or(Error::NoMemory)?;
        Ok(Self {
            tables,
            directory,
            blocks: BTreeMap::new(),
        })
    }

    /// The directory's address, for [`super::memory_hub::base_register`].
    #[must_use]
    pub fn directory(&self) -> u64 {
        self.directory
    }

    /// Where the tables are kept.
    pub fn tables(&mut self) -> &mut T {
        &mut self.tables
    }

    /// The entry of the page at `address`, 0 for none.
    #[must_use]
    pub fn entry(&self, address: u64) -> u64 {
        let Ok(range) = pages(address & !(PAGE - 1), PAGE) else {
            return 0;
        };
        self.at(range.start)
    }

    fn at(&self, page: u32) -> u64 {
        let (block, index) = split(page);
        self.blocks.get(&block).map_or(0, |t| t.entries[index])
    }

    /// Maps `bytes` from `address` to one run of memory from `memory`. The
    /// caller makes the writes visible and empties the translation caches.
    ///
    /// # Errors
    ///
    /// [`Error`]; what was there is as it was.
    pub fn map(
        &mut self,
        address: u64,
        bytes: u64,
        memory: Memory,
        access: Access,
    ) -> Result<(), Error> {
        self.map_pages(address, bytes, access, |n| {
            memory.after(u64::from(n) * PAGE)
        })
        .map(|_| ())
    }

    /// The same for pages anywhere in memory: `page` says where the `n`th
    /// is. The answer is how many are in runs of more than one, which the
    /// caches can hold as one.
    ///
    /// # Errors
    ///
    /// [`Error`]; what was there is as it was.
    pub fn map_pages(
        &mut self,
        address: u64,
        bytes: u64,
        access: Access,
        page: impl Fn(u32) -> Memory,
    ) -> Result<u64, Error> {
        let range = pages(address, bytes)?;
        let count = range.end - range.start;
        for n in 0..count {
            let start = page(n).start();
            if !start.is_multiple_of(PAGE) || start.checked_add(PAGE).is_none_or(|e| e > 1 << 40) {
                return Err(Error::Range);
            }
        }
        if range.clone().any(|page| self.at(page) != 0) {
            return Err(Error::Busy);
        }
        for block in split(range.start).0..=split(range.end - 1).0 {
            if !self.blocks.contains_key(&block) {
                let address = self.tables.allocate(TABLE_BYTES).ok_or(Error::NoMemory)?;
                self.tables
                    .write(self.directory, block, directory_entry(address));
                let entries = vec![0; TABLE_PAGES as usize].into();
                self.blocks.insert(block, Table { address, entries });
            }
        }
        let mut in_runs = 0;
        let mut first = 0;
        while first < count {
            // As far as the pages follow each other in memory.
            let start = page(first);
            let end = (first + 1..count)
                .find(|n| page(*n) != start.after(u64::from(n - first) * PAGE))
                .unwrap_or(count);
            let run = range.start + first..range.start + end;
            for (n, place) in (first..end).zip(run.clone()) {
                let memory = page(n);
                let bits = fragment(place, &run, end - first, memory.start() / PAGE);
                in_runs += u64::from(bits != 0);
                self.set(place, page_entry(memory, access, bits));
            }
            first = end;
        }
        Ok(in_runs)
    }

    /// Unmaps `bytes` from `address`; pages that are not mapped are passed
    /// over. A table that has nothing left stays, for the next mapping. A
    /// run of pages cut by this is mapped as smaller runs, so that what is
    /// left of it is not held in the caches as if it were whole.
    ///
    /// # Errors
    ///
    /// [`Error::Range`].
    pub fn unmap(&mut self, address: u64, bytes: u64) -> Result<(), Error> {
        let range = pages(address, bytes)?;
        // What this can cut is the two runs that the range's ends are in.
        let run_of = |page: u32| {
            let size = 1u32 << (self.at(page) >> FRAGMENT_SHIFT & 0x1f);
            let first = page & !(size - 1);
            first..first + size
        };
        let first = run_of(range.start).start;
        let last = run_of(range.end - 1).end.max(range.end);
        for page in (first..range.start).chain(range.end..last) {
            let entry = self.at(page);
            let bits = u32::try_from(entry >> FRAGMENT_SHIFT & 0x1f).unwrap_or(0);
            let run = page & !((1 << bits) - 1);
            if entry == 0 || run >= range.end || run + (1 << bits) <= range.start {
                continue;
            }
            // The largest part of the run that this page is in and the range
            // is not.
            let left = (0..bits)
                .rev()
                .find(|b| {
                    let part = page & !((1 << b) - 1);
                    part >= range.end || part + (1 << b) <= range.start
                })
                .unwrap_or(0);
            let cleared = entry & !(0x1f << FRAGMENT_SHIFT);
            self.set(page, cleared | u64::from(left) << FRAGMENT_SHIFT);
        }
        for page in range {
            if self.at(page) != 0 {
                self.set(page, 0);
            }
        }
        Ok(())
    }

    /// Writes all the tables again from the processor's copies, after a reset
    /// of the GPU: video memory may hold anything. Until it is done no job may
    /// use them; the caller then does as for [`Space::map`].
    pub fn rewrite(&mut self) {
        for table in self.blocks.values() {
            for (index, entry) in (0..).zip(&table.entries) {
                self.tables.write(table.address, index, *entry);
            }
        }
        for block in 0..SPACE_PAGES >> BLOCK_BITS {
            let table = self.blocks.get(&block);
            let entry = table.map_or(0, |t| directory_entry(t.address));
            self.tables.write(self.directory, block, entry);
        }
    }

    /// Compares up to `most` entries of the page tables, some of each, with
    /// what `read` finds in memory by table and index: how many were looked
    /// at, and how many of them differ.
    pub fn compare(&self, most: usize, read: impl Fn(u64, u32) -> u64) -> (usize, usize) {
        let each = (most / self.blocks.len().max(1)).clamp(1, TABLE_PAGES as usize);
        self.blocks
            .values()
            .flat_map(|t| {
                (0..)
                    .zip(&t.entries)
                    .take(each)
                    .map(|(i, e)| (t.address, i, *e))
            })
            .take(most)
            .fold((0, 0), |(seen, wrong), (table, index, entry)| {
                (seen + 1, wrong + usize::from(read(table, index) != entry))
            })
    }

    fn set(&mut self, page: u32, entry: u64) {
        let (block, index) = split(page);
        if let Some(table) = self.blocks.get_mut(&block) {
            table.entries[index] = entry;
            self.tables
                .write(table.address, page & (TABLE_PAGES - 1), entry);
        }
    }
}

impl<T: Tables> Drop for Space<T> {
    fn drop(&mut self) {
        for table in self.blocks.values() {
            self.tables.free(table.address, TABLE_BYTES);
        }
        self.tables.free(self.directory, DIRECTORY_BYTES);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::vec::Vec;

    use super::*;

    const VRAM: u64 = 0xf4_0000_0000;

    /// Video memory: what is written, and what is allocated.
    #[derive(Default)]
    struct Memory_ {
        words: BTreeMap<u64, u64>,
        live: BTreeMap<u64, u64>,
        next: u64,
        /// Allocations left before there is no memory.
        left: usize,
    }

    #[derive(Clone)]
    struct Model(Rc<RefCell<Memory_>>);

    impl Model {
        fn new(left: usize) -> Self {
            Self(Rc::new(RefCell::new(Memory_ {
                left,
                ..Memory_::default()
            })))
        }

        /// Walks the tables as the hardware does: the entry of `address`.
        fn walk(&self, directory: u64, address: u64) -> u64 {
            let m = self.0.borrow();
            let word = |a: u64| m.words.get(&a).copied().unwrap_or(0);
            let entry = word(directory + (address >> 22) * 8);
            if entry & 1 == 0 {
                return 0;
            }
            assert!(m.live.contains_key(&(entry & ADDRESS)));
            word((entry & ADDRESS) + (address >> 12 & 0x3ff) * 8)
        }
    }

    impl Tables for Model {
        fn allocate(&mut self, bytes: u64) -> Option<u64> {
            let mut m = self.0.borrow_mut();
            m.left = m.left.checked_sub(1)?;
            let address = VRAM + m.next;
            m.next += bytes.next_multiple_of(PAGE);
            m.live.insert(address, bytes);
            Some(address)
        }
        fn write(&mut self, table: u64, index: u32, entry: u64) {
            let mut m = self.0.borrow_mut();
            assert!(u64::from(index) * 8 < m.live[&table]);
            m.words.insert(table + u64::from(index) * 8, entry);
        }
        fn free(&mut self, table: u64, bytes: u64) {
            assert_eq!(self.0.borrow_mut().live.remove(&table), Some(bytes));
        }
    }

    fn space() -> (Space<Model>, Model) {
        let model = Model::new(usize::MAX);
        (Space::new(model.clone()).unwrap(), model)
    }

    fn fragment_of(entry: u64) -> u64 {
        entry >> 7 & 0x1f
    }

    #[test]
    fn tables_that_were_lost_are_written_again_as_they_were() {
        let (mut space, model) = space();
        let map = |space: &mut Space<Model>, at, bytes, to| {
            space.map(at, bytes, to, Access::READ_WRITE).unwrap();
        };
        map(&mut space, 0x10_0000, 0x20_0000, Memory::Video(0x4000_0000));
        map(&mut space, 0x20_0000_0000, 3 * PAGE, Memory::System(0x7000));
        space.unmap(0x10_0000, PAGE).unwrap();
        let read = |table: u64, index: u32| {
            let at = table + u64::from(index) * 8;
            model.0.borrow().words.get(&at).copied().unwrap_or(0)
        };
        let before = model.0.borrow().words.clone();
        assert_eq!(space.compare(usize::MAX, read), (2048, 0));
        // Every word of both is something else, the unused ones too.
        let tables = model.0.borrow().live.clone();
        for (table, bytes) in tables {
            for at in (table..table + bytes).step_by(8) {
                model.0.borrow_mut().words.insert(at, 0xdead_beef);
            }
        }
        assert_eq!(space.compare(usize::MAX, read), (2048, 2048));
        assert_eq!(space.compare(10, read), (10, 10));
        space.rewrite();
        assert_eq!(space.compare(usize::MAX, read), (2048, 0));
        for (at, word) in &model.0.borrow().words {
            assert_eq!(before.get(at).copied().unwrap_or(0), *word, "{at:x}");
        }
        assert_eq!(model.walk(space.directory(), 0x10_0000), 0);
        let there = model.walk(space.directory(), 0x20_0000_2000);
        assert_eq!(there & ADDRESS, 0x9000);
    }

    #[test]
    fn scattered_pages_are_mapped_where_they_are_in_the_runs_they_make() {
        let mut space = Space::new(Model::new(9)).unwrap();
        // Two pages that follow each other, one elsewhere, then one that
        // follows by number but is of another kind.
        let places = [
            Memory::System(0x20_0000),
            Memory::System(0x20_1000),
            Memory::System(0x9_9000),
            Memory::Uncached(0x9_a000),
        ];
        let map = |space: &mut Space<Model>, at| {
            space.map_pages(at, 4 * PAGE, Access::READ_WRITE, |n| places[n as usize])
        };
        assert_eq!(map(&mut space, 0x10_0000), Ok(2));
        for (n, (place, run)) in places.into_iter().zip([1, 1, 0, 0]).enumerate() {
            assert_eq!(
                space.entry(0x10_0000 + n as u64 * PAGE),
                page_entry(place, Access::READ_WRITE, run)
            );
        }
        // One page in the way: nothing of the rest is mapped.
        assert_eq!(map(&mut space, 0x10_3000), Err(Error::Busy));
        assert_eq!(space.entry(0x10_4000), 0);
        // One page the GPU cannot reach.
        let far = |n: u32| Memory::System(if n == 1 { 1 << 40 } else { 0 });
        assert_eq!(
            space.map_pages(0x30_0000, 2 * PAGE, Access::READ_WRITE, far),
            Err(Error::Range)
        );
        assert_eq!(space.entry(0x30_0000), 0);
        let uncached = page_entry(Memory::Uncached(0x5000), Access::READ_WRITE, 0);
        assert_eq!(uncached, 0x5000 | 1 << 6 | 1 << 5 | 1 << 1 | 1);
    }

    #[test]
    fn the_entries_bits_are_the_references() {
        let rw = Access::READ_WRITE;
        assert_eq!(page_entry(Memory::Video(0x5000), rw, 0), 0x5061);
        assert_eq!(
            page_entry(Memory::System(0x1_2345_6000), rw, 0),
            0x1_2345_6067
        );
        let ro = Access {
            read: true,
            write: false,
        };
        assert_eq!(page_entry(Memory::Video(0), ro, 9), 0x4a1);
        assert_eq!(directory_entry(VRAM + 0x2000), VRAM + 0x2001);
        assert_eq!(DIRECTORY_BYTES, 512 << 10);
        assert_eq!(TABLE_BYTES, 8 << 10);
    }

    #[test]
    fn the_hardwares_walk_finds_what_was_mapped() {
        let (mut s, m) = space();
        // Across two page tables, the last page of one and the first of the
        // next.
        let at = (5 << 22) - PAGE;
        s.map(at, 2 * PAGE, Memory::Video(0x7000), Access::READ_WRITE)
            .unwrap();
        assert_eq!(m.walk(s.directory(), at), 0x7061);
        assert_eq!(m.walk(s.directory(), at + PAGE), 0x8061);
        assert_eq!(m.walk(s.directory(), at + 2 * PAGE), 0);
        assert_eq!(m.walk(s.directory(), at - PAGE), 0);
        assert_eq!(s.entry(at + 12), 0x7061);
        // The very end of the space.
        let end = u64::from(SPACE_PAGES) * PAGE;
        s.map(end - PAGE, PAGE, Memory::System(0x9000), Access::READ_WRITE)
            .unwrap();
        assert_eq!(m.walk(s.directory(), end - PAGE), 0x9067);
    }

    #[test]
    fn a_run_is_marked_where_it_is_aligned_in_both() {
        let (mut s, _) = space();
        let two = 2 << 20;
        s.map(two, two, Memory::Video(two * 7), Access::READ_WRITE)
            .unwrap();
        assert_eq!(fragment_of(s.entry(two)), 9);
        assert_eq!(fragment_of(s.entry(2 * two - PAGE)), 9);
        // Not aligned in memory: 16 KiB off, so runs of 16 KiB.
        s.map(
            4 * two,
            two,
            Memory::Video(two * 20 + 4 * PAGE),
            Access::READ_WRITE,
        )
        .unwrap();
        assert_eq!(fragment_of(s.entry(4 * two)), 2);
        // A range that starts in the middle of a run.
        s.map(
            8 * two + PAGE,
            7 * PAGE,
            Memory::Video(two * 30 + PAGE),
            Access::READ_WRITE,
        )
        .unwrap();
        let runs: Vec<u64> = (1..8)
            .map(|n| fragment_of(s.entry(8 * two + n * PAGE)))
            .collect();
        assert_eq!(runs, [0, 1, 1, 2, 2, 2, 2]);
    }

    /// Every page marked as in a run is in one: all its pages mapped, to
    /// memory that follows on.
    fn runs_are_whole(s: &Space<Model>, pages: core::ops::Range<u64>) {
        for page in pages {
            let entry = s.entry(page * PAGE);
            if entry == 0 {
                continue;
            }
            let size = 1 << fragment_of(entry);
            let first = page & !(size - 1);
            for other in first..first + size {
                let theirs = s.entry(other * PAGE);
                assert_ne!(theirs, 0, "page {page:#x}: {other:#x} is not mapped");
                assert_eq!(
                    (theirs & ADDRESS).wrapping_sub(entry & ADDRESS),
                    (other * PAGE).wrapping_sub(page * PAGE)
                );
            }
        }
    }

    #[test]
    fn unmapping_part_of_a_run_leaves_no_run_that_reaches_into_it() {
        let two = 2 << 20;
        for (from, count) in [
            (0, 1),
            (511, 1),
            (100, 7),
            (256, 256),
            (3, 1000),
            (512, 512),
        ] {
            let (mut s, m) = space();
            s.map(two, 2 * two, Memory::Video(two * 7), Access::READ_WRITE)
                .unwrap();
            s.unmap(two + from * PAGE, count * PAGE).unwrap();
            runs_are_whole(&s, 0..2048);
            for page in 0..1024 {
                let at = two + page * PAGE;
                let mapped = !(from..from + count).contains(&page);
                assert_eq!(s.entry(at) != 0, mapped);
                assert_eq!(m.walk(s.directory(), at), s.entry(at));
            }
        }
    }

    /// The largest run is in two page tables, and is cut across both.
    #[test]
    fn the_largest_run_reaches_over_two_page_tables() {
        let run = PAGE << FRAGMENT;
        let pages = 1u64 << FRAGMENT;
        for (from, count) in [(0, 1), (1023, 2), (pages - 1, 1), (700, 900), (0, pages)] {
            let (mut s, m) = space();
            s.map(run, 2 * run, Memory::Video(run * 5), Access::READ_WRITE)
                .unwrap();
            for at in [run, 2 * run - PAGE, 2 * run, 3 * run - PAGE] {
                assert_eq!(fragment_of(s.entry(at)), u64::from(FRAGMENT));
            }
            s.unmap(run + from * PAGE, count * PAGE).unwrap();
            runs_are_whole(&s, 0..4 * pages);
            // The run beside it is whole still.
            assert_eq!(fragment_of(s.entry(2 * run)), u64::from(FRAGMENT));
            for page in 0..2 * pages {
                let at = run + page * PAGE;
                assert_eq!(s.entry(at) != 0, !(from..from + count).contains(&page));
                assert_eq!(m.walk(s.directory(), at), s.entry(at));
            }
        }
    }

    #[test]
    fn a_refused_mapping_changes_nothing() {
        let (mut s, _) = space();
        let rw = Access::READ_WRITE;
        s.map(0x3000, PAGE, Memory::Video(0), rw).unwrap();
        let taken = s.map(0x1000, 4 * PAGE, Memory::Video(0x10_0000), rw);
        assert_eq!(taken, Err(Error::Busy));
        assert_eq!(s.entry(0x1000), 0);
        let end = u64::from(SPACE_PAGES) * PAGE;
        for (address, bytes, memory) in [
            (0x10, PAGE, 0),
            (0, 0, 0),
            (0, 100, 0),
            (0, PAGE, 0x10),
            (end, PAGE, 0),
            (u64::MAX - PAGE + 1, PAGE, 0),
            (0, PAGE, 1 << 40),
        ] {
            assert_eq!(
                s.map(address, bytes, Memory::Video(memory), rw),
                Err(Error::Range)
            );
        }
    }

    #[test]
    fn the_tables_go_back_and_running_out_is_an_error() {
        let (mut s, m) = space();
        s.map(0, 64 << 20, Memory::System(0), Access::READ_WRITE)
            .unwrap();
        assert_eq!(m.0.borrow().live.len(), 17);
        drop(s);
        assert!(m.0.borrow().live.is_empty());

        assert!(matches!(Space::new(Model::new(0)), Err(Error::NoMemory)));
        let mut s = Space::new(Model::new(2)).unwrap();
        let rw = Access::READ_WRITE;
        assert_eq!(
            s.map(0, 8 << 20, Memory::Video(0), rw),
            Err(Error::NoMemory)
        );
        // No page of it is mapped, and the table that was made is used.
        assert_eq!(s.entry(0), 0);
        s.map(0, PAGE, Memory::Video(0), rw).unwrap();
    }
}
