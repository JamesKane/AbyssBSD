// SPDX-License-Identifier: BSD-2-Clause
//! What the UEFI loader needs of a RISC-V CPU: which paging modes it has, and
//! the way into the kernel. Apart from `arch-riscv64`, whose trap vectors and
//! hooks only a kernel can link.
//!
//! The loader runs in S-mode, with addresses 1:1 and with interrupts the
//! firmware's.
//!
//! Behavior reference: the RISC-V privileged architecture (`satp`), and
//! `pmap_bootstrap` in sys/riscv/riscv/pmap.c, which tries Sv48 out as this
//! does.

#![no_std]
#![cfg(target_arch = "riscv64")]

use core::arch::asm;

const MODE_SV39: u64 = 8;
const MODE_SV48: u64 = 9;
/// Sv57 and Sv64, which include Sv48.
const MODE_LARGER: core::ops::RangeInclusive<u64> = 10..=11;

/// The `satp` value for a table with `levels` levels (4 for Sv48, else Sv39)
/// and its root at physical address `root`.
#[must_use]
pub const fn satp(levels: u8, root: u64) -> u64 {
    let mode = if levels == 4 { MODE_SV48 } else { MODE_SV39 };
    mode << 60 | root >> 12
}

fn read_satp() -> u64 {
    let v: u64;
    // SAFETY: a read of the register.
    unsafe { asm!("csrr {}, satp", out(reg) v, options(nomem, nostack)) };
    v
}

/// Whether this CPU has Sv48. The firmware's own mode may say so. Otherwise
/// it is tried: a mode the CPU has not leaves `satp` as it was.
///
/// `scratch` is made a table that maps the lower half 1:1.
///
/// # Safety
///
/// Addresses are 1:1, all the code, data and stack in use below 2^47, and
/// `scratch` is at its physical address.
#[must_use]
pub unsafe fn has_sv48(scratch: &mut [u64; 512]) -> bool {
    let now = read_satp();
    match now >> 60 {
        MODE_SV48 => return true,
        m if MODE_LARGER.contains(&m) => return true,
        _ => {}
    }
    // 512 GiB leaves: valid, readable, writable, executable, accessed and
    // dirty.
    const LEAF: u64 = 0b1100_1111;
    for (i, e) in (0u64..).zip(scratch.iter_mut()) {
        *e = if i < 256 {
            (i << 39 >> 12) << 10 | LEAF
        } else {
            0
        };
    }
    let try_ = satp(4, core::ptr::from_mut(scratch).expose_provenance() as u64);
    let got: u64;
    // SAFETY: the table maps everything in use where it is (the caller's
    // contract), and interrupts are off while it is on.
    unsafe {
        asm!(
            "csrrci {status}, sstatus, 2",
            "fence rw, rw",
            "sfence.vma",
            "csrw satp, {new}",
            "csrr {got}, satp",
            "csrw satp, {old}",
            "sfence.vma",
            "andi {status}, {status}, 2",
            "csrs sstatus, {status}",
            status = out(reg) _,
            new = in(reg) try_,
            got = out(reg) got,
            old = in(reg) now,
            options(nostack),
        );
    }
    got == try_
}

/// Makes code just written visible to this CPU's fetches.
pub fn sync_code() {
    // SAFETY: barriers.
    unsafe { asm!("fence rw, rw", "fence.i", options(nostack)) };
}

/// Starts the kernel: its entry point at physical address `entry`, with the
/// three arguments, and interrupts off.
///
/// # Safety
///
/// `entry` is the entry point of a kernel in memory that takes them, and the
/// firmware's boot services are gone.
pub unsafe fn enter(entry: u64, info: u64, satp: u64, hart: u64) -> ! {
    // SAFETY: the caller's contract.
    unsafe {
        asm!(
            "csrci sstatus, 2",
            "csrw sie, zero",
            "fence rw, rw",
            "fence.i",
            "jr {entry}",
            entry = in(reg) entry,
            in("a0") info,
            in("a1") satp,
            in("a2") hart,
            options(noreturn, nostack),
        )
    }
}
