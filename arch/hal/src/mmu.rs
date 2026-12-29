// SPDX-License-Identifier: BSD-2-Clause
//! Page tables, the TLB and the caches: what the kernel's memory code needs
//! of an architecture (docs/kernel/isa-seam.md §5, contract 1).
//!
//! Each `arch/<isa>` crate implements [`Paging`] on a type without data,
//! `mmu::Mmu`, and the kernel calls it by that name: the calls are direct,
//! and a constant that says no removes the code it guards. Nothing here has
//! a default that could be wrong for a new architecture: it has to answer.

use addr::{PhysAddr, VirtAddr};

/// What marks an address space's translations in the TLB (Arm's and
/// RISC-V's ASID), so that they may stay when another space is loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpaceTag(pub u16);

impl SpaceTag {
    /// The tag of the spaces that have none of their own: each drops what
    /// is cached under it when it is loaded. The only one there is where
    /// [`Paging::TAGS`] is 0.
    pub const SHARED: Self = Self(0);
}

/// An architecture's memory management unit and caches.
///
/// "This CPU" in what the flushes of a page, a range or a space promise is
/// every CPU where [`Self::BROADCASTS`] is set, and this one alone everywhere
/// else. Where it is this one alone, the caller cannot be moved to another
/// CPU, nor another space loaded, during the call: preemption is held off,
/// or interrupts are masked.
pub trait Paging {
    /// The page table format.
    type Format: pt::Format;

    /// The end of the user half of the address space. It is the same for as
    /// long as the kernel runs, and a constant but where the machine decides
    /// (RISC-V's paging mode).
    fn user_end() -> u64;

    /// How many address space tags there are, [`SpaceTag::SHARED`] among
    /// them, or 0 if translations are not tagged and loading a space drops
    /// the last one's.
    const TAGS: u16;

    /// Whether the flushes here reach every CPU's TLB. Where they do not,
    /// the kernel interrupts the CPUs a space is loaded on, so that a CPU
    /// must keep nothing of a space it has left ([`Self::TAGS`] is 0).
    const BROADCASTS: bool;

    /// Whether one root maps both halves, so that every space's needs the
    /// kernel's upper entries.
    const ROOT_HOLDS_KERNEL: bool;

    /// Whether a fault that may not sleep is worth a second look at the
    /// tables, because replacing an entry goes through an invalid one
    /// (`pt::Format::BREAK_BEFORE_MAKE`) and the access may have come in
    /// between. If they allow it, it is tried again, with nothing flushed.
    const STALE_FAULTS: bool;

    /// Whether the TLB may hold that an entry was invalid after it has
    /// become valid (RISC-V without Svvptc). Where it may, the page is flushed
    /// before an access is tried again, after a fault was resolved and at
    /// [`Self::STALE_FAULTS`]' second look (riscv's `pmap_fault`), and
    /// [`Self::sync_new_mappings`] has every CPU forget the kernel's.
    const CACHES_INVALID: bool;

    /// Whether the hardware sets an entry's referenced bit, so that one
    /// found clear says the page was not used.
    const TRACKS_REFERENCES: bool;

    /// Whether instruction fetch may miss what was stored, until
    /// [`Self::sync_code`].
    const CODE_NEEDS_SYNC: bool;

    /// The place of 2 MiB among the sizes the unit can map, 4 KiB being 0:
    /// 1, or 2 where 64 KiB comes between (`pt::Format::RUNS`). `mincore`
    /// and `getpagesizes` show it.
    const LARGE_PAGE_INDEX: u8;

    /// The largest leaf the unit takes.
    fn max_leaf() -> pt::PageSize;

    /// Switches to the kernel tables rooted at `root`, with nothing in the
    /// lower half, and drops every translation the loader's left.
    ///
    /// # Safety
    ///
    /// `root` must map the running code, stack, and all data in use at the
    /// same virtual addresses.
    unsafe fn install_kernel_tables(root: PhysAddr);

    /// Runs `f` with `root`'s lower half in place of the current one, then
    /// puts that back, a user thread's included. On this CPU alone. No
    /// translation of the old lower half is used while `f` runs, and none of
    /// `root`'s after it. Used for UEFI runtime calls, whose table maps the
    /// runtime regions 1:1.
    ///
    /// # Safety
    ///
    /// `root` must be a valid hierarchy. Where [`Self::ROOT_HOLDS_KERNEL`], `root` must map the kernel as the
    /// current one does. Nothing the caller relies on may be in the lower
    /// half while `f` runs. Interrupts must be disabled.
    unsafe fn with_tables<R>(root: PhysAddr, f: impl FnOnce() -> R) -> R;

    /// Makes the kernel's entries for `[va, va + len)`, which changed from
    /// invalid to valid, visible to every CPU's table walks, and has every CPU
    /// forget that they were invalid if its TLB may hold that
    /// ([`Self::CACHES_INVALID`]). `va` is page-aligned.
    fn sync_new_mappings(va: VirtAddr, len: u64);

    /// Drops every translation this CPU holds, and only this CPU, the
    /// kernel's included. It is not to be moved meanwhile.
    fn flush_all();

    /// Drops this CPU's translations for the page at `va`, a kernel or a
    /// user address, global or not, and under every tag.
    fn flush_page(va: VirtAddr);

    /// [`Self::flush_page`] for every page that `[va, va + len)` touches.
    /// `va` is page-aligned.
    fn flush_range(va: VirtAddr, len: u64);

    /// Loads the user tables rooted at `root` on this CPU alone, their
    /// translations tagged `tag`.
    ///
    /// Where [`Self::TAGS`] is 0, this drops the CPU's every user
    /// translation: the caller flushes nothing. Where
    /// [`Self::BROADCASTS`] is not set, it is also a full barrier between
    /// the caller's stores before it and the walks after: the caller has
    /// just said that the space is loaded here, and a CPU that did not see
    /// that yet must have made its changes to the tables visible.
    ///
    /// # Safety
    ///
    /// `root` must be a valid hierarchy, with the kernel's upper half where
    /// [`Self::ROOT_HOLDS_KERNEL`], and stay one until another is loaded or
    /// [`Self::deactivate`]. No stale translation may be cached under `tag`;
    /// for [`SpaceTag::SHARED`], where there are tags, the caller flushes it
    /// next, before any user address is used.
    ///
    /// `ignore_marks` has the CPU take a program's address without the bits
    /// `uaccess::UserMemory::address` removes; otherwise such an address
    /// faults. It stays the same for as long as `tag` is the space's.
    unsafe fn activate(root: PhysAddr, tag: SpaceTag, ignore_marks: bool);

    /// Leaves this CPU (it alone) with no user half, and with none of its
    /// translations, those of the tables themselves included: the tables may
    /// be freed next. `kernel_root` gives the kernel's own root, and is
    /// called only where that is what gets loaded.
    ///
    /// # Safety
    ///
    /// Nothing in use may be in the lower half, and `kernel_root` must give
    /// tables that map the kernel as the current ones do.
    unsafe fn deactivate(kernel_root: impl FnOnce() -> PhysAddr);

    /// Drops this CPU's translations of the user pages at `pages` under
    /// `tag`: of the space that is loaded, where there are no tags.
    fn flush_user(pages: impl Iterator<Item = VirtAddr>, tag: SpaceTag);

    /// [`Self::flush_user`] for the pages of `[va, va + len)`; both are
    /// page-aligned.
    #[inline]
    fn flush_user_range(va: VirtAddr, len: u64, tag: SpaceTag) {
        Self::flush_user((0..len / 4096).map(|n| va + n * 4096), tag);
    }

    /// Drops all of this CPU's translations under `tag`: every user one,
    /// where there are no tags.
    fn flush_space(tag: SpaceTag);

    /// Replaces the live kernel entry at `entry` by `new`, as the
    /// architecture wants it done while other CPUs use what it maps. Until
    /// the new entry is in, the CPU touches `entry` and nothing else. The
    /// kernel calls it for formats that break before they make, and then no
    /// CPU has a translation of the old entry on return; elsewhere it stores
    /// the entry and flushes the range itself, later.
    ///
    /// # Safety
    ///
    /// The caller holds the kernel map's lock, with interrupts masked.
    /// `entry` is an entry of its tables, mapped outside what it maps; `new`
    /// maps the same memory the same way; and the stack and the kernel's
    /// image are outside it.
    unsafe fn replace_live(entry: *mut u64, new: u64);

    /// Runs `f`, which replaces entries of the kernel's tables, by way of
    /// invalid ones where the format breaks before it makes: accesses that
    /// fault on them meanwhile are tried again.
    ///
    /// # Safety
    ///
    /// One caller at a time: it holds the kernel map's lock.
    unsafe fn while_breaking<R>(f: impl FnOnce() -> R) -> R;

    /// Makes code written in the `len` bytes at each of `starts` visible to
    /// instruction fetch on every CPU, whatever [`Self::BROADCASTS`] says.
    /// The kernel does not ask again for code it knows to be synced, so a CPU
    /// that comes online later has to start with nothing stale. Called with
    /// interrupts enabled and no spin lock held, as interrupting the other
    /// CPUs needs.
    ///
    /// # Safety
    ///
    /// The ranges must be mapped: one that is not may fault.
    unsafe fn sync_code(starts: &[usize], len: usize);

    /// Writes what the caches hold of `[start, start + len)` back to
    /// memory, for a reader that does not look in them (a device that does
    /// not snoop, a CPU with its caches off).
    ///
    /// # Safety
    ///
    /// The range must be mapped and readable.
    unsafe fn clean(start: *const u8, len: usize);

    /// [`Self::clean`], leaving no line of the range in any cache, so that
    /// the next read is of memory. Dirty lines are written back, not lost.
    ///
    /// # Safety
    ///
    /// The range must be mapped and readable.
    unsafe fn clean_and_drop(start: *const u8, len: usize);

    /// The most bytes that writing back one cache line can cover: memory
    /// apart by this much shares no line in any cache.
    fn cache_line() -> usize;
}
