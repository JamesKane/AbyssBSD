// SPDX-License-Identifier: BSD-2-Clause
//! Kernel entry from the loader, and from the firmware on the other CPUs.
//!
//! The loader calls `_start` at its physical address in S-mode, under the
//! firmware's identity map, with interrupts off: `a0` is the `BootInfo`'s
//! physical address, `a1` the `satp` value of the loader's tables (which map
//! all of RAM 1:1 besides the kernel's half) and `a2` this CPU's hart ID,
//! which S-mode has no register for.
//!
//! The firmware starts another CPU (`sbi::hart_start`) at `abyss_ap_start`'s
//! physical address, translation off, with its hart ID in `a0` and the
//! physical address of an [`ApBoot`](crate::smp::ApBoot) in `a1`. Nothing maps
//! that code 1:1 any more, so the first fetch after translation comes on
//! faults, and the trap vector is where it was to go (as FreeBSD's locore).

use core::arch::global_asm;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::cpu::{SSTATUS_FS, SSTATUS_SUM};

/// `sstatus.MXR`: loads from execute-only pages.
const SSTATUS_MXR: u64 = 1 << 19;

global_asm!(
    r#"
    .section .text.boot, "ax"
    .global _start
    .type _start, @function
_start:
    csrci sstatus, 2
    csrw sie, zero
    mv s1, a0
    mv s2, a2
    sfence.vma
    csrw satp, a1
    sfence.vma
    lla t0, 4f
    ld t0, 0(t0)
    jr t0
3:  /* At the kernel's own addresses. */
    li t0, {clear}
    csrc sstatus, t0
    lla sp, __boot_stack_top
    li s0, 0
    li ra, 0
    mv a0, s1
    mv a1, s2
    call {start}
    ebreak

    .global abyss_ap_start
    .type abyss_ap_start, @function
abyss_ap_start:
    fence.i                        /* the code as the boot CPU wrote it */
    csrci sstatus, 2
    csrw sie, zero
    ld t1, 0(a1)                   /* satp */
    ld s1, 8(a1)                   /* stack top (virtual) */
    ld s2, 16(a1)                  /* argument */
    lla t0, 5f
    ld t0, 0(t0)
    csrw stvec, t0
    sfence.vma
    csrw satp, t1
    .balign 4
6:  sfence.vma
    li t0, {clear}
    csrc sstatus, t0
    mv sp, s1
    li s0, 0
    li ra, 0
    mv a0, s2
    call {ap_start}
    ebreak
    .size _start, . - _start

    .pushsection .data.rel.ro.abyss_entry, "aw"
    .balign 8
4:  .quad 3b
5:  .quad 6b
    .popsection
    "#,
    clear = const SSTATUS_FS | SSTATUS_SUM | SSTATUS_MXR,
    start = sym start,
    ap_start = sym crate::smp::ap_start,
);

static BOOT_HART: AtomicU64 = AtomicU64::new(0);

/// The boot CPU's hart ID, as the loader gave it.
#[must_use]
pub fn boot_hart() -> u64 {
    BOOT_HART.load(Ordering::Relaxed)
}

/// The first Rust code on the boot CPU, on the boot stack.
extern "C" fn start(boot_info: u64, hart: u64) -> ! {
    // SAFETY: once, on the boot CPU, with interrupts masked, before anything
    // uses the per-CPU block or can trap.
    unsafe {
        crate::cpu::init_boot_cpu();
        crate::trap::init_cpu();
    }
    BOOT_HART.store(hart, Ordering::Relaxed);
    crate::mmu::init_levels();
    // SAFETY: defined by `kernel_hooks!` with this signature.
    unsafe { crate::abyss_kernel_main(addr::PhysAddr::new(boot_info)) }
}
