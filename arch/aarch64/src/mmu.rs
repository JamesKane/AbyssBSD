// SPDX-License-Identifier: BSD-2-Clause
//! Loading page tables and TLB maintenance.

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use addr::PhysAddr;

/// The table format this architecture uses.
pub type Format = pt::aarch64::Aarch64;

/// `TCR_EL1.EPD0`: no TTBR0 walks.
const TCR_EPD0: u64 = 1 << 7;

/// A CPU here needs each broadcast invalidation followed by another
/// (`pmap_multiple_tlbi`).
static REPEAT: AtomicBool = AtomicBool::new(false);

/// Notes what this CPU needs of broadcast invalidations; before it is
/// online.
pub(crate) fn init_cpu() {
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

/// Largest leaf the MMU supports with a 4 KiB granule.
pub fn max_leaf() -> pt::PageSize {
    pt::PageSize::Size1G
}

/// Switches the upper half to the kernel tables rooted at `root`, disables
/// the lower half (dropping the loader's identity map), and flushes the
/// TLB.
///
/// # Safety
///
/// `root` must map the running code, stack, and all data in use at the same
/// virtual addresses.
pub unsafe fn install_kernel_tables(root: PhysAddr) {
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

/// Stops lower-half walks (a starting CPU's identity map) and flushes this
/// CPU's TLB.
///
/// # Safety
///
/// Nothing in use may live in the lower half.
pub unsafe fn disable_lower_half() {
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

/// Runs `f` with `root` as the lower-half table, then puts back the lower
/// half as it was: a user thread's tables (TTBR0 with its ASID, walks
/// enabled), or none (walks disabled). Used for UEFI runtime calls, whose
/// table maps the runtime regions 1:1; the calls are made from system
/// calls (`/dev/efi`), so the caller's user tables must come back.
///
/// # Safety
///
/// Nothing the caller relies on may live in the lower half while `f` runs.
/// Interrupts must be disabled.
pub unsafe fn with_tables<R>(root: PhysAddr, f: impl FnOnce() -> R) -> R {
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

/// Flushes every TLB entry for this CPU's EL1&0 regime.
pub fn flush_all() {
    // SAFETY: TLB invalidation has no effect on memory contents.
    unsafe { asm!("tlbi vmalle1", "dsb ish", "isb", options(nostack)) };
}

/// Odd while an entry of the kernel's tables that maps memory in use is out
/// ([`while_breaking`]).
static BREAKING: AtomicU64 = AtomicU64::new(0);

/// Runs `f`, which replaces entries of the kernel's tables by way of an
/// invalid one: accesses that fault on them meanwhile are tried again
/// ([`retry_fault`]).
///
/// # Safety
///
/// One caller at a time (the kernel map's lock): two would make the count
/// even while an entry is out, and an access that faults then is fatal.
pub unsafe fn while_breaking<R>(f: impl FnOnce() -> R) -> R {
    BREAKING.fetch_add(1, Ordering::SeqCst);
    let r = f();
    BREAKING.fetch_add(1, Ordering::SeqCst);
    r
}

/// Replaces the live block entry at `entry` by a table that maps the same,
/// the old translations gone from every CPU in between, as the architecture
/// wants (`pmap_update_entry`). Until the new entry is in, the CPU touches
/// `entry` and nothing else.
///
/// # Safety
///
/// The caller holds the kernel map's lock. `entry` is an entry of its tables,
/// mapped outside what it maps; `new` maps the same memory the same way; the stack and the
/// kernel's image are outside it; and interrupts are masked.
pub unsafe fn replace_live(entry: *mut u64, new: u64) {
    let replace = || {
        // SAFETY: by `replace_live`'s contract. Everything is flushed, not one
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
    unsafe { while_breaking(replace) };
}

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

/// Makes entries that changed from invalid to valid visible to table
/// walks: the stores must complete before a walk can observe them.
pub fn sync_new_mappings() {
    // SAFETY: barriers only.
    unsafe { asm!("dsb ishst", "isb", options(nostack)) };
}

/// [`flush_page`] for every page of `[va, va + len)`, between one barrier
/// and the next.
pub fn flush_range(va: addr::VirtAddr, len: u64) {
    // SAFETY: a barrier only.
    unsafe { asm!("dsb ishst", options(nostack)) };
    for page in (va.get() >> 12)..((va.get() + len) >> 12) {
        // SAFETY: TLB invalidation has no effect on memory contents.
        unsafe { asm!("tlbi vaae1is, {}", in(reg) page & ((1 << 44) - 1), options(nostack)) };
    }
    finish_broadcast();
}

/// Invalidates the TLB entries for the page at `va` on every CPU in the
/// inner-shareable domain (the broadcast form of TLBI).
pub fn flush_page(va: addr::VirtAddr) {
    // SAFETY: TLB invalidation has no effect on memory contents.
    unsafe {
        asm!(
            "dsb ishst",
            "tlbi vaae1is, {}",
            in(reg) (va.get() >> 12) & ((1 << 44) - 1),
            options(nostack),
        );
    }
    finish_broadcast();
}
