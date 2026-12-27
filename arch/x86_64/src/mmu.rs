// SPDX-License-Identifier: BSD-2-Clause
//! Loading page tables, and TLB and cache maintenance.

use core::arch::asm;

use addr::{PhysAddr, VirtAddr};
use hal::mmu::{Paging, SpaceTag};

/// The memory management unit of an x86-64 CPU.
#[derive(Debug)]
pub enum Mmu {}

/// Loads `root`. The translations that are not global go with the old
/// tables.
///
/// # Safety
///
/// `root` must map the running code, stack, and all data in use at the same
/// virtual addresses.
#[inline]
unsafe fn load(root: u64) {
    // SAFETY: per the caller's contract.
    unsafe { asm!("mov cr3, {}", in(reg) root, options(nostack)) };
}

impl Paging for Mmu {
    type Format = pt::x86_64::X86_64;

    #[inline(always)]
    fn user_end() -> u64 {
        crate::user::USER_END
    }

    /// Process-context identifiers tell only the two sides of one space
    /// apart (`isolate`).
    const TAGS: u16 = 0;
    const BROADCASTS: bool = false;
    const ROOT_HOLDS_KERNEL: bool = true;
    /// Entries are replaced in one store.
    const STALE_FAULTS: bool = false;
    const CACHES_INVALID: bool = false;
    const TRACKS_REFERENCES: bool = true;
    const CODE_NEEDS_SYNC: bool = false;
    const LARGE_PAGE_INDEX: u8 = 1;

    /// 1 GiB if CPUID says so.
    fn max_leaf() -> pt::PageSize {
        let ext = core::arch::x86_64::__cpuid(0x8000_0000);
        if ext.eax >= 0x8000_0001 {
            let f = core::arch::x86_64::__cpuid(0x8000_0001);
            if f.edx & (1 << 26) != 0 {
                return pt::PageSize::Size1G;
            }
        }
        pt::PageSize::Size2M
    }

    unsafe fn install_kernel_tables(root: PhysAddr) {
        // SAFETY: per the caller's contract.
        unsafe { load(root.get()) };
        Self::flush_all();
    }

    unsafe fn with_tables<R>(root: PhysAddr, f: impl FnOnce() -> R) -> R {
        let old = crate::cpu::cr3();
        // SAFETY: the caller's root maps the kernel, and the caller needs
        // nothing else.
        unsafe { load(root.get()) };
        let r = f();
        // SAFETY: restoring the table that was live on entry.
        unsafe { load(old) };
        r
    }

    /// Nothing to do: walks are coherent with stores.
    #[inline]
    fn sync_new_mappings(_: VirtAddr, _: u64) {}

    fn flush_all() {
        let cr4 = crate::cpu::cr4();
        if cr4 & (1 << 7) == 0 {
            // Nothing is global (`isolate`).
            Self::flush_space(SpaceTag::SHARED);
            return;
        }
        // SAFETY: toggling CR4.PGE flushes the TLB and changes nothing else;
        // the caller stays on this CPU, whose CR4 this is.
        unsafe {
            crate::cpu::set_cr4(cr4 & !(1 << 7));
            crate::cpu::set_cr4(cr4);
        }
    }

    #[inline]
    fn flush_page(va: VirtAddr) {
        if va.get() < Self::user_end() {
            crate::isolate::flush_user_side();
        }
        // SAFETY: INVLPG only drops cached translations.
        unsafe { asm!("invlpg [{}]", in(reg) va.get(), options(nostack)) };
    }

    #[inline]
    fn flush_range(va: VirtAddr, len: u64) {
        let mut off = 0;
        while off < len {
            Self::flush_page(va + off);
            off += 4096;
        }
    }

    /// Loading CR3 serializes, and drops all that is not global.
    #[inline]
    unsafe fn activate(root: PhysAddr, _: SpaceTag, _: bool) {
        // SAFETY: per the caller's contract, only the lower half changes, and
        // `root` is a user space's.
        unsafe {
            crate::isolate::enter_space(root.get());
            load(root.get());
        }
    }

    #[inline]
    unsafe fn deactivate(kernel_root: impl FnOnce() -> PhysAddr) {
        let root = kernel_root().get();
        // SAFETY: per the caller's contract.
        unsafe {
            crate::isolate::leave_space(root);
            load(root);
        }
    }

    #[inline]
    fn flush_user(pages: impl Iterator<Item = VirtAddr>, _: SpaceTag) {
        pages.for_each(Self::flush_page);
    }

    /// Reloading CR3 leaves the kernel's global entries alone, and a
    /// hypervisor with nested paging does not trap it (it traps a CR4.PGE
    /// toggle, which flushes those too).
    #[inline]
    fn flush_space(_: SpaceTag) {
        crate::isolate::flush_user_side();
        // SAFETY: reloading the current root changes no mapping, and it
        // still is the current one: the caller is not preempted.
        unsafe { load(crate::cpu::cr3()) };
    }

    /// One store: the CPU may hold both translations for a time, and they
    /// say the same.
    #[inline]
    unsafe fn replace_live(entry: *mut u64, new: u64) {
        // SAFETY: an entry of the caller's tables, whose lock it holds.
        unsafe { entry.write_volatile(new) };
    }

    #[inline]
    unsafe fn while_breaking<R>(f: impl FnOnce() -> R) -> R {
        f()
    }

    /// Nothing to do: instruction fetch is coherent with stores.
    #[inline]
    unsafe fn sync_code(_: &[usize], _: usize) {}

    /// As [`Self::clean_and_drop`], which CLFLUSH does in any case.
    unsafe fn clean(start: *const u8, len: usize) {
        // SAFETY: per the caller's contract.
        unsafe { Self::clean_and_drop(start, len) };
    }

    unsafe fn clean_and_drop(start: *const u8, len: usize) {
        // SAFETY: per the caller's contract.
        unsafe { crate::cpu::flush_cache_range(start, len) };
    }

    /// Every 64-bit x86 CPU's line.
    fn cache_line() -> usize {
        64
    }
}
