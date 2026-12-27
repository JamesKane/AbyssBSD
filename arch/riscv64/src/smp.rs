// SPDX-License-Identifier: BSD-2-Clause
//! Starting the other CPUs with the firmware's `hart_start`.
//!
//! A started CPU begins at `abyss_ap_start`'s physical address with
//! translation off, and its [`ApBoot`]'s physical address as its argument
//! (`entry.rs`). It turns the kernel's tables on and calls [`ap_start`] on its
//! own stack.
//!
//! Behavior reference: sys/riscv/riscv/mp_machdep.c.

use crate::cpu::CpuBlock;

/// Read by the entry assembly with translation off, at fixed offsets.
#[repr(C)]
#[derive(Debug)]
pub struct ApBoot {
    /// The `satp` value of the kernel's tables (`mmu::satp`).
    pub satp: u64,
    /// The CPU's initial stack pointer (kernel virtual).
    pub stack_top: u64,
    /// The [`ApStart`] address (kernel virtual).
    pub arg: u64,
}

/// What a starting CPU needs once running at kernel addresses.
#[repr(C)]
#[derive(Debug)]
pub struct ApStart {
    /// The logical CPU number to take.
    pub cpu: u32,
    /// The CPU's per-CPU block, its own for good.
    pub block: *mut CpuBlock,
}

unsafe extern "C" {
    fn abyss_ap_start();
}

/// The virtual address of the entry point; the kernel converts it to
/// physical for the firmware.
#[must_use]
pub fn entry_point() -> u64 {
    abyss_ap_start as *const () as u64
}

/// The first Rust code on a started CPU.
pub(crate) extern "C" fn ap_start(start: u64) -> ! {
    // SAFETY: the kernel keeps `start` and the block alive and dedicated to
    // this CPU; we run once, with interrupts masked, at kernel addresses.
    unsafe {
        let s = &*(start as *const ApStart);
        crate::cpu::init_cpu(&mut *s.block, s.cpu);
        crate::trap::init_cpu();
        crate::abyss_ap_main()
    }
}
