// SPDX-License-Identifier: BSD-2-Clause
//! Page-table installation and TLB maintenance ([`hal::mmu::Paging`]), and
//! the cache operations of Zicbom.
//!
//! One root maps both halves. The kernel runs in Sv39 or Sv48, as the loader
//! chose from what the machine takes; its own half is the same in both.
//! Address space identifiers are not used: a CPU's own `SFENCE.VMA` reaches
//! no other CPU, and one that has left a space is not told of its flushes.
//!
//! Behavior reference: sys/riscv/riscv/pmap.c.

use core::arch::asm;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use addr::{PhysAddr, VirtAddr};
use hal::mmu::{Paging, SpaceTag};

use crate::cpu::read_csr;

/// RISC-V's implementation of the page table contract.
#[derive(Debug)]
pub enum Mmu {}

/// `satp.MODE` for Sv39 and Sv48.
const MODE_SV39: u64 = 8;
const MODE_SV48: u64 = 9;

/// The end of user mode's half. Sv48's until [`init_levels`].
static USER_END: AtomicU64 = AtomicU64::new(1 << 47);
/// Bytes that `cbo.clean` and `cbo.flush` work on, 0 without them.
static CACHE_BLOCK: AtomicUsize = AtomicUsize::new(0);

/// Takes the paging mode from the tables the loader left. Once, on the boot
/// CPU, before anything makes a table or asks for the end of user memory.
pub(crate) fn init_levels() {
    let levels = if read_csr!("satp") >> 60 == MODE_SV39 {
        3
    } else {
        4
    };
    pt::riscv64::set_levels(levels);
    USER_END.store(1 << (11 + 9 * levels), Ordering::Relaxed);
}

/// The paging mode's name.
#[must_use]
pub fn mode() -> &'static str {
    if pt::riscv64::levels() == 3 {
        "Sv39"
    } else {
        "Sv48"
    }
}

/// Sets the size of a cache block, where every CPU has Zicbom and the
/// firmware lets the kernel use it.
pub fn set_cache_block(bytes: usize) {
    CACHE_BLOCK.store(bytes, Ordering::Relaxed);
}

/// The `satp` value for the tables rooted at `root`.
#[must_use]
#[inline]
pub fn satp(root: PhysAddr) -> u64 {
    let mode = if pt::riscv64::levels() == 3 {
        MODE_SV39
    } else {
        MODE_SV48
    };
    mode << 60 | root.get() >> 12
}

/// Loads `satp` and drops every translation this CPU has.
///
/// # Safety
///
/// The tables must map the running code, stack and all data in use.
unsafe fn load(satp: u64) {
    // SAFETY: the caller's contract. The first fence completes the stores
    // that made the tables; the second has the walks after it see them.
    unsafe {
        asm!(
            "fence rw, rw",
            "csrw satp, {}",
            "sfence.vma",
            in(reg) satp,
            options(nostack)
        );
    }
}

/// Runs `cbo.clean` (1) or `cbo.flush` (2) over the range.
///
/// # Safety
///
/// The range must be mapped and readable.
unsafe fn cache_operation<const FLUSH: bool>(start: *const u8, len: usize) {
    let block = CACHE_BLOCK.load(Ordering::Relaxed);
    if block != 0 {
        let end = start.addr() + len;
        let mut at = start.addr() & !(block - 1);
        while at < end {
            // SAFETY: cleaning a mapped line loses nothing; the CPUs have
            // Zicbom (`set_cache_block`).
            unsafe {
                if FLUSH {
                    asm!(".insn i 0x0f, 2, x0, {}, 2", in(reg) at, options(nostack));
                } else {
                    asm!(".insn i 0x0f, 2, x0, {}, 1", in(reg) at, options(nostack));
                }
            }
            at += block;
        }
    }
    // SAFETY: a barrier.
    unsafe { asm!("fence iorw, iorw", options(nostack)) };
}

impl Paging for Mmu {
    type Format = pt::riscv64::Riscv64;

    #[inline]
    fn user_end() -> u64 {
        USER_END.load(Ordering::Relaxed)
    }

    const TAGS: u16 = 0;
    const BROADCASTS: bool = false;
    const ROOT_HOLDS_KERNEL: bool = true;
    const STALE_FAULTS: bool = true;
    const CACHES_INVALID: bool = true;
    /// A CPU may set the referenced bit or fault: this kernel sets it.
    const TRACKS_REFERENCES: bool = false;
    const CODE_NEEDS_SYNC: bool = true;
    const LARGE_PAGE_INDEX: u8 = 1;

    fn max_leaf() -> pt::PageSize {
        pt::PageSize::Size1G
    }

    unsafe fn install_kernel_tables(root: PhysAddr) {
        // SAFETY: the caller's contract.
        unsafe { load(satp(root)) };
    }

    unsafe fn with_tables<R>(root: PhysAddr, f: impl FnOnce() -> R) -> R {
        let old = read_csr!("satp");
        // The firmware may use `tp`, which is ours (`cpu.rs`).
        let tp = crate::cpu::local();
        // SAFETY: the caller's contract: `root` maps the kernel as the
        // current tables do.
        unsafe { load(satp(root)) };
        let r = f();
        // SAFETY: puts back what this CPU had, its block and its tables.
        unsafe {
            asm!("mv tp, {}", in(reg) tp, options(nostack));
            load(old);
        }
        r
    }

    /// The firmware reaches the other CPUs: one that remembers that the
    /// entries were invalid would fault on them, in the worst case on its
    /// own stack, where the trap has nowhere to go.
    #[inline]
    fn sync_new_mappings(va: VirtAddr, len: u64) {
        // SAFETY: a barrier: the entries are in memory before the call.
        unsafe { asm!("fence rw, rw", options(nostack)) };
        crate::sbi::remote_sfence_vma(va.get(), len);
    }

    fn flush_all() {
        // SAFETY: dropping translations changes no memory.
        unsafe { asm!("sfence.vma", options(nostack)) };
    }

    #[inline]
    fn flush_page(va: VirtAddr) {
        // SAFETY: as above.
        unsafe { asm!("sfence.vma {}", in(reg) va.get(), options(nostack)) };
    }

    #[inline]
    fn flush_range(va: VirtAddr, len: u64) {
        for n in 0..len.div_ceil(4096) {
            Self::flush_page(va + n * 4096);
        }
    }

    #[inline]
    unsafe fn activate(root: PhysAddr, _: SpaceTag, _: bool) {
        // Only the translations that are not global go (a register that holds
        // 0 names address space 0, which is every space's).
        // SAFETY: the caller's contract. The fence is the full barrier it
        // asks for.
        unsafe {
            asm!(
                "fence rw, rw",
                "csrw satp, {satp}",
                "sfence.vma x0, {zero}",
                satp = in(reg) satp(root),
                zero = in(reg) 0u64,
                options(nostack)
            );
        }
    }

    unsafe fn deactivate(kernel_root: impl FnOnce() -> PhysAddr) {
        // SAFETY: the caller's contract.
        unsafe { Self::activate(kernel_root(), SpaceTag::SHARED, false) };
    }

    #[inline]
    fn flush_user(pages: impl Iterator<Item = VirtAddr>, _: SpaceTag) {
        for page in pages {
            Self::flush_page(page);
        }
    }

    fn flush_space(_: SpaceTag) {
        // SAFETY: as in `flush_all`; global translations stay (`activate`).
        unsafe { asm!("sfence.vma x0, {}", in(reg) 0u64, options(nostack)) };
    }

    unsafe fn replace_live(entry: *mut u64, new: u64) {
        // Never asked for (the format does not break before it makes), and
        // one store would do.
        // SAFETY: the caller's contract.
        unsafe { entry.write_volatile(new) };
    }

    unsafe fn while_breaking<R>(f: impl FnOnce() -> R) -> R {
        f()
    }

    unsafe fn sync_code(_: &[usize], _: usize) {
        // SAFETY: a barrier: the code is in memory before the call.
        unsafe { asm!("fence rw, rw", options(nostack)) };
        crate::sbi::remote_fence_i();
    }

    unsafe fn clean(start: *const u8, len: usize) {
        // SAFETY: the caller's contract.
        unsafe { cache_operation::<false>(start, len) };
    }

    unsafe fn clean_and_drop(start: *const u8, len: usize) {
        // SAFETY: the caller's contract.
        unsafe { cache_operation::<true>(start, len) };
    }

    fn cache_line() -> usize {
        CACHE_BLOCK.load(Ordering::Relaxed).max(64)
    }
}
