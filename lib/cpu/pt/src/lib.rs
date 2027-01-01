// SPDX-License-Identifier: BSD-2-Clause
//! Page tables with 4 KiB granules: four levels for x86_64 and aarch64, three
//! or four for riscv64, and the aarch64 format as an SMMUv3 walks it for
//! devices ([`smmu`]).
//!
//! The walk is the same on every architecture (9 index bits per level,
//! 4 KiB / 2 MiB / 1 GiB leaves); only the entry encodings and the number of
//! levels differ, and those live behind [`Format`]. [`PageTable`] builds and queries a table through
//! a [`Memory`] implementation that owns the frames, so the same code serves
//! the loader (frames from UEFI, identity mapped), the kernel (frames from
//! the physical allocator, reached through the DMAP), and host tests
//! (frames in a `Vec`).
//!
//! This crate only builds tables. Loading them into the MMU, and TLB
//! maintenance, belong to the architecture code.

#![no_std]
#![forbid(unsafe_code)]

pub mod aarch64;
pub mod indirect;
pub mod riscv64;
pub mod smmu;
pub mod x86_64;

use core::marker::PhantomData;

pub use addr::{PhysAddr, VirtAddr};

/// Entries per table.
pub const ENTRIES: usize = 512;

/// Entries of the last level that one TLB entry may stand for together, where the format has such
/// runs ([`Format::RUNS`]): 64 KiB.
pub const RUN: usize = 16;

/// One page-table frame.
pub type Frame = [u64; ENTRIES];

/// Leaf sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PageSize {
    /// 4 KiB, a level-1 leaf (x86 PTE, Arm level 3 page).
    Size4K,
    /// 64 KiB, a run of [`RUN`] level-1 leaves marked as one (Arm's contiguous
    /// bit). Only user memory has them, of leaves alike in all but their
    /// frames, which follow each other from one aligned to 64 KiB.
    Size64K,
    /// 2 MiB, a level-2 leaf (x86 PDE with PS, Arm level 2 block).
    Size2M,
    /// 1 GiB, a level-3 leaf (x86 PDPTE with PS, Arm level 1 block).
    Size1G,
}

impl PageSize {
    /// Size in bytes.
    #[must_use]
    pub const fn bytes(self) -> u64 {
        match self {
            Self::Size4K => 1 << 12,
            Self::Size64K => 1 << 16,
            Self::Size2M => 1 << 21,
            Self::Size1G => 1 << 30,
        }
    }

    /// The table level a leaf of this size lives in (1 = last level).
    #[must_use]
    pub const fn level(self) -> Level {
        match self {
            Self::Size4K | Self::Size64K => Level(1),
            Self::Size2M => Level(2),
            Self::Size1G => Level(3),
        }
    }

    const fn at_level(level: Level) -> Option<Self> {
        match level.0 {
            1 => Some(Self::Size4K),
            2 => Some(Self::Size2M),
            3 => Some(Self::Size1G),
            _ => None,
        }
    }
}

/// A table level, counted from the leaves: 1 is the last level, 4 the root
/// (3 in Sv39).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Level(u8);

impl Level {
    /// The root level of four-level tables. A format's own is
    /// [`Format::root`].
    pub const ROOT: Self = Self(4);

    /// The level number.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }

    /// The bytes one entry at this level covers.
    #[must_use]
    pub const fn span(self) -> u64 {
        1 << (12 + 9 * (self.0 as u32 - 1))
    }

    /// The table index `va` selects at this level.
    #[must_use]
    pub const fn index(self, va: VirtAddr) -> usize {
        let shift = 12 + 9 * (self.0 as u32 - 1);
        ((va.get() >> shift) & 0x1ff) as usize
    }
}

/// Memory type of a mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cache {
    /// Normal memory, write-back cacheable.
    WriteBack,
    /// Normal memory, uncached but write-combining (framebuffers).
    WriteCombining,
    /// Device registers: uncached, no speculation, no combining.
    Device,
}

/// Access rights and memory type of a mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attrs {
    /// Writable.
    pub write: bool,
    /// Executable (at the privilege level that owns it).
    pub exec: bool,
    /// Accessible from user mode.
    pub user: bool,
    /// Shared by every address space (not tagged with an ASID/PCID).
    pub global: bool,
    /// Memory type.
    pub cache: Cache,
}

impl Attrs {
    /// Kernel code.
    pub const KERNEL_RX: Self = Self::kernel(false, true, Cache::WriteBack);
    /// Kernel read-only data.
    pub const KERNEL_RO: Self = Self::kernel(false, false, Cache::WriteBack);
    /// Kernel data.
    pub const KERNEL_RW: Self = Self::kernel(true, false, Cache::WriteBack);
    /// Device registers.
    pub const DEVICE: Self = Self::kernel(true, false, Cache::Device);
    /// A framebuffer.
    pub const FRAMEBUFFER: Self = Self::kernel(true, false, Cache::WriteCombining);
    /// The loader's temporary identity map. The only W+X mapping, gone once
    /// the kernel installs its own tables.
    pub const IDENTITY: Self = Self {
        write: true,
        exec: true,
        user: false,
        global: false,
        cache: Cache::WriteBack,
    };

    const fn kernel(write: bool, exec: bool, cache: Cache) -> Self {
        Self {
            write,
            exec,
            user: false,
            global: true,
            cache,
        }
    }
}

/// An architecture's page-table entry encoding.
pub trait Format {
    /// Whether a valid entry may only become one of another block size
    /// through an invalid entry, with its translations flushed between
    /// (Arm's break-before-make).
    const BREAK_BEFORE_MAKE: bool;
    /// Whether [`RUN`] leaves of the last level can be marked as one
    /// ([`PageSize::Size64K`]): the CPU may then keep one translation for
    /// all, so that they differ in nothing, and none changes on its own.
    const RUNS: bool = false;
    /// Whether a valid leaf of the last level is in such a run.
    fn in_run(_entry: u64) -> bool {
        false
    }
    /// The leaf marked as in a run, or not.
    fn with_run(entry: u64, _on: bool) -> u64 {
        entry
    }
    /// The level the root table is at: how many levels there are.
    fn root() -> Level;
    /// A pointer to a next-level table.
    fn table(next: PhysAddr) -> u64;
    /// A leaf mapping `pa` with `attrs`.
    fn leaf(pa: PhysAddr, size: PageSize, attrs: Attrs) -> u64;
    /// Whether the entry is valid at all.
    fn is_valid(entry: u64) -> bool;
    /// Whether a valid entry at `level` (above 1) points to a table rather
    /// than being a leaf.
    fn is_table(entry: u64, level: Level) -> bool;
    /// The address a valid entry points to (table or leaf base).
    fn address(entry: u64, level: Level) -> PhysAddr;
    /// Decodes a valid leaf's attributes.
    fn attrs(entry: u64, level: Level) -> Attrs;
    /// Whether `va` is a well-formed address for this architecture.
    fn is_canonical(va: VirtAddr) -> bool;
    /// Whether the hardware, or a fault the kernel took, marked the leaf
    /// as used since it was last cleared (x86's accessed bit, Arm's access
    /// flag). A new leaf is made referenced.
    fn referenced(entry: u64) -> bool;
    /// The leaf with its referenced bit set to `on`.
    fn with_referenced(entry: u64, on: bool) -> u64;
    /// Whether the CPUs set the two marks of a leaf, referenced and
    /// written, themselves. Where they may not, an access that finds one
    /// clear faults, and the kernel sets it ([`PageTable::mark_written`]).
    const MARKS: bool;
    /// Whether a writable leaf was written through since it was made or
    /// marked otherwise (x86's and RISC-V's dirty bit; Arm's leaves that
    /// were not are read-only to the CPU). A new leaf is made written.
    /// Without meaning for a leaf that is not writable.
    fn written(entry: u64) -> bool;
    /// The leaf with its written mark set to `on`, if it is writable.
    fn with_written(entry: u64, on: bool) -> u64;
    /// `leaf` with the marks of `old`, which it replaces.
    fn marked_as(leaf: u64, old: u64) -> u64 {
        let leaf = Self::with_referenced(leaf, Self::referenced(old));
        Self::with_written(leaf, Self::written(old))
    }
}

/// Frames that page tables live in.
pub trait Memory {
    /// Allocates a zeroed frame, or `None` when out of memory.
    fn alloc_frame(&mut self) -> Option<PhysAddr>;
    /// The frame at `pa`, which an earlier [`Memory::alloc_frame`] returned.
    fn frame(&mut self, pa: PhysAddr) -> &mut Frame;
    /// Returns a table frame [`PageTable::free_tables`] took out of use.
    fn free_frame(&mut self, pa: PhysAddr);
    /// The leaf that maps `va` was just made invalid on the way to being
    /// replaced ([`Format::BREAK_BEFORE_MAKE`]): no CPU's TLB holds a
    /// translation of it once this returns.
    fn invalidate_broken(&mut self, va: VirtAddr);
    /// [`Self::invalidate_broken`] for every page of `[va, va + len)`,
    /// which were just made invalid together, or whose table was: no CPU
    /// keeps the way to that either.
    fn invalidate_broken_range(&mut self, va: VirtAddr, len: u64) {
        for off in (0..len).step_by(4096) {
            self.invalidate_broken(va + off);
        }
    }
    /// A 2 MiB leaf was replaced by a table of small ones (for counting).
    fn demoted(&mut self) {}
    /// A run of small leaves was taken apart (for counting).
    fn run_demoted(&mut self) {}
}

/// Why a mapping failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    /// Addresses or length are not 4 KiB aligned.
    Misaligned,
    /// The virtual range is not canonical or wraps.
    BadAddress(VirtAddr),
    /// Part of the range is already mapped.
    AlreadyMapped(VirtAddr),
    /// No frame for an intermediate table.
    OutOfMemory,
}

/// Why an unmapping failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnmapError {
    /// Address or length are not 4 KiB aligned.
    Misaligned,
    /// Part of the range is not mapped.
    NotMapped(VirtAddr),
    /// Part of the range is mapped by a 2 MiB or 1 GiB leaf, or a run.
    LargePage(VirtAddr),
}

/// Why the cache type of a range could not be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetypeError {
    /// Address or length are not 4 KiB aligned.
    Misaligned,
    /// Part of the range is not mapped.
    NotMapped(VirtAddr),
    /// A leaf covers the range and more: [`PageTable::next_split`] first.
    LargePage(VirtAddr),
    /// No frame for a table.
    OutOfMemory,
}

/// A large leaf's replacement: a table that maps the same, filled in and
/// not yet linked ([`PageTable::next_split`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Split {
    /// The table the large leaf is in.
    pub table: PhysAddr,
    /// Its index there.
    pub index: usize,
    /// The entry to put in its place.
    pub entry: u64,
    /// The table it points to, the caller's to free if it is not linked.
    pub made: PhysAddr,
}

/// What [`PageTable::each_leaf`] comes upon.
#[derive(Clone, Copy, Debug)]
enum Visit {
    /// A 4 KiB leaf: its address and entry.
    Small(VirtAddr, u64),
    /// A 2 MiB user leaf, or a run of small ones, at `first`, of which
    /// `[from, to)` is in the range; the entry is the run's first.
    Large {
        first: VirtAddr,
        size: PageSize,
        entry: u64,
        from: u64,
        to: u64,
        whole: bool,
    },
    /// A 2 MiB user leaf at `0`, mapping from `1`, removed whole because
    /// it could not be demoted.
    Aborted(VirtAddr, PhysAddr),
}

/// Why [`PageTable::promote`] left a table of small mappings as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Declined {
    /// There is no table there, or an entry of it maps nothing yet.
    NotFilled,
    /// Its mappings are not of consecutive frames from one aligned to
    /// 2 MiB, all user memory alike.
    Unlike,
}

/// A page-table hierarchy rooted at one top-level frame.
#[derive(Debug)]
pub struct PageTable<F: Format> {
    root: PhysAddr,
    /// A second root whose user half has the same entries, so the same
    /// tables below them ([`Self::mirrored`]).
    mirror: Option<PhysAddr>,
    max_leaf: PageSize,
    /// Tables out of use since their leaves became one large one, kept
    /// for demotions (`pmap_insert_pt_page`): the newest, whose first word
    /// is the next one's address, or 0.
    aside: Option<PhysAddr>,
    _format: PhantomData<F>,
}

/// What a page is being mapped for ([`PageTable::set_for`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Used {
    /// Nothing yet: it is mapped ahead of its use.
    Not,
    /// It is read or executed.
    Read,
    /// It is written.
    Written,
}

/// What the page tables tell of the use of a leaf's memory, all of a large
/// one's together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marks {
    /// See [`Format::referenced`].
    pub referenced: bool,
    /// It is writable, and [`Format::written`].
    pub written: bool,
}

/// A successful lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Translation {
    /// The physical address `va` maps to.
    pub pa: PhysAddr,
    /// Size of the leaf that maps it.
    pub size: PageSize,
    /// The leaf's attributes.
    pub attrs: Attrs,
}

/// The table [`PageTable::set_absent`] last put a leaf in, and the start of
/// what it maps.
#[derive(Debug, Default)]
pub struct Near(Option<(u64, PhysAddr)>);

impl Translation {
    /// Of one that [`PageTable::set_for`] replaced: whether a TLB may still
    /// hold it. Not if it was in a run, which was flushed as it came apart.
    #[must_use]
    pub fn may_linger(&self) -> bool {
        self.size == PageSize::Size4K
    }
}

impl<F: Format> PageTable<F> {
    /// Allocates an empty root. Mappings use leaves up to `max_leaf`.
    pub fn new(mem: &mut impl Memory, max_leaf: PageSize) -> Result<Self, MapError> {
        let root = mem.alloc_frame().ok_or(MapError::OutOfMemory)?;
        Ok(Self {
            root,
            mirror: None,
            max_leaf,
            aside: None,
            _format: PhantomData,
        })
    }

    /// A user space's hierarchy with two roots, both the caller's zeroed
    /// frames: what is mapped is mapped from either. The caller puts
    /// different kernel entries in each (page table isolation), and frees
    /// both.
    #[must_use]
    pub const fn mirrored(root: PhysAddr, mirror: PhysAddr, max_leaf: PageSize) -> Self {
        Self {
            root,
            mirror: Some(mirror),
            max_leaf,
            aside: None,
            _format: PhantomData,
        }
    }

    /// Writes entry `i` of `table`, and of the second root if `table` is
    /// the first.
    fn link_table(&self, mem: &mut impl Memory, table: PhysAddr, i: usize, entry: u64) {
        mem.frame(table)[i] = entry;
        if table == self.root
            && let Some(mirror) = self.mirror
        {
            mem.frame(mirror)[i] = entry;
        }
    }

    /// A handle on an existing hierarchy rooted at `root`, for lookups and
    /// further mappings. The leaf limit is the 4 KiB minimum.
    #[must_use]
    pub const fn from_root(root: PhysAddr) -> Self {
        Self {
            root,
            mirror: None,
            max_leaf: PageSize::Size4K,
            aside: None,
            _format: PhantomData,
        }
    }

    /// The root frame, for loading into the MMU.
    #[must_use]
    pub const fn root(&self) -> PhysAddr {
        self.root
    }

    /// Maps `[va, va + len)` to `[pa, pa + len)`, using the largest leaves
    /// that alignment, `max_leaf` and the tables there allow.
    ///
    /// On error, mappings made before the failure stay in place.
    pub fn map(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        pa: PhysAddr,
        len: u64,
        attrs: Attrs,
    ) -> Result<(), MapError> {
        let small = PageSize::Size4K.bytes();
        if !va.is_aligned(small) || !pa.is_aligned(small) || !len.is_multiple_of(small) {
            return Err(MapError::Misaligned);
        }
        if len == 0 {
            return Ok(());
        }
        let last = va.checked_add(len - 1).ok_or(MapError::BadAddress(va))?;
        if !F::is_canonical(va) || !F::is_canonical(last) || (va.get() ^ last.get()) >> 47 != 0 {
            return Err(MapError::BadAddress(va));
        }
        let mut done = 0;
        while done < len {
            let (v, p) = (va + done, pa + done);
            let mut size = self.leaf_size(v, p, len - done);
            // The table of mappings that were there before may be in the way of
            // a large leaf: then smaller ones go in it.
            while let Err(e) = self.map_one(mem, v, p, size, attrs) {
                size = match (e, size) {
                    (MapError::AlreadyMapped(_), PageSize::Size1G) => PageSize::Size2M,
                    (MapError::AlreadyMapped(_), PageSize::Size2M) => PageSize::Size4K,
                    _ => return Err(e),
                };
            }
            done += size.bytes();
        }
        Ok(())
    }

    fn leaf_size(&self, va: VirtAddr, pa: PhysAddr, left: u64) -> PageSize {
        [PageSize::Size1G, PageSize::Size2M]
            .into_iter()
            .find(|s| {
                *s <= self.max_leaf
                    && va.is_aligned(s.bytes())
                    && pa.is_aligned(s.bytes())
                    && left >= s.bytes()
            })
            .unwrap_or(PageSize::Size4K)
    }

    fn map_one(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        pa: PhysAddr,
        size: PageSize,
        attrs: Attrs,
    ) -> Result<(), MapError> {
        let mut table = self.root;
        let mut level = F::root();
        while level != size.level() {
            let i = level.index(va);
            let e = mem.frame(table)[i];
            table = if !F::is_valid(e) {
                let next = mem.alloc_frame().ok_or(MapError::OutOfMemory)?;
                self.link_table(mem, table, i, F::table(next));
                next
            } else if F::is_table(e, level) {
                F::address(e, level)
            } else {
                return Err(MapError::AlreadyMapped(va));
            };
            level = Level(level.0 - 1);
        }
        let i = level.index(va);
        let slot = &mut mem.frame(table)[i];
        if F::is_valid(*slot) {
            return Err(MapError::AlreadyMapped(va));
        }
        *slot = F::leaf(pa, size, attrs);
        Ok(())
    }

    /// Gives every root entry covering `[va, va + len)` a next-level
    /// table, so that roots which copy this root's entries (the firmware
    /// table, later address spaces) see mappings added there afterwards.
    pub fn populate_root(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
    ) -> Result<(), MapError> {
        let span = F::root().span();
        let mut v = va.align_down(span);
        let end = va.checked_add(len).ok_or(MapError::BadAddress(va))?;
        while v < end {
            let i = F::root().index(v);
            let e = mem.frame(self.root)[i];
            if !F::is_valid(e) {
                let next = mem.alloc_frame().ok_or(MapError::OutOfMemory)?;
                self.link_table(mem, self.root, i, F::table(next));
            } else if !F::is_table(e, F::root()) {
                return Err(MapError::AlreadyMapped(v));
            }
            match v.checked_add(span) {
                Some(n) => v = n,
                None => break,
            }
        }
        Ok(())
    }

    /// Removes the mappings covering `[va, va + len)`, passing each unmapped
    /// 4 KiB physical page to `f`. Intermediate tables stay in place.
    ///
    /// The range must be mapped entirely, and hold the whole of each large
    /// leaf in it, as one that [`Self::map`] made does; on error, pages
    /// before the failure are already unmapped. The caller flushes the TLB.
    pub fn unmap(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
        mut f: impl FnMut(PhysAddr),
    ) -> Result<(), UnmapError> {
        let small = PageSize::Size4K.bytes();
        if !va.is_aligned(small) || !len.is_multiple_of(small) {
            return Err(UnmapError::Misaligned);
        }
        let mut done = 0;
        'leaves: while done < len {
            let v = va + done;
            let mut table = self.root;
            let mut level = F::root();
            while level.0 > 1 {
                let slot = &mut mem.frame(table)[level.index(v)];
                let e = *slot;
                if !F::is_valid(e) {
                    return Err(UnmapError::NotMapped(v));
                }
                if !F::is_table(e, level) {
                    let size = level.span();
                    if !v.is_aligned(size) || len - done < size {
                        return Err(UnmapError::LargePage(v));
                    }
                    *slot = 0;
                    let pa = F::address(e, level);
                    (0..size / small).for_each(|n| f(pa + n * small));
                    done += size;
                    continue 'leaves;
                }
                table = F::address(e, level);
                level = Level(level.0 - 1);
            }
            let slot = &mut mem.frame(table)[level.index(v)];
            if !F::is_valid(*slot) {
                return Err(UnmapError::NotMapped(v));
            }
            if F::in_run(*slot) {
                return Err(UnmapError::LargePage(v));
            }
            let pa = F::address(*slot, level);
            *slot = 0;
            f(pa);
            done += small;
        }
        Ok(())
    }

    /// The level-1 table covering `va`, creating the tables on the way if
    /// `create`; a 2 MiB user leaf there is demoted. `Err` if another
    /// larger leaf covers it.
    fn leaf_table(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        create: bool,
    ) -> Result<Option<PhysAddr>, MapError> {
        let mut table = self.root;
        let mut level = F::root();
        while level.0 > 1 {
            let i = level.index(va);
            let e = mem.frame(table)[i];
            table = if F::is_valid(e) {
                if F::is_table(e, level) {
                    F::address(e, level)
                } else if Self::is_user_large(e, level) {
                    Self::demote_at(mem, &mut self.aside, table, i, va)
                        .ok_or(MapError::OutOfMemory)?
                } else {
                    return Err(MapError::AlreadyMapped(va));
                }
            } else if create {
                let next = mem.alloc_frame().ok_or(MapError::OutOfMemory)?;
                self.link_table(mem, table, i, F::table(next));
                next
            } else {
                return Ok(None);
            };
            level = Level(level.0 - 1);
        }
        Ok(Some(table))
    }

    /// [`Self::set_for`] a page that is written.
    pub fn set(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        pa: PhysAddr,
        attrs: Attrs,
    ) -> Result<Option<Translation>, MapError> {
        self.set_for(mem, va, pa, attrs, Used::Written)
    }

    /// Maps the 4 KiB page at `va` to `pa`, replacing any 4 KiB mapping
    /// there; returns the replaced one. The caller flushes the TLB if
    /// that is [`Translation::may_linger`]. The new leaf is marked as `used` says; one
    /// not used yet counts as referenced all the same where the first use
    /// would fault to say so.
    pub fn set_for(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        pa: PhysAddr,
        attrs: Attrs,
        used: Used,
    ) -> Result<Option<Translation>, MapError> {
        let small = PageSize::Size4K.bytes();
        if !va.is_aligned(small) || !pa.is_aligned(small) {
            return Err(MapError::Misaligned);
        }
        if !F::is_canonical(va) {
            return Err(MapError::BadAddress(va));
        }
        let table = self
            .leaf_table(mem, va, true)?
            .ok_or(MapError::OutOfMemory)?;
        let i = Level(1).index(va);
        let old = mem.frame(table)[i];
        let new = Self::small_leaf(pa, attrs, used);
        let size = if F::in_run(old) {
            Self::demote_run(mem, table, i, va, Some(new));
            PageSize::Size64K
        } else {
            mem.frame(table)[i] = new;
            PageSize::Size4K
        };
        Ok(F::is_valid(old).then(|| Translation {
            pa: F::address(old, Level(1)),
            size,
            attrs: F::attrs(old, Level(1)),
        }))
    }

    /// [`Self::set_for`] where nothing is mapped yet; returns whether so.
    /// There is nothing to flush then. `near` is of the last such call, and of
    /// use while these tables stay locked: pages of one table cost one walk
    /// (`pmap_enter_quick_locked`'s `mpte`).
    pub fn set_absent(
        &mut self,
        mem: &mut impl Memory,
        near: &mut Near,
        va: VirtAddr,
        pa: PhysAddr,
        attrs: Attrs,
        used: Used,
    ) -> Result<bool, MapError> {
        let small = PageSize::Size4K.bytes();
        if !va.is_aligned(small) || !pa.is_aligned(small) {
            return Err(MapError::Misaligned);
        }
        let start = va.get() & !(Level(2).span() - 1);
        let table = match near.0 {
            Some((at, table)) if at == start => table,
            _ => {
                if !F::is_canonical(va) {
                    return Err(MapError::BadAddress(va));
                }
                // One larger leaf maps them all.
                if matches!(self.leaf_at(mem, va), Some((_, _, l)) if l.0 > 1) {
                    return Ok(false);
                }
                let table = self
                    .leaf_table(mem, va, true)?
                    .ok_or(MapError::OutOfMemory)?;
                near.0 = Some((start, table));
                table
            }
        };
        let slot = &mut mem.frame(table)[Level(1).index(va)];
        if F::is_valid(*slot) {
            return Ok(false);
        }
        *slot = Self::small_leaf(pa, attrs, used);
        Ok(true)
    }

    /// Marks the user leaf that maps `va` as written, if it is writable and
    /// was not (`pmap_fault`'s part for a write). Returns whether it was
    /// so: the caller flushes `va`, and the write may be tried again.
    pub fn mark_written(&mut self, mem: &mut impl Memory, va: VirtAddr) -> bool {
        let Some((table, i, level)) = self.leaf_at(mem, va) else {
            return false;
        };
        let slot = &mut mem.frame(table)[i];
        let attrs = F::attrs(*slot, level);
        // A run that is writable was written ([`Self::promote_run`]).
        if !attrs.user || !attrs.write || F::written(*slot) {
            return false;
        }
        *slot = F::with_written(*slot, true);
        true
    }

    /// Maps the 2 MiB at `va` (aligned to it) to `pa` (aligned too) with
    /// one leaf, where nothing is mapped yet.
    pub fn set_large(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        pa: PhysAddr,
        attrs: Attrs,
    ) -> Result<(), MapError> {
        let size = PageSize::Size2M;
        if !va.is_aligned(size.bytes()) || !pa.is_aligned(size.bytes()) {
            return Err(MapError::Misaligned);
        }
        if !F::is_canonical(va) {
            return Err(MapError::BadAddress(va));
        }
        self.map_one(mem, va, pa, size, attrs)
    }

    /// Calls `f` for every 2 MiB leaf of user memory inside `[va, va + len)`:
    /// its address, the frame it maps and its attributes. The tables of
    /// small leaves are not looked into, nor the empty parts of the range.
    pub fn large_leaves(
        &self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
        f: &mut dyn FnMut(VirtAddr, PhysAddr, Attrs),
    ) {
        let end = va.get().saturating_add(len);
        Self::large_below(mem, self.root, F::root(), 0, va.get(), end, f);
    }

    fn large_below(
        mem: &mut impl Memory,
        table: PhysAddr,
        level: Level,
        base: u64,
        start: u64,
        end: u64,
        f: &mut dyn FnMut(VirtAddr, PhysAddr, Attrs),
    ) {
        let span = level.span();
        let slots = ENTRIES as u64;
        let first = (start.max(base) - base) / span;
        let last = (end.min(base.saturating_add(span * slots)) - base)
            .div_ceil(span)
            .min(slots);
        for i in first..last {
            let i = usize::try_from(i).unwrap_or(ENTRIES);
            let e = mem.frame(table)[i];
            if !F::is_valid(e) {
                continue;
            }
            let va = base + span * i as u64;
            if level.0 > 2 && F::is_table(e, level) {
                Self::large_below(
                    mem,
                    F::address(e, level),
                    Level(level.0 - 1),
                    va,
                    start,
                    end,
                    f,
                );
            } else if Self::is_user_large(e, level) && va >= start && va + span <= end {
                f(VirtAddr::new(va), F::address(e, level), F::attrs(e, level));
            }
        }
    }

    /// Whether the valid entry at `level` is a 2 MiB leaf of user memory,
    /// the kind the range operations act on and demote. (The kernel's
    /// large leaves are never changed in part: its code may be running
    /// through one.)
    fn is_user_large(e: u64, level: Level) -> bool {
        level.0 == 2 && !F::is_table(e, level) && F::attrs(e, level).user
    }

    /// Replaces the table of small leaves for the 2 MiB around `va` with
    /// one large leaf, if the 512 of them are user memory mapped alike to
    /// consecutive frames from one aligned to 2 MiB (`pmap_promote_pde`);
    /// the large leaf counts as referenced only if all were, and as written
    /// if any was. Returns the table, out of use. The caller flushes the whole 2 MiB, so that no
    /// CPU keeps a small translation or the way to the table, and only
    /// then gives it to [`Self::set_aside`].
    pub fn promote(&mut self, mem: &mut impl Memory, va: VirtAddr) -> Result<PhysAddr, Declined> {
        let span = PageSize::Size2M.bytes();
        let first = VirtAddr::new(va.get() & !(span - 1));
        let mut table = self.root;
        let mut level = F::root();
        while level.0 > 2 {
            let e = mem.frame(table)[level.index(first)];
            if !F::is_valid(e) || !F::is_table(e, level) {
                return Err(Declined::NotFilled);
            }
            table = F::address(e, level);
            level = Level(level.0 - 1);
        }
        let i = level.index(first);
        let e = mem.frame(table)[i];
        if !F::is_valid(e) || !F::is_table(e, level) {
            return Err(Declined::NotFilled);
        }
        let small = F::address(e, level);
        let one = Level(1);
        let head = mem.frame(small)[0];
        if !F::is_valid(head) {
            return Err(Declined::NotFilled);
        }
        let (base, attrs) = (F::address(head, one), F::attrs(head, one));
        if !base.is_aligned(span) || !attrs.user {
            return Err(Declined::Unlike);
        }
        let mut referenced = F::referenced(head);
        let mut written = F::written(head);
        // From the end: a table filled from its start fails at once.
        for n in (1..ENTRIES).rev() {
            let e = mem.frame(small)[n];
            if !F::is_valid(e) {
                return Err(Declined::NotFilled);
            }
            if F::address(e, one) != base + n as u64 * PageSize::Size4K.bytes()
                || F::attrs(e, one) != attrs
            {
                return Err(Declined::Unlike);
            }
            referenced &= F::referenced(e);
            written |= F::written(e);
        }
        let large = F::with_referenced(F::leaf(base, PageSize::Size2M, attrs), referenced);
        let large = F::with_written(large, written);
        if F::BREAK_BEFORE_MAKE {
            mem.frame(table)[i] = 0;
            mem.invalidate_broken_range(first, span);
        }
        mem.frame(table)[i] = large;
        Ok(small)
    }

    /// The first entry of the run that entry `i` of a last-level table is
    /// in, and its address, `va` being any in entry `i`.
    fn run_at(i: usize, va: VirtAddr) -> (usize, VirtAddr) {
        let first = va.get() & !(PageSize::Size64K.bytes() - 1);
        (i & !(RUN - 1), VirtAddr::new(first))
    }

    /// Whether the last-level leaf `e` may be in a run: a user's, of
    /// ordinary memory, and written if it is writable. So the first write
    /// to a page is still told from one to its neighbours.
    fn fit_for_run(e: u64) -> bool {
        let a = F::attrs(e, Level(1));
        F::RUNS && a.user && a.cache == Cache::WriteBack && (!a.write || F::written(e))
    }

    /// Fills the run from entry `first` of `table`: `head`, and the same for
    /// the frames after it.
    fn fill_run(mem: &mut impl Memory, table: PhysAddr, first: usize, head: u64) {
        for (n, slot) in (0u64..).zip(&mut mem.frame(table)[first..first + RUN]) {
            *slot = head + n * PageSize::Size4K.bytes();
        }
    }

    /// Takes out the live entries of the run from entry `first` of `table`,
    /// at `va`, and flushes their translations, before they come to be one or
    /// cease to be (`pmap_update_strided`).
    fn break_run(mem: &mut impl Memory, table: PhysAddr, first: usize, va: VirtAddr) {
        mem.frame(table)[first..first + RUN].fill(0);
        mem.invalidate_broken_range(va, PageSize::Size64K.bytes());
    }

    /// Marks the 64 KiB of small leaves around `va` as a run, if they are
    /// alike and map consecutive frames from one aligned to 64 KiB
    /// (`pmap_promote_l3c`). No CPU keeps a translation of theirs from
    /// before, and nothing is left to flush.
    pub fn promote_run(&mut self, mem: &mut impl Memory, va: VirtAddr) -> Result<(), Declined> {
        if !F::RUNS {
            return Err(Declined::NotFilled);
        }
        let Some((table, i, Level(1))) = self.leaf_at(mem, va) else {
            return Err(Declined::NotFilled);
        };
        let (first, start) = Self::run_at(i, va);
        let entries = &mem.frame(table)[first..first + RUN];
        let head = entries[0];
        if F::in_run(head) || !F::is_valid(head) {
            return Err(Declined::NotFilled);
        }
        // From the end: one filled, or copied, from its start fails at once.
        for (n, &e) in entries.iter().enumerate().rev() {
            if !F::is_valid(e) {
                return Err(Declined::NotFilled);
            }
            if e != head + n as u64 * PageSize::Size4K.bytes() {
                return Err(Declined::Unlike);
            }
        }
        if !F::address(head, Level(1)).is_aligned(PageSize::Size64K.bytes())
            || !Self::fit_for_run(head)
        {
            return Err(Declined::Unlike);
        }
        Self::break_run(mem, table, first, start);
        Self::fill_run(mem, table, first, F::with_run(head, true));
        Ok(())
    }

    /// Makes the run that entry `i` of `table`, at `va`, is in small leaves
    /// again (`pmap_demote_l3c`), entry `i` itself `instead` if that is given:
    /// the one flush does for both.
    fn demote_run(
        mem: &mut impl Memory,
        table: PhysAddr,
        i: usize,
        va: VirtAddr,
        instead: Option<u64>,
    ) {
        let (first, start) = Self::run_at(i, va);
        let head = F::with_run(mem.frame(table)[first], false);
        Self::break_run(mem, table, first, start);
        for (n, slot) in (first..).zip(&mut mem.frame(table)[first..first + RUN]) {
            let same = head + (n - first) as u64 * PageSize::Size4K.bytes();
            *slot = instead.filter(|_| n == i).unwrap_or(same);
        }
        mem.run_demoted();
    }

    /// Maps the 64 KiB at `va` to `pa`, both aligned to it, as one run, if
    /// the format has them and nothing is mapped there yet
    /// (`pmap_enter_l3c`); returns whether it did. The leaves are marked as
    /// by [`Self::set_for`], and there is nothing to flush.
    pub fn set_run_for(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        pa: PhysAddr,
        attrs: Attrs,
        used: Used,
    ) -> Result<bool, MapError> {
        let size = PageSize::Size64K.bytes();
        if !F::RUNS || !va.is_aligned(size) || !pa.is_aligned(size) {
            return Ok(false);
        }
        if !F::is_canonical(va) {
            return Err(MapError::BadAddress(va));
        }
        let leaf = Self::small_leaf(pa, attrs, used);
        if !Self::fit_for_run(leaf) {
            return Ok(false);
        }
        let table = self
            .leaf_table(mem, va, true)?
            .ok_or(MapError::OutOfMemory)?;
        let first = Level(1).index(va);
        if mem.frame(table)[first..first + RUN]
            .iter()
            .any(|&e| F::is_valid(e))
        {
            return Ok(false);
        }
        Self::fill_run(mem, table, first, F::with_run(leaf, true));
        Ok(true)
    }

    /// The small leaf for a page mapped for `used`.
    fn small_leaf(pa: PhysAddr, attrs: Attrs, used: Used) -> u64 {
        let leaf = F::leaf(pa, PageSize::Size4K, attrs);
        let leaf = F::with_referenced(leaf, used != Used::Not || !F::MARKS);
        F::with_written(leaf, used == Used::Written)
    }

    /// Keeps `table`, which [`Self::promote`] returned and whose 2 MiB the
    /// caller has flushed since, for a later demotion.
    pub fn set_aside(&mut self, mem: &mut impl Memory, table: PhysAddr) {
        mem.frame(table)[0] = self.aside.map_or(0, PhysAddr::get);
        self.aside = Some(table);
    }

    /// Whether any table is set aside: as long as a promoted mapping lasts.
    #[must_use]
    pub const fn has_aside(&self) -> bool {
        self.aside.is_some()
    }

    /// The newest table set aside, taken off the list.
    fn take_aside(mem: &mut impl Memory, aside: &mut Option<PhysAddr>) -> Option<PhysAddr> {
        let table = (*aside)?;
        let next = mem.frame(table)[0];
        *aside = (next != 0).then(|| PhysAddr::new(next));
        Some(table)
    }

    /// Replaces the 2 MiB leaf at index `i` of `table`, which maps `va`,
    /// with a table of 512 small leaves that map the same, marked as
    /// it was, in runs if they may be (`pmap_demote_pde`), and returns the table: one set aside,
    /// or else a new one. `None` with no frame for it: the leaf is as it
    /// was. The caller flushes `va`'s translation along with whatever it
    /// changes.
    fn demote_at(
        mem: &mut impl Memory,
        aside: &mut Option<PhysAddr>,
        table: PhysAddr,
        i: usize,
        va: VirtAddr,
    ) -> Option<PhysAddr> {
        let small = Self::take_aside(mem, aside).or_else(|| mem.alloc_frame())?;
        let e = mem.frame(table)[i];
        let level = PageSize::Size2M.level();
        let (base, attrs) = (F::address(e, level), F::attrs(e, level));
        for (n, slot) in (0u64..).zip(mem.frame(small).iter_mut()) {
            let leaf = F::leaf(base + n * PageSize::Size4K.bytes(), PageSize::Size4K, attrs);
            let leaf = F::marked_as(leaf, e);
            *slot = F::with_run(leaf, Self::fit_for_run(leaf));
        }
        if F::BREAK_BEFORE_MAKE {
            mem.frame(table)[i] = 0;
            mem.invalidate_broken(va);
        }
        mem.frame(table)[i] = F::table(small);
        mem.demoted();
        Some(small)
    }

    /// `f` with each small page of the mapping of `base` at `start`.
    fn each_page(
        base: PhysAddr,
        start: VirtAddr,
        size: PageSize,
        f: &mut impl FnMut(VirtAddr, PhysAddr),
    ) {
        let small = PageSize::Size4K.bytes();
        for n in 0..size.bytes() / small {
            f(start + n * small, base + n * small);
        }
    }

    /// Visits what is mapped in `[va, va + len)`; `f` returns each entry's
    /// new value (0 to clear it; a run's all follow its first), or `None` for a 2 MiB leaf or a run
    /// to have it demoted and its pages in the range visited. Absent tables are
    /// skipped whole at every level, so a sparse range costs what is
    /// mapped in it; leaves larger than 2 MiB, and the kernel's of 2 MiB,
    /// are left alone.
    fn each_leaf(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
        mut f: impl FnMut(Visit) -> Option<u64>,
    ) {
        let end = va.get().saturating_add(len);
        Self::walk(
            mem,
            &mut self.aside,
            self.root,
            F::root(),
            va.get(),
            end,
            &mut f,
        );
    }

    /// [`Self::each_leaf`] within `table` (at `level`) for `[start, end)`.
    fn walk(
        mem: &mut impl Memory,
        aside: &mut Option<PhysAddr>,
        table: PhysAddr,
        level: Level,
        start: u64,
        end: u64,
        f: &mut impl FnMut(Visit) -> Option<u64>,
    ) {
        let span = level.span();
        let mut v = start;
        while v < end {
            // The next boundary of this level's entries, or `end`.
            let next = (v | (span - 1)).saturating_add(1).min(end);
            let i = level.index(VirtAddr::new(v));
            let e = mem.frame(table)[i];
            if F::is_valid(e) {
                if level.0 == 1 && F::in_run(e) {
                    let (at, first) = Self::run_at(i, VirtAddr::new(v));
                    let past = first.get() + PageSize::Size64K.bytes();
                    let to = past.min(end);
                    let run = Visit::Large {
                        first,
                        size: PageSize::Size64K,
                        entry: mem.frame(table)[at],
                        from: v,
                        to,
                        whole: v == first.get() && to == past,
                    };
                    match f(run) {
                        Some(0) => mem.frame(table)[at..at + RUN].fill(0),
                        Some(head) => Self::fill_run(mem, table, at, head),
                        None => {
                            Self::demote_run(mem, table, i, first, None);
                            // The same again, as small ones.
                            continue;
                        }
                    }
                    v = to;
                    continue;
                }
                if level.0 == 1 {
                    if let Some(new) = f(Visit::Small(VirtAddr::new(v), e)) {
                        mem.frame(table)[i] = new;
                    }
                } else if F::is_table(e, level) {
                    let below = F::address(e, level);
                    Self::walk(mem, aside, below, Level(level.0 - 1), v, next, f);
                } else if Self::is_user_large(e, level) {
                    let first = VirtAddr::new(v & !(span - 1));
                    let whole = v == first.get() && next - v == span;
                    let large = Visit::Large {
                        first,
                        size: PageSize::Size2M,
                        entry: e,
                        from: v,
                        to: next,
                        whole,
                    };
                    if let Some(new) = f(large) {
                        mem.frame(table)[i] = new;
                        // A mapping gone needs no table to come apart into.
                        if new == 0
                            && let Some(spare) = Self::take_aside(mem, aside)
                        {
                            mem.free_frame(spare);
                        }
                    } else if let Some(small) = Self::demote_at(mem, aside, table, i, first) {
                        Self::walk(mem, aside, small, Level(1), v, next, f);
                    } else {
                        // `pmap_demote_pde_abort`: the whole mapping goes.
                        mem.frame(table)[i] = 0;
                        let base = F::address(e, level);
                        let _ = f(Visit::Aborted(first, base));
                    }
                }
            }
            if next == u64::MAX {
                break;
            }
            v = next;
        }
    }

    /// Removes the mappings in `[va, va + len)`, skipping holes, and
    /// passes each removed 4 KiB page to `f`: all 512 of a 2 MiB user
    /// mapping the range covers. One it covers in part is demoted first,
    /// or, with no frame for that, removed whole (the pages outside the
    /// range fault back in). The caller flushes the TLB.
    pub fn clear(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
        mut f: impl FnMut(VirtAddr, PhysAddr),
    ) {
        self.each_leaf(mem, va, len, |visit| {
            match visit {
                Visit::Small(v, e) => f(v, F::address(e, Level(1))),
                Visit::Large {
                    first,
                    size,
                    entry,
                    whole: true,
                    ..
                } => Self::each_page(F::address(entry, size.level()), first, size, &mut f),
                Visit::Large { .. } => return None,
                Visit::Aborted(first, base) => {
                    Self::each_page(base, first, PageSize::Size2M, &mut f);
                }
            }
            Some(0)
        });
    }

    /// Reads and clears the referenced bit of each 4 KiB page mapped in
    /// `[va, va + len)` (`pmap_ts_referenced`): `f` gets the address, the
    /// page's physical address, and whether it was referenced since the
    /// last time. The pages of a 2 MiB mapping, or of a run, share one bit, which is
    /// cleared only when the range holds the one page of it that the
    /// address and the table's root pick, and the mapping is never
    /// demoted for this. Nothing is flushed: as FreeBSD does on x86, a TLB
    /// entry that still holds the old bit hides the next access until it
    /// is evicted, which ageing tolerates. A CPU that marks the leaf written
    /// at this very moment may have that undone: `mincore` alone looks at it.
    pub fn age(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
        mut f: impl FnMut(VirtAddr, PhysAddr, bool),
    ) {
        let root = self.root.get() >> 12;
        self.each_leaf(mem, va, len, |visit| match visit {
            Visit::Small(v, e) => {
                f(v, F::address(e, Level(1)), F::referenced(e));
                Some(F::with_referenced(e, false))
            }
            Visit::Large {
                first,
                size,
                entry,
                from,
                to,
                ..
            } => {
                let small = PageSize::Size4K.bytes();
                let base = F::address(entry, size.level());
                let picked = ((first.get() / size.bytes()) ^ root) % (size.bytes() / small);
                let mut clear = false;
                for at in (from..to).step_by(4096) {
                    let n = (at - first.get()) / small;
                    f(VirtAddr::new(at), base + n * small, F::referenced(entry));
                    clear |= n == picked;
                }
                Some(if clear {
                    F::with_referenced(entry, false)
                } else {
                    entry
                })
            }
            // Never asked for.
            Visit::Aborted(..) => Some(0),
        });
    }

    /// Rewrites the attributes of the mappings in `[va, va + len)` with
    /// `f`, calling `changed` for each mapping that changed (once, with
    /// its first address, for a 2 MiB user one the range covers; for each
    /// page of a run, whose translations a CPU may hold one by one). A 2 MiB
    /// mapping, or a run, covered in part, whose attributes `f` would change, is
    /// demoted first; with no frame for that it is removed whole, its
    /// pages passed to `removed` (and `changed`). The caller flushes the
    /// TLB.
    pub fn protect(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
        f: impl Fn(Attrs) -> Attrs,
        mut changed: impl FnMut(VirtAddr),
        mut removed: impl FnMut(VirtAddr, PhysAddr),
    ) {
        self.each_leaf(mem, va, len, |visit| match visit {
            Visit::Small(v, e) => {
                let old = F::attrs(e, Level(1));
                let new = f(old);
                if new == old {
                    return Some(e);
                }
                changed(v);
                let leaf = F::leaf(F::address(e, Level(1)), PageSize::Size4K, new);
                Some(F::marked_as(leaf, e))
            }
            Visit::Large {
                first,
                size,
                entry,
                whole,
                ..
            } => {
                let old = F::attrs(entry, size.level());
                let new = f(old);
                if new == old {
                    Some(entry)
                } else if whole {
                    let base = F::address(entry, size.level());
                    if size == PageSize::Size2M {
                        changed(first);
                        return Some(F::marked_as(F::leaf(base, size, new), entry));
                    }
                    let leaf = F::marked_as(F::leaf(base, PageSize::Size4K, new), entry);
                    if !Self::fit_for_run(leaf) {
                        return None;
                    }
                    Self::each_page(base, first, size, &mut |v, _| changed(v));
                    Some(F::with_run(leaf, true))
                } else {
                    None
                }
            }
            Visit::Aborted(first, base) => {
                Self::each_page(base, first, PageSize::Size2M, &mut |v, pa| {
                    changed(v);
                    removed(v, pa);
                });
                Some(0)
            }
        });
    }

    /// The leaf that maps `va`: the table it is in, its index and level.
    fn leaf_at(&self, mem: &mut impl Memory, va: VirtAddr) -> Option<(PhysAddr, usize, Level)> {
        let mut table = self.root;
        let mut level = F::root();
        loop {
            let i = level.index(va);
            let e = mem.frame(table)[i];
            if !F::is_valid(e) {
                return None;
            }
            if level.0 == 1 || !F::is_table(e, level) {
                return Some((table, i, level));
            }
            table = F::address(e, level);
            level = Level(level.0 - 1);
        }
    }

    /// The first leaf that maps part of `[va, va + len)` and memory outside
    /// it, with a table of the next smaller leaves made to replace it;
    /// `None` when no leaf reaches outside the range. The caller links it
    /// ([`Self::link`], or by hand where the memory it maps is in use and
    /// the architecture wants the old entry gone first) and asks again.
    ///
    /// # Errors
    ///
    /// `NotMapped`, `Misaligned`, and `OutOfMemory` with nothing changed.
    pub fn next_split(
        &self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
    ) -> Result<Option<Split>, RetypeError> {
        let small = PageSize::Size4K.bytes();
        if !va.is_aligned(small) || !len.is_multiple_of(small) {
            return Err(RetypeError::Misaligned);
        }
        let mut done = 0;
        while done < len {
            let v = va + done;
            let (table, index, level) = self.leaf_at(mem, v).ok_or(RetypeError::NotMapped(v))?;
            let span = level.span();
            if v.is_aligned(span) && len - done >= span {
                done += span;
                continue;
            }
            let below = Level(level.0 - 1);
            let size = PageSize::at_level(below).ok_or(RetypeError::Misaligned)?;
            let e = mem.frame(table)[index];
            let (base, attrs) = (F::address(e, level), F::attrs(e, level));
            let next = mem.alloc_frame().ok_or(RetypeError::OutOfMemory)?;
            for (n, slot) in (0u64..).zip(mem.frame(next).iter_mut()) {
                *slot = F::leaf(base + n * size.bytes(), size, attrs);
            }
            return Ok(Some(Split {
                table,
                index,
                entry: F::table(next),
                made: next,
            }));
        }
        Ok(None)
    }

    /// Puts a [`Split`] in its place, where the old and the new translation
    /// may be in use together. The caller flushes whatever part of the range
    /// it then changes, before relying on the change.
    pub fn link(&mut self, mem: &mut impl Memory, split: Split) {
        // Other CPUs walk the new table as soon as they can see it: its
        // entries are written first.
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        mem.frame(split.table)[split.index] = split.entry;
    }

    /// Changes how the caches treat `[va, va + len)`, which whole leaves
    /// map ([`Self::next_split`]), and nothing else about it. Nobody may be
    /// using the range: where the architecture wants it, its entries are
    /// gone for a moment. The caller flushes the translations, then the
    /// caches.
    ///
    /// # Errors
    ///
    /// `NotMapped`, `LargePage`, `Misaligned`; leaves before the failure
    /// are already changed.
    pub fn retype(
        &mut self,
        mem: &mut impl Memory,
        va: VirtAddr,
        len: u64,
        cache: Cache,
    ) -> Result<(), RetypeError> {
        let small = PageSize::Size4K.bytes();
        if !va.is_aligned(small) || !len.is_multiple_of(small) {
            return Err(RetypeError::Misaligned);
        }
        let mut done = 0;
        while done < len {
            let v = va + done;
            let (table, index, level) = self.leaf_at(mem, v).ok_or(RetypeError::NotMapped(v))?;
            let span = level.span();
            if !v.is_aligned(span) || len - done < span {
                return Err(RetypeError::LargePage(v));
            }
            let size = PageSize::at_level(level).ok_or(RetypeError::Misaligned)?;
            let e = mem.frame(table)[index];
            if level.0 == 1 && F::in_run(e) {
                return Err(RetypeError::LargePage(v));
            }
            let attrs = F::attrs(e, level);
            if attrs.cache != cache {
                let new = F::leaf(F::address(e, level), size, Attrs { cache, ..attrs });
                if F::BREAK_BEFORE_MAKE {
                    mem.frame(table)[index] = 0;
                    mem.invalidate_broken(v);
                }
                mem.frame(table)[index] = new;
            }
            done += span;
        }
        Ok(())
    }

    /// Frees the tables below the root entries covering `[va, va + len)`
    /// and clears those entries, and frees the tables set aside. The leaves' pages are the caller's; it
    /// clears them first and flushes the TLB after.
    pub fn free_tables(&mut self, mem: &mut impl Memory, va: VirtAddr, len: u64) {
        let span = F::root().span();
        let end = va.get().saturating_add(len);
        let mut v = va.get() & !(span - 1);
        while v < end {
            let i = F::root().index(VirtAddr::new(v));
            let e = mem.frame(self.root)[i];
            if F::is_valid(e) && F::is_table(e, F::root()) {
                Self::free_below(mem, F::address(e, F::root()), Level(F::root().0 - 1));
                self.link_table(mem, self.root, i, 0);
            }
            v = match v.checked_add(span) {
                Some(n) => n,
                None => break,
            };
        }
        while let Some(spare) = Self::take_aside(mem, &mut self.aside) {
            mem.free_frame(spare);
        }
    }

    fn free_below(mem: &mut impl Memory, table: PhysAddr, level: Level) {
        if level.0 > 1 {
            // One entry at a time: a copy of the table would put 4 KiB on
            // the kernel stack at each level.
            for i in 0..mem.frame(table).len() {
                let e = mem.frame(table)[i];
                if F::is_valid(e) && F::is_table(e, level) {
                    Self::free_below(mem, F::address(e, level), Level(level.0 - 1));
                }
            }
        }
        mem.free_frame(table);
    }

    /// Looks up the mapping for `va`.
    pub fn translate(&self, mem: &mut impl Memory, va: VirtAddr) -> Option<Translation> {
        self.lookup(mem, va).map(|(t, _)| t)
    }

    /// Looks up the mapping for `va`, and how its memory was used.
    pub fn lookup(&self, mem: &mut impl Memory, va: VirtAddr) -> Option<(Translation, Marks)> {
        let mut table = self.root;
        let mut level = F::root();
        loop {
            let e = mem.frame(table)[level.index(va)];
            if !F::is_valid(e) {
                return None;
            }
            if level.0 > 1 && F::is_table(e, level) {
                table = F::address(e, level);
                level = Level(level.0 - 1);
                continue;
            }
            let size = PageSize::at_level(level)?;
            let offset = va.get() & (size.bytes() - 1);
            let attrs = F::attrs(e, level);
            let marks = Marks {
                referenced: F::referenced(e),
                written: attrs.write && F::written(e),
            };
            let pa = F::address(e, level) + offset;
            let size = if level.0 == 1 && F::in_run(e) {
                PageSize::Size64K
            } else {
                size
            };
            return Some((Translation { pa, size, attrs }, marks));
        }
    }

    /// How many 4 KiB pages of `[va, va + len)` are mapped (a larger leaf
    /// counts the pages of it inside the range): FreeBSD's
    /// `pmap_resident_count` over a range. Walks only the tables that
    /// exist.
    pub fn resident(&self, mem: &mut impl Memory, va: VirtAddr, len: u64) -> u64 {
        let end = va.get().saturating_add(len);
        Self::resident_below(mem, self.root, F::root(), 0, va.get(), end)
    }

    /// The pages mapped in `[start, end)` under `table`, a level-`level`
    /// table covering addresses from `base`.
    fn resident_below(
        mem: &mut impl Memory,
        table: PhysAddr,
        level: Level,
        base: u64,
        start: u64,
        end: u64,
    ) -> u64 {
        let span = level.span();
        // Only the entries the range reaches, read one at a time: a copy
        // of the table per level would not fit a kernel stack.
        let first = start.saturating_sub(base) / span;
        let last = (end.saturating_sub(base).div_ceil(span)).min(512);
        let mut n = 0;
        for i in first..last {
            let Ok(ix) = usize::try_from(i) else { break };
            let e = mem.frame(table)[ix];
            let lo = base + span * i;
            let hi = lo.saturating_add(span);
            if hi <= start || lo >= end || !F::is_valid(e) {
                continue;
            }
            if level.0 > 1 && F::is_table(e, level) {
                n += Self::resident_below(
                    mem,
                    F::address(e, level),
                    Level(level.0 - 1),
                    lo,
                    start,
                    end,
                );
            } else {
                n += (hi.min(end) - lo.max(start)).div_ceil(4096);
            }
        }
        n
    }

    /// Calls `f` for every leaf in the hierarchy: the address its place
    /// in the tables gives it (not sign-extended), its size, and
    /// its attributes. For audits of what is mapped how.
    pub fn for_each_leaf(&self, mem: &mut impl Memory, f: &mut dyn FnMut(u64, PageSize, Attrs)) {
        Self::leaves_below(mem, self.root, F::root(), 0, f);
    }

    fn leaves_below(
        mem: &mut impl Memory,
        table: PhysAddr,
        level: Level,
        base: u64,
        f: &mut dyn FnMut(u64, PageSize, Attrs),
    ) {
        // An entry at a time, as in `free_below`.
        for i in 0..ENTRIES {
            let e = mem.frame(table)[i];
            if !F::is_valid(e) {
                continue;
            }
            let va = base + level.span() * i as u64;
            if level.0 > 1 && F::is_table(e, level) {
                Self::leaves_below(mem, F::address(e, level), Level(level.0 - 1), va, f);
            } else if let Some(size) = PageSize::at_level(level) {
                f(va, size, F::attrs(e, level));
            }
        }
    }

    /// Counts the frames the hierarchy uses, root included.
    pub fn frames_used(&self, mem: &mut impl Memory) -> usize {
        Self::count(mem, self.root, F::root())
    }

    fn count(mem: &mut impl Memory, table: PhysAddr, level: Level) -> usize {
        let mut n = 1;
        if level.0 > 1 {
            // An entry at a time, as in `free_below`.
            for i in 0..mem.frame(table).len() {
                let e = mem.frame(table)[i];
                if F::is_valid(e) && F::is_table(e, level) {
                    n += Self::count(mem, F::address(e, level), Level(level.0 - 1));
                }
            }
        }
        n
    }
}

/// Sign-extension check shared by both 48-bit formats.
const fn is_canonical_48(va: VirtAddr) -> bool {
    let top = va.get() >> 47;
    top == 0 || top == 0x1_ffff
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::boxed::Box;
    use std::vec::Vec;

    use super::*;

    /// Frames in a vector; "physical" addresses are `(index + 1) * 4096` so
    /// that zero is never a valid frame.
    #[derive(Default)]
    pub(crate) struct VecMemory {
        frames: Vec<Box<Frame>>,
        pub(crate) limit: Option<usize>,
        freed: usize,
        broken: Vec<u64>,
    }

    impl Memory for VecMemory {
        fn alloc_frame(&mut self) -> Option<PhysAddr> {
            if self.limit.is_some_and(|l| self.frames.len() >= l) {
                return None;
            }
            self.frames.push(Box::new([0; ENTRIES]));
            Some(PhysAddr::new(self.frames.len() as u64 * 4096))
        }

        fn frame(&mut self, pa: PhysAddr) -> &mut Frame {
            &mut self.frames[usize::try_from(pa.get() / 4096 - 1).unwrap()]
        }

        fn invalidate_broken(&mut self, va: VirtAddr) {
            self.broken.push(va.get());
        }

        fn free_frame(&mut self, pa: PhysAddr) {
            let frame = self.frame(pa);
            assert!(frame[0] != FREED, "table frame {pa:?} freed twice");
            frame.fill(0);
            frame[0] = FREED;
            self.freed += 1;
        }
    }

    /// Marks a freed frame (never a valid entry: bit 0 clear).
    const FREED: u64 = 0xdead_0000;

    /// The end of the user half: half of what the root maps.
    fn user_end<F: Format>() -> u64 {
        F::root().span() * 256
    }

    /// The start of the kernel half (x86_64's and riscv64's).
    fn kernel_start<F: Format>() -> VirtAddr {
        VirtAddr::new(0u64.wrapping_sub(user_end::<F>()))
    }

    fn user_tables<F: Format>() {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<F>::new(&mut mem, PageSize::Size4K).unwrap();
        let user = Attrs {
            write: true,
            exec: false,
            user: true,
            global: false,
            cache: Cache::WriteBack,
        };
        let va = VirtAddr::new(user_end::<F>() - 0x20_0000);
        for i in 0..4 {
            assert_eq!(
                pt.set(
                    &mut mem,
                    va + i * 0x1000,
                    PhysAddr::new(0x10_0000 + i * 0x1000),
                    user
                ),
                Ok(None)
            );
        }
        // A page in another 2 MiB region and another root entry.
        pt.set(
            &mut mem,
            VirtAddr::new(0x1000),
            PhysAddr::new(0x50_0000),
            user,
        )
        .unwrap();
        // Replacing returns what was there.
        let old = pt
            .set(
                &mut mem,
                va,
                PhysAddr::new(0x40_0000),
                Attrs {
                    write: false,
                    ..user
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!((old.pa, old.attrs), (PhysAddr::new(0x10_0000), user));
        // Five pages mapped, three of them in the middle range.
        assert_eq!(pt.resident(&mut mem, VirtAddr::ZERO, user_end::<F>()), 5);
        assert_eq!(pt.resident(&mut mem, va + 0x1000, 0x3000), 3);
        assert_eq!(pt.resident(&mut mem, VirtAddr::new(0x2000), 0x1000), 0);
        let t = pt.translate(&mut mem, va).unwrap();
        assert_eq!(
            (t.pa, t.attrs.write, t.attrs.user),
            (PhysAddr::new(0x40_0000), false, true)
        );

        // Ageing reads and clears the referenced bit, and leaves the rest.
        let mut seen = Vec::new();
        pt.age(&mut mem, va, 0x10_0000, |v, pa, r| {
            seen.push((v.get(), pa.get(), r))
        });
        assert_eq!(seen.len(), 4);
        assert!(
            seen.iter().all(|&(_, _, r)| r),
            "a new mapping is referenced"
        );
        let mut again = Vec::new();
        pt.age(&mut mem, va, 0x10_0000, |_, _, r| again.push(r));
        assert_eq!(again, [false; 4]);
        let t = pt.translate(&mut mem, va).unwrap();
        assert_eq!((t.pa, t.attrs.user), (PhysAddr::new(0x40_0000), true));
        // The hardware sets it again on an access.
        let e = pt.translate(&mut mem, va + 0x1000).unwrap();
        assert!(e.attrs.user);

        // Protect reports only what changed.
        let mut changed = Vec::new();
        pt.protect(
            &mut mem,
            va,
            0x10_0000,
            |a| Attrs { write: false, ..a },
            |v| changed.push(v.get()),
            |_, _| panic!("nothing to remove"),
        );
        assert_eq!(changed, [1, 2, 3].map(|n| va.get() + n * 0x1000));
        assert!(!pt.translate(&mut mem, va + 0x3000).unwrap().attrs.write);

        // Clear skips holes and missing tables.
        let mut cleared = Vec::new();
        pt.clear(&mut mem, VirtAddr::ZERO, user_end::<F>(), |v, pa| {
            cleared.push((v.get(), pa.get()));
        });
        assert_eq!(cleared.len(), 5);
        assert_eq!(cleared[0], (0x1000, 0x50_0000));
        assert_eq!(pt.translate(&mut mem, va + 0x1000), None);

        // Free the lower half's tables: two root entries, each with the
        // levels below it.
        let used = pt.frames_used(&mut mem);
        pt.free_tables(&mut mem, VirtAddr::ZERO, user_end::<F>());
        assert_eq!(mem.freed, used - 1);
        assert_eq!(pt.frames_used(&mut mem), 1);
    }

    #[test]
    fn a_second_root_follows_the_first_and_keeps_its_own_kernel_half() {
        let mut mem = VecMemory::default();
        let (root, second) = (mem.alloc_frame().unwrap(), mem.alloc_frame().unwrap());
        let mut pt = PageTable::<x86_64::X86_64>::mirrored(root, second, PageSize::Size4K);
        mem.frame(second)[300] = 0x1234;
        let user = Attrs {
            user: true,
            global: false,
            ..Attrs::KERNEL_RW
        };
        let other = PageTable::<x86_64::X86_64>::from_root(second);
        // By either way of making a table, in two root entries.
        let (a, b) = (VirtAddr::new(0x1000), VirtAddr::new(5 << 39));
        pt.set(&mut mem, a, PhysAddr::new(0x7000), user).unwrap();
        pt.map(&mut mem, b, PhysAddr::new(0x9000), 4096, user)
            .unwrap();
        for va in [a, b] {
            let seen = other.translate(&mut mem, va);
            assert!(seen.is_some());
            assert_eq!(seen, pt.translate(&mut mem, va));
        }
        assert_eq!(mem.frame(root)[300], 0);
        assert_eq!(mem.frame(second)[300], 0x1234);
        // Gone from both before the tables are used for something else.
        pt.clear(&mut mem, VirtAddr::ZERO, 1 << 47, |_, _| ());
        pt.free_tables(&mut mem, VirtAddr::ZERO, 1 << 47);
        assert_eq!(mem.frame(second)[0], 0);
        assert_eq!(mem.frame(second)[5], 0);
        assert_eq!(mem.frame(second)[300], 0x1234);
    }

    #[test]
    fn canonical_ranges() {
        use crate::aarch64::Aarch64;
        use crate::x86_64::X86_64;
        let top_user = VirtAddr::new(0x0000_ffff_ffff_f000);
        assert!(Aarch64::is_canonical(top_user));
        assert!(!X86_64::is_canonical(top_user));
        assert!(X86_64::is_canonical(VirtAddr::new(0x0000_7fff_ffff_f000)));
        assert!(Aarch64::is_canonical(VirtAddr::new(0xffff_0000_0000_0000)));
        assert!(!Aarch64::is_canonical(VirtAddr::new(0x0001_0000_0000_0000)));
        assert!(X86_64::is_canonical(VirtAddr::new(0xffff_8000_0000_0000)));
        assert!(!X86_64::is_canonical(VirtAddr::new(0xffff_0000_0000_0000)));
    }

    const LARGE: u64 = 2 << 20;

    /// Two 2 MiB user mappings side by side, and one small page after them.
    fn large_mappings<F: Format>() -> (VecMemory, PageTable<F>, VirtAddr) {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<F>::new(&mut mem, PageSize::Size2M).unwrap();
        let user = Attrs {
            write: true,
            exec: false,
            user: true,
            global: false,
            cache: Cache::WriteBack,
        };
        let va = VirtAddr::new(0x4000_0000);
        pt.map(&mut mem, va, PhysAddr::new(0x80_0000), 2 * LARGE, user)
            .unwrap();
        pt.map(
            &mut mem,
            va + 2 * LARGE,
            PhysAddr::new(0x1000),
            0x1000,
            user,
        )
        .unwrap();
        assert_eq!(pt.translate(&mut mem, va).unwrap().size, PageSize::Size2M);
        (mem, pt, va)
    }

    fn size_at<F: Format>(
        pt: &PageTable<F>,
        mem: &mut VecMemory,
        va: VirtAddr,
    ) -> Option<PageSize> {
        pt.translate(mem, va).map(|t| t.size)
    }

    fn clears_large<F: Format>() {
        // Covered whole: every page reported, nothing demoted.
        let (mut mem, mut pt, va) = large_mappings::<F>();
        let used = pt.frames_used(&mut mem);
        let mut gone = Vec::new();
        pt.clear(&mut mem, va, LARGE, |v, pa| gone.push((v.get(), pa.get())));
        assert_eq!(gone.len(), 512);
        assert_eq!(
            gone[511],
            (va.get() + LARGE - 0x1000, 0x80_0000 + LARGE - 0x1000)
        );
        assert_eq!(size_at(&pt, &mut mem, va), None);
        assert_eq!(size_at(&pt, &mut mem, va + LARGE), Some(PageSize::Size2M));
        assert_eq!(pt.frames_used(&mut mem), used);
        assert!(mem.broken.is_empty());

        // Covered in part, across the two: both demoted.
        let (mut mem, mut pt, va) = large_mappings::<F>();
        let mut gone = Vec::new();
        pt.clear(&mut mem, va + LARGE - 0x2000, 0x4000, |v, pa| {
            gone.push((v.get(), pa.get()));
        });
        assert_eq!(gone.len(), 4);
        assert_eq!(
            gone[0],
            (va.get() + LARGE - 0x2000, 0x80_0000 + LARGE - 0x2000)
        );
        let t = pt.translate(&mut mem, va + 0x5000).unwrap();
        let size = if F::RUNS {
            PageSize::Size64K
        } else {
            PageSize::Size4K
        };
        assert_eq!((t.pa.get(), t.size), (0x80_5000, size));
        assert!(t.attrs.write && t.attrs.user);
        assert_eq!(pt.resident(&mut mem, va, 3 * LARGE), 2 * 512 - 4 + 1);
        // Each large leaf, and the run in it that the range cuts.
        let broken = match (F::BREAK_BEFORE_MAKE, F::RUNS) {
            (true, true) => 2 + 2 * RUN,
            (true, false) => 2,
            _ => 0,
        };
        assert_eq!(mem.broken.len(), broken);

        // No frame to demote with: the whole mapping goes, all reported.
        let (mut mem, mut pt, va) = large_mappings::<F>();
        mem.limit = Some(mem.frames.len());
        let mut gone = Vec::new();
        pt.clear(&mut mem, va + 0x3000, 0x1000, |v, _| gone.push(v.get()));
        assert_eq!(gone.len(), 512);
        assert_eq!(size_at(&pt, &mut mem, va), None);
        assert_eq!(size_at(&pt, &mut mem, va + LARGE), Some(PageSize::Size2M));
    }

    fn protects_large<F: Format>() {
        let ro = |a| Attrs { write: false, ..a };
        // Covered whole: one change, still large.
        let (mut mem, mut pt, va) = large_mappings::<F>();
        let mut changed = Vec::new();
        pt.protect(
            &mut mem,
            va,
            2 * LARGE,
            ro,
            |v| changed.push(v.get()),
            |_, _| panic!("nothing to remove"),
        );
        assert_eq!(changed, [va.get(), va.get() + LARGE]);
        let t = pt.translate(&mut mem, va + 0x1234).unwrap();
        assert_eq!(
            (t.size, t.attrs.write, t.pa.get()),
            (PageSize::Size2M, false, 0x80_1234)
        );

        // Covered in part with nothing to change: left large.
        pt.protect(
            &mut mem,
            va + 0x1000,
            0x1000,
            ro,
            |_| panic!("no change"),
            |_, _| panic!("nothing to remove"),
        );
        assert_eq!(size_at(&pt, &mut mem, va), Some(PageSize::Size2M));

        // Covered in part: demoted, only the range changed.
        let (mut mem, mut pt, va) = large_mappings::<F>();
        let mut changed = Vec::new();
        pt.protect(
            &mut mem,
            va + 0x1000,
            0x2000,
            ro,
            |v| changed.push(v.get()),
            |_, _| panic!("nothing to remove"),
        );
        assert_eq!(changed, [va.get() + 0x1000, va.get() + 0x2000]);
        for (page, write) in [(0, true), (1, false), (2, false), (3, true)] {
            let t = pt.translate(&mut mem, va + page * 0x1000).unwrap();
            assert_eq!((t.size, t.attrs.write), (PageSize::Size4K, write));
        }

        // No frame: removed whole.
        let (mut mem, mut pt, va) = large_mappings::<F>();
        mem.limit = Some(mem.frames.len());
        let (mut changed, mut gone) = (0, 0);
        pt.protect(
            &mut mem,
            va + 0x1000,
            0x1000,
            ro,
            |_| changed += 1,
            |_, _| gone += 1,
        );
        assert_eq!((changed, gone), (512, 512));
        assert_eq!(size_at(&pt, &mut mem, va), None);
    }

    fn ages_and_sets_large<F: Format>() {
        let (mut mem, mut pt, va) = large_mappings::<F>();
        let picked = ((va.get() >> 21) ^ (pt.root().get() >> 12)) % 512;
        let other = va + ((picked + 1) % 512) * 0x1000;
        // Asked about another page: read, and the shared bit stays.
        for _ in 0..2 {
            let mut seen = Vec::new();
            pt.age(&mut mem, other, 0x1000, |v, pa, r| {
                seen.push((v, pa.get(), r))
            });
            assert_eq!(seen, [(other, 0x80_0000 + (other.get() - va.get()), true)]);
        }
        // About the one picked: cleared, for all of them; still large.
        for want in [true, false] {
            let mut seen = Vec::new();
            pt.age(&mut mem, va + picked * 0x1000, 0x1000, |_, _, r| {
                seen.push(r)
            });
            assert_eq!(seen, [want]);
        }
        let mut seen = Vec::new();
        pt.age(&mut mem, other, 0x1000, |_, _, r| seen.push(r));
        assert_eq!(seen, [false]);
        assert_eq!(size_at(&pt, &mut mem, va), Some(PageSize::Size2M));

        // Setting one page demotes; the others map as before, still
        // unreferenced.
        let user = pt.translate(&mut mem, va).unwrap().attrs;
        let old = pt
            .set(&mut mem, va + 0x7000, PhysAddr::new(0x55_5000), user)
            .unwrap()
            .unwrap();
        assert_eq!(
            (old.pa.get(), old.size),
            (
                0x80_7000,
                if F::RUNS {
                    PageSize::Size64K
                } else {
                    PageSize::Size4K
                }
            )
        );
        assert_eq!(
            pt.translate(&mut mem, va + 0x8000).unwrap().pa.get(),
            0x80_8000
        );
        let mut seen = Vec::new();
        pt.age(&mut mem, va + 0x8000, 0x1000, |_, _, r| seen.push(r));
        assert_eq!(seen, [false]);

        // With no frame, `set` fails and leaves the mapping.
        let (mut mem, mut pt, va) = large_mappings::<F>();
        mem.limit = Some(mem.frames.len());
        assert_eq!(
            pt.set(&mut mem, va, PhysAddr::new(0x1000), user),
            Err(MapError::OutOfMemory)
        );
        assert_eq!(size_at(&pt, &mut mem, va), Some(PageSize::Size2M));
    }

    /// The kernel's 2 MiB leaves are not changed in part, or at all.
    fn kernel_large_stays<F: Format>() {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<F>::new(&mut mem, PageSize::Size2M).unwrap();
        let va = kernel_start::<F>() + 0x20_0000;
        pt.map(
            &mut mem,
            va,
            PhysAddr::new(0x80_0000),
            LARGE,
            Attrs::KERNEL_RW,
        )
        .unwrap();
        assert_eq!(
            pt.set(
                &mut mem,
                va + 0x1000,
                PhysAddr::new(0x1000),
                Attrs::KERNEL_RW
            ),
            Err(MapError::AlreadyMapped(va + 0x1000))
        );
        pt.clear(&mut mem, va, 0x1000, |_, _| panic!("left alone"));
        pt.protect(
            &mut mem,
            va,
            LARGE,
            |a| Attrs { write: false, ..a },
            |_| panic!("left alone"),
            |_, _| panic!("left alone"),
        );
        let t = pt.translate(&mut mem, va).unwrap();
        assert_eq!((t.size, t.attrs), (PageSize::Size2M, Attrs::KERNEL_RW));
        assert!(mem.broken.is_empty());
    }

    /// Part of the direct map changes its cache type: the large leaves over
    /// it are split down to it, and everything around it maps as before.
    fn retypes<F: Format>() {
        const GIB: u64 = 1 << 30;
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<F>::new(&mut mem, PageSize::Size1G).unwrap();
        let va = kernel_start::<F>();
        pt.map(&mut mem, va, PhysAddr::ZERO, 2 * GIB, Attrs::KERNEL_RW)
            .unwrap();
        let block = va + 5 * LARGE;
        let split_all = |pt: &mut PageTable<F>, mem: &mut VecMemory, at, len| {
            let mut n = 0;
            while let Some(s) = pt.next_split(mem, at, len).unwrap() {
                pt.link(mem, s);
                n += 1;
            }
            n
        };
        assert_eq!(
            pt.retype(&mut mem, block, LARGE, Cache::WriteCombining),
            Err(RetypeError::LargePage(block))
        );
        // One split makes 2 MiB leaves; a whole one needs no other.
        assert_eq!(split_all(&mut pt, &mut mem, block, LARGE), 1);
        pt.retype(&mut mem, block, LARGE, Cache::WriteCombining)
            .unwrap();
        assert_eq!(mem.broken.is_empty(), !F::BREAK_BEFORE_MAKE);
        let look = |pt: &PageTable<F>, mem: &mut VecMemory, at: VirtAddr| {
            let t = pt.translate(mem, at).unwrap();
            assert_eq!(t.pa.get(), at.get() - va.get());
            assert_eq!(
                Attrs {
                    cache: Cache::WriteBack,
                    ..t.attrs
                },
                Attrs::KERNEL_RW
            );
            (t.size, t.attrs.cache)
        };
        use Cache::{WriteBack, WriteCombining};
        use PageSize::{Size1G, Size2M, Size4K};
        assert_eq!(look(&pt, &mut mem, block), (Size2M, WriteCombining));
        assert_eq!(
            look(&pt, &mut mem, block + 0x1000),
            (Size2M, WriteCombining)
        );
        assert_eq!(look(&pt, &mut mem, block - 0x1000), (Size2M, WriteBack));
        assert_eq!(look(&pt, &mut mem, block + LARGE), (Size2M, WriteBack));
        assert_eq!(look(&pt, &mut mem, va + GIB), (Size1G, WriteBack));
        // A single page inside another block.
        let page = va + 9 * LARGE + 0x3000;
        assert_eq!(split_all(&mut pt, &mut mem, page, 0x1000), 1);
        pt.retype(&mut mem, page, 0x1000, WriteCombining).unwrap();
        assert_eq!(look(&pt, &mut mem, page), (Size4K, WriteCombining));
        assert_eq!(look(&pt, &mut mem, page + 0x1000), (Size4K, WriteBack));
        // A page of a gigabyte not split yet takes both splits.
        assert_eq!(split_all(&mut pt, &mut mem, va + GIB, 0x1000), 2);
        // And back.
        pt.retype(&mut mem, block, LARGE, WriteBack).unwrap();
        assert_eq!(look(&pt, &mut mem, block), (Size2M, WriteBack));
        // No frame: said, with the leaf as it was.
        pt.map(
            &mut mem,
            va + 4 * GIB,
            PhysAddr::new(4 * GIB),
            GIB,
            Attrs::KERNEL_RW,
        )
        .unwrap();
        mem.limit = Some(0);
        assert_eq!(
            pt.next_split(&mut mem, va + 4 * GIB, LARGE),
            Err(RetypeError::OutOfMemory)
        );
        assert_eq!(look(&pt, &mut mem, va + 4 * GIB), (Size1G, WriteBack));
        assert_eq!(
            pt.next_split(&mut mem, va + 3 * GIB, LARGE),
            Err(RetypeError::NotMapped(va + 3 * GIB))
        );
    }

    #[test]
    fn retyping_every_format() {
        retypes::<x86_64::X86_64>();
        retypes::<aarch64::Aarch64>();
        retypes::<crate::riscv64::Sv39>();
        retypes::<crate::riscv64::Sv48>();
    }

    /// 512 user pages from `va`, frames from `pa`, in their own table.
    fn filled<F: Format>(pa: u64) -> (VecMemory, PageTable<F>, VirtAddr, Attrs) {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<F>::new(&mut mem, PageSize::Size4K).unwrap();
        let user = Attrs {
            write: true,
            exec: false,
            user: true,
            global: false,
            cache: Cache::WriteBack,
        };
        let va = VirtAddr::new(0x4000_0000);
        for n in 0..ENTRIES as u64 {
            pt.set(&mut mem, va + n * 4096, PhysAddr::new(pa + n * 4096), user)
                .unwrap();
        }
        (mem, pt, va, user)
    }

    fn promotes<F: Format>() {
        let (mut mem, mut pt, va, user) = filled::<F>(0x80_0000);
        let table = pt.promote(&mut mem, va + 0x5000).expect("alike");
        pt.set_aside(&mut mem, table);
        let t = pt.translate(&mut mem, va + 0x1234).unwrap();
        assert_eq!(
            (t.size, t.pa, t.attrs),
            (PageSize::Size2M, PhysAddr::new(0x80_1234), user)
        );
        let broken = if F::BREAK_BEFORE_MAKE { ENTRIES } else { 0 };
        assert_eq!(mem.broken.len(), broken);
        assert_eq!(
            pt.promote(&mut mem, va),
            Err(Declined::NotFilled),
            "already large"
        );
        // A page replaced takes it apart into the table set aside, with no
        // frame to be had.
        mem.limit = Some(mem.frames.len());
        let old = pt
            .set(&mut mem, va + 0x3000, PhysAddr::new(0x9000), user)
            .unwrap()
            .unwrap();
        assert_eq!(old.pa, PhysAddr::new(0x80_3000));
        let t = pt.translate(&mut mem, va + 0x4000).unwrap();
        assert_eq!((t.size, t.pa), (PageSize::Size4K, PhysAddr::new(0x80_4000)));
        assert_eq!(pt.aside, None);
        assert_eq!(
            pt.promote(&mut mem, va),
            Err(Declined::Unlike),
            "one page elsewhere"
        );

        // A mapping removed whole, or with its space, lets the table go.
        for whole in [true, false] {
            let (mut mem, mut pt, va, _) = filled::<F>(0x80_0000);
            let table = pt.promote(&mut mem, va).unwrap();
            pt.set_aside(&mut mem, table);
            if whole {
                let mut n = 0;
                pt.clear(&mut mem, va, LARGE, |_, _| n += 1);
                assert_eq!((n, mem.freed, pt.aside), (ENTRIES, 1, None));
            }
            pt.free_tables(&mut mem, va, LARGE);
            assert_eq!(pt.aside, None);
            assert_eq!(mem.freed, mem.frames.len() - 1, "all but the root");
        }
    }

    fn promotes_only_what_is_alike<F: Format>() {
        // Frames not aligned to 2 MiB.
        let (mut mem, mut pt, va, _) = filled::<F>(0x80_1000);
        assert_eq!(pt.promote(&mut mem, va), Err(Declined::Unlike));
        // One read-only, one missing, one elsewhere: the first, a middle
        // and the last.
        for at in [0, 7, ENTRIES as u64 - 1] {
            let (mut mem, mut pt, va, user) = filled::<F>(0x80_0000);
            let page = va + at * 4096;
            let pa = PhysAddr::new(0x80_0000 + at * 4096);
            let read_only = Attrs {
                write: false,
                ..user
            };
            pt.set(&mut mem, page, pa, read_only).unwrap();
            assert_eq!(pt.promote(&mut mem, va), Err(Declined::Unlike));
            pt.set(&mut mem, page, PhysAddr::new(0x1000), user).unwrap();
            assert_eq!(pt.promote(&mut mem, va), Err(Declined::Unlike));
            pt.clear(&mut mem, page, 4096, |_, _| {});
            assert_eq!(pt.promote(&mut mem, va), Err(Declined::NotFilled));
            pt.set(&mut mem, page, pa, user).unwrap();
            assert!(pt.promote(&mut mem, va).is_ok());
        }
        // Nothing there at all.
        let (mut mem, mut pt, va, _) = filled::<F>(0x80_0000);
        assert_eq!(pt.promote(&mut mem, va + LARGE), Err(Declined::NotFilled));
    }

    /// A table's large leaves, copied to another table, map the same.
    fn copies_large<F: Format>() {
        let (mut mem, mut pt, va, user) = filled::<F>(0x80_0000);
        let table = pt.promote(&mut mem, va).unwrap();
        pt.set_aside(&mut mem, table);
        let mut found = Vec::new();
        pt.large_leaves(&mut mem, va, 4 << 20, &mut |v, p, a| found.push((v, p, a)));
        assert_eq!(found, [(va, PhysAddr::new(0x80_0000), user)]);
        let mut other = PageTable::<F>::new(&mut mem, PageSize::Size4K).unwrap();
        let (v, p, a) = found[0];
        other.set_large(&mut mem, v, p, a).unwrap();
        let t = other.translate(&mut mem, va + 0x1234).unwrap();
        assert_eq!((t.size, t.pa), (PageSize::Size2M, PhysAddr::new(0x80_1234)));
        assert_eq!(
            other.set_large(&mut mem, v, p, a),
            Err(MapError::AlreadyMapped(va))
        );
        assert_eq!(
            other.set_large(&mut mem, va + 0x1000, p, a),
            Err(MapError::Misaligned)
        );
        let mut none = 0;
        PageTable::<F>::new(&mut mem, PageSize::Size4K)
            .unwrap()
            .large_leaves(&mut mem, va, 4 << 20, &mut |_, _, _| none += 1);
        assert_eq!(none, 0);
    }

    #[test]
    fn large_leaves_are_copied_every_format() {
        copies_large::<crate::x86_64::X86_64>();
        copies_large::<crate::aarch64::Aarch64>();
        copies_large::<crate::riscv64::Sv39>();
        copies_large::<crate::riscv64::Sv48>();
    }

    /// The runs of the aarch64 format, 2 MiB of small leaves at a time.
    mod runs {
        use super::*;
        use crate::aarch64::Aarch64;

        const RUN_BYTES: u64 = 16 * 4096;

        /// Everything the MMU may assume of a run holds in every table.
        fn check(mem: &mut VecMemory, pt: &PageTable<Aarch64>, va: VirtAddr) {
            let Some((table, _, Level(1))) = pt.leaf_at(mem, va) else {
                return;
            };
            for run in mem.frame(table).as_chunks::<RUN>().0 {
                if !run.iter().any(|&e| Aarch64::in_run(e)) {
                    continue;
                }
                assert!(PageTable::<Aarch64>::fit_for_run(run[0]));
                assert!(Aarch64::address(run[0], Level(1)).is_aligned(RUN_BYTES));
                for (n, &e) in (0u64..).zip(run) {
                    assert_eq!(e, run[0] + n * 4096, "entry {n} unlike the first");
                }
            }
        }

        fn sizes(mem: &mut VecMemory, pt: &PageTable<Aarch64>, va: VirtAddr) -> (u32, u32) {
            let mut n = (0, 0);
            for page in 0..ENTRIES as u64 {
                match pt.translate(mem, va + page * 4096) {
                    Some(t) if t.size == PageSize::Size64K => n.1 += 1,
                    Some(_) => n.0 += 1,
                    None => {}
                }
            }
            n
        }

        #[test]
        fn a_filled_run_becomes_one_and_comes_apart() {
            let (mut mem, mut pt, va, user) = filled::<Aarch64>(0x80_0000);
            assert_eq!(pt.promote_run(&mut mem, va + 0x1_5000), Ok(()));
            assert_eq!(
                mem.broken,
                (16..32).map(|n| va.get() + n * 4096).collect::<Vec<_>>()
            );
            assert_eq!(
                pt.promote_run(&mut mem, va + 0x1_0000),
                Err(Declined::NotFilled),
                "already one"
            );
            let t = pt.translate(&mut mem, va + 0x1_7123).unwrap();
            assert_eq!(
                (t.size, t.pa, t.attrs),
                (PageSize::Size64K, PhysAddr::new(0x81_7123), user)
            );
            assert_eq!(sizes(&mut mem, &pt, va), (496, 16));
            check(&mut mem, &pt, va);
            // One page replaced: the others are what they were.
            mem.broken.clear();
            let old = pt
                .set(&mut mem, va + 0x1_3000, PhysAddr::new(0x9000), user)
                .unwrap()
                .unwrap();
            assert_eq!(
                (old.pa, old.size),
                (PhysAddr::new(0x81_3000), PageSize::Size64K)
            );
            assert!(!old.may_linger(), "flushed with the run");
            assert_eq!(mem.broken.len(), RUN);
            let t = pt.translate(&mut mem, va + 0x1_3000).unwrap();
            assert_eq!((t.pa, t.size), (PhysAddr::new(0x9000), PageSize::Size4K));
            assert_eq!(sizes(&mut mem, &pt, va), (512, 0));
            let t = pt.translate(&mut mem, va + 0x1_4000).unwrap();
            assert_eq!(t.pa, PhysAddr::new(0x81_4000));
            assert_eq!(
                pt.promote_run(&mut mem, va + 0x1_0000),
                Err(Declined::Unlike)
            );
        }

        #[test]
        fn only_what_is_alike_is_joined() {
            let ro = |a: Attrs| Attrs { write: false, ..a };
            // Frames that do not begin at 64 KiB.
            let (mut mem, mut pt, va, user) = filled::<Aarch64>(0x80_1000);
            assert_eq!(pt.promote_run(&mut mem, va), Err(Declined::Unlike));
            // A hole, a page with other rights, and one not written yet.
            let (mut mem, mut pt, va, _) = filled::<Aarch64>(0x80_0000);
            pt.clear(&mut mem, va + 0xf000, 4096, |_, _| ());
            assert_eq!(pt.promote_run(&mut mem, va), Err(Declined::NotFilled));
            let pa = PhysAddr::new(0x80_f000);
            pt.set_for(&mut mem, va + 0xf000, pa, ro(user), Used::Read)
                .unwrap();
            assert_eq!(pt.promote_run(&mut mem, va), Err(Declined::Unlike));
            pt.set_for(&mut mem, va + 0xf000, pa, user, Used::Read)
                .unwrap();
            assert_eq!(pt.promote_run(&mut mem, va), Err(Declined::Unlike));
            assert!(pt.mark_written(&mut mem, va + 0xf000));
            assert_eq!(pt.promote_run(&mut mem, va), Ok(()));
            // All read and none written: no run, or the first write would
            // count for all.
            for n in 16..32 {
                let pa = PhysAddr::new(0x80_0000 + n * 4096);
                pt.set_for(&mut mem, va + n * 4096, pa, user, Used::Read)
                    .unwrap();
            }
            assert_eq!(
                pt.promote_run(&mut mem, va + 0x1_0000),
                Err(Declined::Unlike)
            );
            // The kernel's own, and memory that is not ordinary.
            for a in [
                Attrs::KERNEL_RW,
                Attrs {
                    cache: Cache::WriteCombining,
                    ..user
                },
            ] {
                for n in 32..48 {
                    pt.set(
                        &mut mem,
                        va + n * 4096,
                        PhysAddr::new(0x80_0000 + n * 4096),
                        a,
                    )
                    .unwrap();
                }
                assert_eq!(
                    pt.promote_run(&mut mem, va + 0x2_0000),
                    Err(Declined::Unlike)
                );
            }
            check(&mut mem, &pt, va);
        }

        #[test]
        fn absent_pages_alone_are_set_and_one_walk_does_for_a_table() {
            let mut mem = VecMemory::default();
            let mut pt = PageTable::<Aarch64>::new(&mut mem, PageSize::Size2M).unwrap();
            let user = Attrs {
                user: true,
                global: false,
                ..Attrs::KERNEL_RO
            };
            let (va, pa) = (VirtAddr::new(0x3f_e000), PhysAddr::new(0x123_0000));
            // A page there before, and a large mapping after.
            pt.set(&mut mem, va + 0x1000, PhysAddr::new(0x9000), user)
                .unwrap();
            let large = VirtAddr::new(0x60_0000);
            pt.map(&mut mem, large, PhysAddr::new(0x80_0000), 0x20_0000, user)
                .unwrap();
            let mut near = Near::default();
            let mut set = |mem: &mut VecMemory, va: VirtAddr| {
                pt.set_absent(mem, &mut near, va, pa, user, Used::Not)
            };
            let got = [0, 1, 2, 3, 2].map(|n| set(&mut mem, va + n * 4096));
            assert_eq!(got, [Ok(true), Ok(false), Ok(true), Ok(true), Ok(false)]);
            assert_eq!(set(&mut mem, large + 0x5000), Ok(false));
            assert_eq!(set(&mut mem, va + 0x800), Err(MapError::Misaligned));
            let at = |mem: &mut VecMemory, va| pt.translate(mem, va).map(|t| (t.pa.get(), t.size));
            let small = |pa| Some((pa, PageSize::Size4K));
            assert_eq!(at(&mut mem, va), small(0x123_0000));
            assert_eq!(at(&mut mem, va + 0x1000), small(0x9000));
            assert_eq!(at(&mut mem, va + 0x3000), small(0x123_0000));
            assert_eq!(at(&mut mem, large), Some((0x80_0000, PageSize::Size2M)));
        }

        #[test]
        fn a_whole_run_is_mapped_where_there_is_nothing() {
            let mut mem = VecMemory::default();
            let mut pt = PageTable::<Aarch64>::new(&mut mem, PageSize::Size2M).unwrap();
            let (va, pa) = (VirtAddr::new(0x40_0000), PhysAddr::new(0x123_0000));
            let user = Attrs {
                user: true,
                global: false,
                ..Attrs::KERNEL_RO
            };
            assert_eq!(pt.set_run_for(&mut mem, va, pa, user, Used::Not), Ok(true));
            assert_eq!(sizes(&mut mem, &pt, va), (0, 16));
            assert_eq!(pt.set_run_for(&mut mem, va, pa, user, Used::Not), Ok(false));
            assert_eq!(
                pt.set_run_for(&mut mem, va + 0x1000, pa, user, Used::Not),
                Ok(false)
            );
            let rw = Attrs {
                write: true,
                ..user
            };
            let next = va + RUN_BYTES;
            assert_eq!(
                pt.set_run_for(&mut mem, next, pa, rw, Used::Read),
                Ok(false)
            );
            assert_eq!(
                pt.set_run_for(&mut mem, next, pa, rw, Used::Written),
                Ok(true)
            );
            check(&mut mem, &pt, va);
            assert!(mem.broken.is_empty(), "nothing was there to break");
            // A format without them maps none.
            let mut mem = VecMemory::default();
            let mut pt =
                PageTable::<crate::x86_64::X86_64>::new(&mut mem, PageSize::Size2M).unwrap();
            assert_eq!(pt.set_run_for(&mut mem, va, pa, user, Used::Not), Ok(false));
            assert_eq!(pt.promote_run(&mut mem, va), Err(Declined::NotFilled));
        }

        #[test]
        fn a_large_leaf_comes_apart_into_runs() {
            let (mut mem, mut pt, va, user) = filled::<Aarch64>(0x80_0000);
            let table = pt.promote(&mut mem, va).unwrap();
            pt.set_aside(&mut mem, table);
            let mut gone = Vec::new();
            pt.clear(&mut mem, va + 0x1_1000, 0x1000, |v, _| gone.push(v));
            assert_eq!(gone, [va + 0x1_1000]);
            assert_eq!(sizes(&mut mem, &pt, va), (15, 496));
            check(&mut mem, &pt, va);
            // Filled again, it is large again, runs or not.
            pt.set(&mut mem, va + 0x1_1000, PhysAddr::new(0x81_1000), user)
                .unwrap();
            assert!(pt.promote(&mut mem, va).is_ok());
        }

        /// Every operation on every range near a run's edges, against a
        /// plain list of what each page should be.
        #[test]
        fn ranges_do_what_they_do_to_small_leaves() {
            let ro = |a: Attrs| Attrs { write: false, ..a };
            for from in [0, 1, 15, 16, 17, 31] {
                for pages in [1, 2, 15, 16, 17, 32, 40] {
                    for op in 0..4 {
                        let (mut mem, mut pt, va, user) = filled::<Aarch64>(0x80_0000);
                        for r in 0..32 {
                            pt.promote_run(&mut mem, va + r * RUN_BYTES).unwrap();
                        }
                        let inside = |n: u64| (from..from + pages).contains(&n);
                        let (at, len) = (va + from * 4096, pages * 4096);
                        let mut told = Vec::new();
                        match op {
                            0 => pt.clear(&mut mem, at, len, |v, pa| {
                                assert_eq!(pa.get() - 0x80_0000, v.get() - va.get());
                                told.push(v);
                            }),
                            1 => {
                                pt.protect(&mut mem, at, len, ro, |v| told.push(v), |_, _| panic!())
                            }
                            2 => pt.age(&mut mem, at, len, |v, pa, _| {
                                assert_eq!(pa.get() - 0x80_0000, v.get() - va.get());
                                told.push(v);
                            }),
                            _ => {
                                pt.protect(&mut mem, at, len, |a| a, |_| panic!(), |_, _| panic!())
                            }
                        }
                        if op != 3 {
                            let want: Vec<_> =
                                (from..from + pages).map(|n| va + n * 4096).collect();
                            assert_eq!(told, want, "op {op}, {pages} pages from {from}");
                        }
                        check(&mut mem, &pt, va);
                        for n in 0..ENTRIES as u64 {
                            let t = pt.translate(&mut mem, va + n * 4096);
                            if op == 0 && inside(n) {
                                assert!(t.is_none());
                                continue;
                            }
                            let t = t.unwrap();
                            assert_eq!(t.pa, PhysAddr::new(0x80_0000 + n * 4096));
                            let a = if op == 1 && inside(n) { ro(user) } else { user };
                            assert_eq!(t.attrs, a, "op {op}, page {n}");
                            // Only the runs cut by the range came apart.
                            let first = n / 16 * 16;
                            let cut = op < 2
                                && (first..first + 16).any(inside)
                                && !(first..first + 16).all(inside);
                            assert_eq!(t.size == PageSize::Size4K, cut, "op {op}, page {n}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn promotion_every_format() {
        promotes::<crate::x86_64::X86_64>();
        promotes::<crate::aarch64::Aarch64>();
        promotes::<crate::riscv64::Sv39>();
        promotes::<crate::riscv64::Sv48>();
        promotes_only_what_is_alike::<crate::x86_64::X86_64>();
        promotes_only_what_is_alike::<crate::aarch64::Aarch64>();
        promotes_only_what_is_alike::<crate::riscv64::Sv39>();
        promotes_only_what_is_alike::<crate::riscv64::Sv48>();
    }

    #[test]
    fn large_user_mappings_every_format() {
        kernel_large_stays::<crate::x86_64::X86_64>();
        kernel_large_stays::<crate::aarch64::Aarch64>();
        kernel_large_stays::<crate::riscv64::Sv39>();
        kernel_large_stays::<crate::riscv64::Sv48>();
        clears_large::<crate::x86_64::X86_64>();
        clears_large::<crate::aarch64::Aarch64>();
        clears_large::<crate::riscv64::Sv39>();
        clears_large::<crate::riscv64::Sv48>();
        protects_large::<crate::x86_64::X86_64>();
        protects_large::<crate::aarch64::Aarch64>();
        protects_large::<crate::riscv64::Sv39>();
        protects_large::<crate::riscv64::Sv48>();
        ages_and_sets_large::<crate::x86_64::X86_64>();
        ages_and_sets_large::<crate::aarch64::Aarch64>();
        ages_and_sets_large::<crate::riscv64::Sv39>();
        ages_and_sets_large::<crate::riscv64::Sv48>();
    }

    #[test]
    fn user_tables_every_format() {
        user_tables::<crate::x86_64::X86_64>();
        user_tables::<crate::aarch64::Aarch64>();
        user_tables::<crate::riscv64::Sv39>();
        user_tables::<crate::riscv64::Sv48>();
    }

    fn unmaps<F: Format>() {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<F>::new(&mut mem, PageSize::Size1G).unwrap();
        let va = kernel_start::<F>() + F::root().span() * 128;
        pt.map(
            &mut mem,
            va,
            PhysAddr::new(0x10_0000),
            0x3000,
            Attrs::KERNEL_RW,
        )
        .unwrap();
        let mut freed = Vec::new();
        pt.unmap(&mut mem, va + 0x1000, 0x2000, |pa| freed.push(pa.get()))
            .unwrap();
        assert_eq!(freed, [0x10_1000, 0x10_2000]);
        assert!(pt.translate(&mut mem, va).is_some());
        assert_eq!(pt.translate(&mut mem, va + 0x1000), None);
        assert_eq!(
            pt.unmap(&mut mem, va + 0x1000, 0x1000, |_| {}),
            Err(UnmapError::NotMapped(va + 0x1000))
        );
        // Remapping the freed range works.
        pt.map(
            &mut mem,
            va + 0x1000,
            PhysAddr::new(0x20_0000),
            0x1000,
            Attrs::KERNEL_RW,
        )
        .unwrap();
        let big = kernel_start::<F>();
        pt.map(&mut mem, big, PhysAddr::ZERO, 2 << 20, Attrs::KERNEL_RW)
            .unwrap();
        assert_eq!(
            pt.unmap(&mut mem, big, 0x1000, |_| {}),
            Err(UnmapError::LargePage(big))
        );
    }

    /// What `map` makes of a device's registers, `unmap` takes back, with
    /// the 2 MiB leaves in the middle; part of one it leaves alone.
    #[test]
    fn unmaps_a_range_with_large_leaves_inside() {
        for max in [PageSize::Size4K, PageSize::Size2M, PageSize::Size1G] {
            let mut mem = VecMemory::default();
            let mut pt = PageTable::<crate::aarch64::Aarch64>::new(&mut mem, max).unwrap();
            let start = VirtAddr::new(0xffff_c000_0d41_0000);
            let (pa, len) = (0x1501_0000, 0x48_0000);
            pt.map(&mut mem, start, PhysAddr::new(pa), len, Attrs::KERNEL_RW)
                .unwrap();
            let large = start + 0x1f_0000;
            if max != PageSize::Size4K {
                assert_eq!(
                    pt.unmap(&mut mem, large, 0x1000, |_| {}),
                    Err(UnmapError::LargePage(large))
                );
            }
            let mut freed = Vec::new();
            pt.unmap(&mut mem, start, len, |p| freed.push(p.get()))
                .unwrap();
            assert!(freed.iter().copied().eq((pa..pa + len).step_by(4096)));
            for at in (0..len).step_by(4096) {
                assert_eq!(pt.translate(&mut mem, start + at), None);
            }
            // The addresses serve again, also where the tables of small leaves
            // are and large ones would fit now.
            pt.map(
                &mut mem,
                start,
                PhysAddr::new(pa + 0x1000),
                len,
                Attrs::KERNEL_RW,
            )
            .unwrap();
            pt.unmap(&mut mem, start, len, |_| {}).unwrap();
            pt.map(&mut mem, start, PhysAddr::new(pa), len, Attrs::KERNEL_RW)
                .unwrap();
            for at in (0..len).step_by(4096) {
                let t = pt.translate(&mut mem, start + at).unwrap();
                assert_eq!(t.pa, PhysAddr::new(pa + at));
            }
            // What is mapped still is not mapped over.
            assert!(matches!(
                pt.map(&mut mem, large, PhysAddr::new(0), 2 << 20, Attrs::KERNEL_RW),
                Err(MapError::AlreadyMapped(_))
            ));
        }
    }

    #[test]
    fn populates_root_entries() {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<crate::x86_64::X86_64>::new(&mut mem, PageSize::Size4K).unwrap();
        let va = VirtAddr::new(0xffff_c000_0000_0000);
        pt.populate_root(&mut mem, va, 3 << 39).unwrap();
        assert_eq!(pt.frames_used(&mut mem), 4);
        // Idempotent, and mappings land in the populated tables.
        pt.populate_root(&mut mem, va, 3 << 39).unwrap();
        pt.map(
            &mut mem,
            va,
            PhysAddr::new(0x1000),
            0x1000,
            Attrs::KERNEL_RW,
        )
        .unwrap();
        assert_eq!(pt.frames_used(&mut mem), 6);
    }

    #[test]
    fn unmap_every_format() {
        unmaps::<crate::x86_64::X86_64>();
        unmaps::<crate::aarch64::Aarch64>();
        unmaps::<crate::riscv64::Sv39>();
        unmaps::<crate::riscv64::Sv48>();
    }

    fn exercise<F: Format>() {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<F>::new(&mut mem, PageSize::Size1G).unwrap();

        // 4 KiB head, 2 MiB middle, 4 KiB tail.
        let va = VirtAddr::new(0xffff_ffff_801f_f000);
        let pa = PhysAddr::new(0x41ff_f000);
        let len = 0x1000 + (2 << 20) + 0x3000;
        pt.map(&mut mem, va, pa, len, Attrs::KERNEL_RX).unwrap();
        let t = pt.translate(&mut mem, va + 0x123).unwrap();
        assert_eq!(t.pa, pa + 0x123);
        assert_eq!(t.size, PageSize::Size4K);
        assert_eq!(t.attrs, Attrs::KERNEL_RX);
        let t = pt.translate(&mut mem, va + 0x1000 + 0x1_2345).unwrap();
        assert_eq!(t.size, PageSize::Size2M);
        assert_eq!(t.pa, pa + 0x1000 + 0x1_2345);
        assert_eq!(
            pt.translate(&mut mem, va + len - 1).unwrap().pa,
            pa + len - 1
        );
        assert_eq!(pt.translate(&mut mem, va + len), None);

        // 1 GiB leaves for an aligned DMAP-style range.
        let dmap = kernel_start::<F>();
        pt.map(&mut mem, dmap, PhysAddr::ZERO, 4 << 30, Attrs::KERNEL_RW)
            .unwrap();
        let t = pt.translate(&mut mem, dmap + (3 << 30) + 5).unwrap();
        assert_eq!(t.size, PageSize::Size1G);
        assert_eq!(t.pa, PhysAddr::new((3 << 30) + 5));
        assert_eq!(t.attrs, Attrs::KERNEL_RW);

        // Every memory type and permission round-trips.
        for (i, attrs) in [
            Attrs::KERNEL_RO,
            Attrs::DEVICE,
            Attrs::FRAMEBUFFER,
            Attrs::IDENTITY,
            Attrs {
                write: true,
                exec: false,
                user: true,
                global: false,
                cache: Cache::WriteBack,
            },
            Attrs {
                write: false,
                exec: true,
                user: true,
                global: false,
                cache: Cache::WriteBack,
            },
        ]
        .into_iter()
        .enumerate()
        {
            let v = VirtAddr::new(0x10_0000 + i as u64 * 0x1000);
            pt.map(&mut mem, v, PhysAddr::new(0x5000), 0x1000, attrs)
                .unwrap();
            assert_eq!(pt.translate(&mut mem, v).unwrap().attrs, attrs);
        }

        // Overlaps are refused, at a leaf and under a large leaf.
        assert_eq!(
            pt.map(&mut mem, va, pa, 0x1000, Attrs::KERNEL_RO),
            Err(MapError::AlreadyMapped(va))
        );
        assert!(matches!(
            pt.map(&mut mem, dmap + 0x1000, pa, 0x1000, Attrs::KERNEL_RO),
            Err(MapError::AlreadyMapped(_))
        ));
        // Bad input.
        assert_eq!(
            pt.map(&mut mem, va + 1, pa, 0x1000, Attrs::KERNEL_RO),
            Err(MapError::Misaligned)
        );
        // Outside every format's halves.
        let hole = VirtAddr::new(0x0001_0000_0000_0000);
        assert_eq!(
            pt.map(&mut mem, hole, pa, 0x1000, Attrs::KERNEL_RO),
            Err(MapError::BadAddress(hole))
        );
        let below = VirtAddr::new(user_end::<F>() - 0x1000);
        assert_eq!(
            pt.map(&mut mem, below, pa, 0x2000, Attrs::KERNEL_RO),
            Err(MapError::BadAddress(below))
        );
    }

    #[test]
    fn x86_64_tables() {
        exercise::<x86_64::X86_64>();
    }

    #[test]
    fn aarch64_and_riscv64_tables() {
        exercise::<aarch64::Aarch64>();
        exercise::<crate::riscv64::Sv39>();
        exercise::<crate::riscv64::Sv48>();
    }

    fn marks<F: Format>() {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<F>::new(&mut mem, PageSize::Size2M).unwrap();
        let user = Attrs {
            user: true,
            global: false,
            ..Attrs::KERNEL_RW
        };
        let read_only = |a| Attrs { write: false, ..a };
        let (va, pa) = (VirtAddr::new(0x4000_0000), PhysAddr::new(0x20_0000));
        let marks = |pt: &PageTable<F>, mem: &mut VecMemory, at| {
            let (t, m) = pt.lookup(mem, at).unwrap();
            (t.attrs.write, m.referenced, m.written)
        };

        // Mapped ahead, to be read, to be written.
        pt.set_for(&mut mem, va, pa, user, Used::Not).unwrap();
        assert_eq!(marks(&pt, &mut mem, va), (true, !F::MARKS, false));
        pt.set_for(&mut mem, va, pa, user, Used::Read).unwrap();
        assert_eq!(marks(&pt, &mut mem, va), (true, true, false));
        assert_eq!(pt.translate(&mut mem, va).unwrap().attrs, user);
        pt.age(&mut mem, va, 4096, |_, _, r| assert!(r));
        assert_eq!(marks(&pt, &mut mem, va), (true, false, false));
        assert!(pt.mark_written(&mut mem, va));
        assert!(!pt.mark_written(&mut mem, va), "once");
        assert_eq!(marks(&pt, &mut mem, va), (true, false, true));
        pt.set(&mut mem, va, pa, user).unwrap();
        assert_eq!(marks(&pt, &mut mem, va), (true, true, true));

        // One that may not be written is not marked, whatever it was before.
        for used in [Used::Read, Used::Written] {
            pt.set_for(&mut mem, va, pa, user, used).unwrap();
            pt.protect(&mut mem, va, 4096, read_only, |_| (), |_, _| ());
            assert_eq!(marks(&pt, &mut mem, va), (false, true, false));
            assert!(!pt.mark_written(&mut mem, va));
            assert_eq!(pt.translate(&mut mem, va).unwrap().attrs, read_only(user));
        }

        // One large leaf shares its marks: written if any page was. It comes
        // apart into pages marked alike.
        for written in [None, Some(7)] {
            for n in 0..512 {
                let used = if Some(n) == written {
                    Used::Written
                } else {
                    Used::Read
                };
                pt.set_for(&mut mem, va + n * 4096, pa + n * 4096, user, used)
                    .unwrap();
            }
            let table = pt.promote(&mut mem, va).unwrap();
            pt.set_aside(&mut mem, table);
            let was = written.is_some();
            assert_eq!(marks(&pt, &mut mem, va + 0x5000), (true, true, was));
            pt.protect(&mut mem, va, 4096, read_only, |_| (), |_, _| ());
            assert_eq!(marks(&pt, &mut mem, va), (false, true, false));
            assert_eq!(marks(&pt, &mut mem, va + 0x5000), (true, true, was));
        }
    }

    #[test]
    fn marks_every_format() {
        marks::<x86_64::X86_64>();
        marks::<aarch64::Aarch64>();
        marks::<crate::riscv64::Sv39>();
        marks::<crate::riscv64::Sv48>();
    }

    #[test]
    fn max_leaf_is_respected() {
        let mut mem = VecMemory::default();
        let mut pt = PageTable::<x86_64::X86_64>::new(&mut mem, PageSize::Size2M).unwrap();
        pt.map(
            &mut mem,
            VirtAddr::new(1 << 30),
            PhysAddr::new(1 << 30),
            1 << 30,
            Attrs::KERNEL_RW,
        )
        .unwrap();
        let t = pt.translate(&mut mem, VirtAddr::new(1 << 30)).unwrap();
        assert_eq!(t.size, PageSize::Size2M);
        // Root, one PDPT, one PD.
        assert_eq!(pt.frames_used(&mut mem), 3);
    }

    #[test]
    fn out_of_memory_is_reported() {
        let mut mem = VecMemory {
            limit: Some(2),
            ..VecMemory::default()
        };
        let mut pt = PageTable::<aarch64::Aarch64>::new(&mut mem, PageSize::Size1G).unwrap();
        assert_eq!(
            pt.map(
                &mut mem,
                VirtAddr::new(0x1000),
                PhysAddr::new(0x1000),
                0x1000,
                Attrs::KERNEL_RW
            ),
            Err(MapError::OutOfMemory)
        );
    }

    #[test]
    fn indices() {
        let va = VirtAddr::new(0xffff_ffff_8020_3000);
        assert_eq!(Level(4).index(va), 511);
        assert_eq!(Level(3).index(va), 510);
        assert_eq!(Level(2).index(va), 1);
        assert_eq!(Level(1).index(va), 3);
    }
}
