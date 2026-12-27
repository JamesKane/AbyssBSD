// SPDX-License-Identifier: BSD-2-Clause
//! One access to a device register, in the order the kernel's code has it.
//!
//! What drivers and locks rely on is that a register access stays where it
//! is between the memory accesses around it: a descriptor is written before
//! the doorbell, a status is read before the data it announces, and a
//! register written under a lock is written before the lock is let go. On
//! x86 uncached accesses keep that order by themselves. On arm64 the
//! barriers of locks and atomics cover device accesses too, and drivers add
//! `hal::dma`'s where memory and a doorbell must be ordered.
//!
//! On riscv64 device accesses are a class of their own (`i` and `o` beside
//! `r` and `w`), which neither Rust's fences nor its atomics name. So each
//! access has its fences here. FreeBSD does the same in its atomics, whose
//! fences name every class (sys/riscv/include/atomic.h).

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

/// A fence between classes of accesses.
macro_rules! fence {
    ($classes:literal) => {
        #[cfg(all(target_arch = "riscv64", target_os = "none"))]
        // SAFETY: a barrier; no memory or register effects.
        unsafe {
            core::arch::asm!(
                concat!("fence ", $classes),
                options(nostack, preserves_flags)
            );
        }
    };
}

/// Reads the register at `p`: after the memory accesses before it, and
/// before every access after it.
///
/// # Safety
///
/// `p` is mapped, aligned, and valid for a volatile read, whose effect on
/// the device the caller wants.
#[inline(always)]
#[must_use]
pub unsafe fn read<T: Copy>(p: *const T) -> T {
    fence!("rw, i");
    // SAFETY: per the contract.
    let v = unsafe { p.read_volatile() };
    fence!("i, iorw");
    v
}

/// Writes the register at `p`: after the memory accesses before it, and
/// before every access after it. (That the device has it by then takes a
/// read back, as anywhere.)
///
/// # Safety
///
/// `p` is mapped, aligned, and valid for a volatile write, whose effect on
/// the device the caller wants.
#[inline(always)]
pub unsafe fn write<T: Copy>(p: *mut T, v: T) {
    fence!("rw, o");
    // SAFETY: per the contract.
    unsafe { p.write_volatile(v) };
    fence!("o, iorw");
}
