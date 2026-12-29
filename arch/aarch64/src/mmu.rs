// SPDX-License-Identifier: BSD-2-Clause
//! Loading page tables, and TLB and cache maintenance.

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use addr::{PhysAddr, VirtAddr};
use hal::mmu::{Paging, SpaceTag};
use idregs::tlb::{self, Step};

use crate::cpu::read_sysreg;

/// The memory management unit of an Arm CPU, with a 4 KiB granule and 48-bit
/// addresses.
#[derive(Debug)]
pub enum Mmu {}

/// `TCR_EL1.EPD0`: no TTBR0 walks.
const TCR_EPD0: u64 = 1 << 7;
/// `TCR_EL1.TBI0`: the top byte of a lower half address is ignored.
const TCR_TBI0: u64 = 1 << 37;

/// A CPU here needs each broadcast invalidation followed by another
/// (`pmap_multiple_tlbi`).
static REPEAT: AtomicBool = AtomicBool::new(false);

/// Whether CPUs have the instructions that invalidate a range of pages: 1 if
/// one has, and 2 if one has not. Used where all have, as they are broadcast.
static RANGES: AtomicU8 = AtomicU8::new(0);

/// Notes what this CPU can do and needs of broadcast invalidations; before it
/// is online.
pub(crate) fn init_cpu() {
    let ranges = tlb::has_ranges(read_sysreg!("id_aa64isar0_el1"));
    // Relaxed: as below. This CPU, which may lack them, sees its own store.
    RANGES.fetch_or(if ranges { 1 } else { 2 }, Ordering::Relaxed);
    let midr = u32::try_from(crate::cpu::midr() & 0xffff_ffff).unwrap_or(0);
    if idregs::midr::Model(midr).repeats_broadcast_invalidation() {
        // Relaxed: the flag only ever goes on, and a CPU that flushes for
        // this one has seen it come online since (`ONLINE`'s release).
        REPEAT.store(true, Ordering::Relaxed);
    }
}

/// Ends a broadcast invalidation: every CPU is done with the old
/// translations on return.
#[inline]
pub(crate) fn finish_broadcast() {
    if REPEAT.load(Ordering::Relaxed) {
        // SAFETY: TLB invalidation has no effect on memory contents.
        unsafe { asm!("dsb ish", "tlbi vale1is, xzr", options(nostack)) };
    }
    // SAFETY: barriers only.
    unsafe { asm!("dsb ish", "isb", options(nostack)) };
}

/// The broadcast invalidations for the pages of `[va, va + len)`, between the
/// caller's barriers: `page` makes one for a page, by its number, and `range`
/// one with a range's operand.
#[inline]
fn each_step(va: VirtAddr, len: u64, page: impl Fn(u64), range: impl Fn(u64)) {
    let pages = len.div_ceil(4096);
    if pages == 1 || RANGES.load(Ordering::Relaxed) != 1 {
        (0..pages).for_each(|n| page(operand(va + n * 4096)));
        return;
    }
    for step in tlb::steps(operand(va), pages) {
        match step {
            Step::Page(p) => page(p),
            Step::Range(r) => range(r),
        }
    }
}

/// Stops lower-half walks (a starting CPU's identity map) and flushes this
/// CPU's TLB.
///
/// # Safety
///
/// Nothing in use may live in the lower half.
pub(crate) unsafe fn disable_lower_half() {
    // SAFETY: per the caller's contract.
    unsafe {
        asm!(
            "mrs {tcr}, tcr_el1",
            "orr {tcr}, {tcr}, {epd0}",
            "msr tcr_el1, {tcr}",
            "isb",
            "tlbi vmalle1",
            "dsb nsh",
            "isb",
            epd0 = in(reg) TCR_EPD0,
            tcr = out(reg) _,
            options(nostack),
        );
    }
}

/// Odd while an entry of the kernel's tables that maps memory in use is out
/// ([`Paging::while_breaking`]).
static BREAKING: AtomicU64 = AtomicU64::new(0);

/// Whether the kernel's access to `address`, which found no translation,
/// should be tried again: there is one now, the fault having come while an
/// entry was being replaced. Waits while one still is. Uses the stack and
/// the kernel's statics alone: this CPU's own data may be in what is not
/// mapped.
pub(crate) fn retry_fault(address: u64) -> bool {
    loop {
        let before = BREAKING.load(Ordering::SeqCst);
        let par: u64;
        // SAFETY: translates an address and accesses nothing; interrupts
        // are masked, so PAR_EL1 is this CPU's to use.
        unsafe {
            asm!(
                // The count is read before the walk: a load orders later
                // accesses, but not a translation.
                "dsb ishld",
                "isb",
                "at s1e1r, {address}",
                "isb",
                "mrs {par}, par_el1",
                address = in(reg) address,
                par = out(reg) par,
                options(nostack),
            );
        }
        if par & 1 == 0 {
            return true;
        }
        if before.is_multiple_of(2) && BREAKING.load(Ordering::SeqCst) == before {
            return false;
        }
        core::hint::spin_loop();
    }
}

/// `page`'s number, as the operand of a TLB invalidation by address.
#[inline]
fn operand(page: VirtAddr) -> u64 {
    (page.get() >> 12) & ((1 << 44) - 1)
}

/// The operand's address space field.
#[inline]
fn asid(tag: SpaceTag) -> u64 {
    u64::from(tag.0) << 48
}

impl Paging for Mmu {
    type Format = pt::aarch64::Aarch64;

    /// TTBR0's 48-bit range.
    #[inline(always)]
    fn user_end() -> u64 {
        crate::user::USER_END
    }

    /// The 8-bit ASIDs `TCR_EL1.AS = 0` selects. The firmware's table runs
    /// under ASID 0 ([`Self::with_tables`]).
    const TAGS: u16 = 256;
    /// The inner-shareable forms of TLBI.
    const BROADCASTS: bool = true;
    const ROOT_HOLDS_KERNEL: bool = false;
    /// Break-before-make: an entry is invalid for a moment.
    const STALE_FAULTS: bool = true;
    /// An entry that would give a translation fault is not cached.
    const CACHES_INVALID: bool = false;
    /// Not without the hardware's update of the access flag, which is not
    /// turned on: entries are made with it set.
    const TRACKS_REFERENCES: bool = false;
    const CODE_NEEDS_SYNC: bool = true;
    /// After 64 KiB, a run with the contiguous bit.
    const LARGE_PAGE_INDEX: u8 = 2;

    fn max_leaf() -> pt::PageSize {
        pt::PageSize::Size1G
    }

    /// Walks of the lower half are turned off.
    unsafe fn install_kernel_tables(root: PhysAddr) {
        // SAFETY: per the caller's contract; nothing in use lives in the lower
        // half once the kernel runs at its linked address.
        unsafe {
            asm!(
                "dsb ishst",
                "msr ttbr1_el1, {root}",
                "mrs {tcr}, tcr_el1",
                "orr {tcr}, {tcr}, {epd0}",
                "msr tcr_el1, {tcr}",
                "isb",
                "tlbi vmalle1",
                "dsb ish",
                "isb",
                root = in(reg) root.get(),
                epd0 = in(reg) TCR_EPD0,
                tcr = out(reg) _,
                options(nostack),
            );
        }
    }

    /// A user thread's tables come back with their ASID, or walks stay off
    /// if they were.
    unsafe fn with_tables<R>(root: PhysAddr, f: impl FnOnce() -> R) -> R {
        let (ttbr0, tcr): (u64, u64);
        // SAFETY: only the lower half changes, and the caller keeps nothing
        // there while `f` runs. The firmware table is tagged ASID 0, and every
        // entry cached for it or for the old tables is dropped on this CPU.
        unsafe {
            asm!(
                "mrs {ttbr0}, ttbr0_el1",
                "mrs {tcr}, tcr_el1",
                "dsb ishst",
                "msr ttbr0_el1, {root}",
                "bic {tmp}, {tcr}, {epd0}",
                "msr tcr_el1, {tmp}",
                "isb",
                "tlbi vmalle1",
                "dsb ish",
                "isb",
                root = in(reg) root.get(),
                epd0 = in(reg) TCR_EPD0,
                ttbr0 = out(reg) ttbr0,
                tcr = out(reg) tcr,
                tmp = out(reg) _,
                options(nostack),
            );
        }
        // The firmware may use SP_EL0, which holds the running thread
        // (`cpu::current_thread`): kept across the call.
        let sp_el0 = crate::cpu::read_sp_el0();
        let r = f();
        // SAFETY: puts back what it held, the running thread.
        unsafe { asm!("msr sp_el0, {}", in(reg) sp_el0, options(nomem, nostack)) };
        // SAFETY: restores the lower half that was live on entry; the
        // firmware table's entries are dropped from this CPU's TLB.
        unsafe {
            asm!(
                "msr ttbr0_el1, {ttbr0}",
                "msr tcr_el1, {tcr}",
                "isb",
                "tlbi vmalle1",
                "dsb ish",
                "isb",
                ttbr0 = in(reg) ttbr0,
                tcr = in(reg) tcr,
                options(nostack),
            );
        }
        r
    }

    /// The stores must complete before a walk can observe them.
    #[inline]
    fn sync_new_mappings(_: VirtAddr, _: u64) {
        // SAFETY: barriers only.
        unsafe { asm!("dsb ishst", "isb", options(nostack)) };
    }

    fn flush_all() {
        // SAFETY: TLB invalidation has no effect on memory contents.
        unsafe { asm!("tlbi vmalle1", "dsb ish", "isb", options(nostack)) };
    }

    /// Of every address space, the kernel's entries being in all.
    #[inline]
    fn flush_page(va: VirtAddr) {
        Self::flush_range(va, 4096);
    }

    /// One barrier before all of them, and one wait after
    /// (`pmap_s1_invalidate_strided`).
    #[inline]
    fn flush_range(va: VirtAddr, len: u64) {
        // SAFETY: a barrier only.
        unsafe { asm!("dsb ishst", options(nostack)) };
        each_step(
            va,
            len,
            // SAFETY: TLB invalidation has no effect on memory contents.
            |p| unsafe { asm!("tlbi vaae1is, {}", in(reg) p, options(nostack)) },
            // SAFETY: as above: `tlbi rvaae1is`, which every CPU has.
            |r| unsafe { asm!("sys #0, c8, c2, #3, {}", in(reg) r, options(nostack)) },
        );
        finish_broadcast();
    }

    /// Turns walks of the lower half on. `TBI0` may be cached in the TLB
    /// with an entry, so no walk may use one space's with the other's tag:
    /// where it changes, walks are off while both registers are written.
    #[inline]
    unsafe fn activate(root: PhysAddr, tag: SpaceTag, ignore_marks: bool) {
        let ttbr = root.get() | asid(tag);
        let old = read_sysreg!("tcr_el1");
        let marks = if ignore_marks { TCR_TBI0 } else { 0 };
        let new = old & !(TCR_EPD0 | TCR_TBI0) | marks;
        // SAFETY: per the caller's contract; only the lower half changes,
        // and the kernel uses no address of it in between.
        unsafe {
            if (old ^ new) & TCR_TBI0 != 0 {
                asm!(
                    "msr tcr_el1, {off}",
                    "isb",
                    "msr ttbr0_el1, {ttbr}",
                    "isb",
                    "msr tcr_el1, {new}",
                    "isb",
                    off = in(reg) old | TCR_EPD0,
                    ttbr = in(reg) ttbr,
                    new = in(reg) new,
                    options(nostack),
                );
            } else {
                asm!(
                    "msr ttbr0_el1, {ttbr}",
                    "msr tcr_el1, {new}",
                    "isb",
                    ttbr = in(reg) ttbr,
                    new = in(reg) new,
                    options(nostack),
                );
            }
        }
    }

    unsafe fn deactivate(_: impl FnOnce() -> PhysAddr) {
        // SAFETY: per the caller's contract.
        unsafe { disable_lower_half() };
    }

    /// Between one barrier and one wait, as [`Self::flush_range`].
    #[inline]
    fn flush_user(pages: impl Iterator<Item = VirtAddr>, tag: SpaceTag) {
        // SAFETY: a barrier only.
        unsafe { asm!("dsb ishst", options(nostack)) };
        for page in pages {
            // SAFETY: TLB invalidation has no effect on memory contents.
            unsafe { asm!("tlbi vae1is, {}", in(reg) operand(page) | asid(tag), options(nostack)) };
        }
        finish_broadcast();
    }

    #[inline]
    fn flush_user_range(va: VirtAddr, len: u64, tag: SpaceTag) {
        // SAFETY: a barrier only.
        unsafe { asm!("dsb ishst", options(nostack)) };
        each_step(
            va,
            len,
            // SAFETY: TLB invalidation has no effect on memory contents.
            |p| unsafe { asm!("tlbi vae1is, {}", in(reg) p | asid(tag), options(nostack)) },
            // SAFETY: as above: `tlbi rvae1is`, which every CPU has.
            |r| unsafe { asm!("sys #0, c8, c2, #1, {}", in(reg) r | asid(tag), options(nostack)) },
        );
        finish_broadcast();
    }

    fn flush_space(tag: SpaceTag) {
        // SAFETY: TLB invalidation has no effect on memory contents.
        unsafe {
            asm!(
                "dsb ishst",
                "tlbi aside1is, {}",
                in(reg) asid(tag),
                options(nostack),
            );
        }
        finish_broadcast();
    }

    /// The old translations are gone from every CPU before the new entry
    /// is in (`pmap_update_entry`).
    unsafe fn replace_live(entry: *mut u64, new: u64) {
        let replace = || {
            // SAFETY: by this function's contract. Everything is flushed, not one
            // address: a block may be cached in pieces, and splits are few. The
            // flush is repeated for the CPUs `finish_broadcast` names.
            unsafe {
                asm!(
                    "dsb ish",
                    "str xzr, [{entry}]",
                    "dsb ishst",
                    "tlbi vmalle1is",
                    "dsb ish",
                    "tlbi vmalle1is",
                    "dsb ish",
                    "isb",
                    "str {new}, [{entry}]",
                    "dsb ishst",
                    "isb",
                    entry = in(reg) entry,
                    new = in(reg) new,
                    options(nostack),
                );
            }
        };
        // SAFETY: the caller may change the kernel's tables, so it holds their
        // lock.
        unsafe { Self::while_breaking(replace) };
    }

    /// The retry is [`retry_fault`]'s. Two callers would make the count even
    /// while an entry is out, and an access that faults then is fatal.
    unsafe fn while_breaking<R>(f: impl FnOnce() -> R) -> R {
        BREAKING.fetch_add(1, Ordering::SeqCst);
        let r = f();
        BREAKING.fetch_add(1, Ordering::SeqCst);
        r
    }

    unsafe fn sync_code(starts: &[usize], len: usize) {
        crate::cache::sync_icache_ranges(starts, len);
    }

    /// To the point of coherency.
    unsafe fn clean(start: *const u8, len: usize) {
        crate::cache::clean_to_poc(start as usize, len);
    }

    /// To the point of coherency.
    unsafe fn clean_and_drop(start: *const u8, len: usize) {
        crate::cache::invalidate_to_poc(start as usize, len);
    }

    fn cache_line() -> usize {
        crate::cache::writeback_granule()
    }
}
