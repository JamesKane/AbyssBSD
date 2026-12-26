// SPDX-License-Identifier: BSD-2-Clause
//! The `time` counter, which every CPU reads the same, and each CPU's timer
//! on it: `stimecmp` where the CPUs have it (Sstc), else a call to the
//! firmware.
//!
//! The counter's frequency is the firmware's to say (ACPI's RHCT):
//! [`set_frequency`].
//!
//! Behavior reference: sys/riscv/riscv/timer.c.

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hal::clock::{Clock, ET_ONESHOT, ET_PERCPU, EventTimer};

static FREQUENCY: AtomicU64 = AtomicU64::new(0);
/// Every CPU has `stimecmp`.
static COMPARE: AtomicBool = AtomicBool::new(false);

/// The counter's ticks a second, 0 until [`set_frequency`].
#[must_use]
pub fn frequency() -> u64 {
    FREQUENCY.load(Ordering::Relaxed)
}

/// Says what the counter's frequency is. Before the first use of the clock.
pub fn set_frequency(hz: u64) {
    FREQUENCY.store(hz, Ordering::Relaxed);
}

/// Has the timer set through `stimecmp`: only where every CPU has Sstc, or
/// the next deadline is an illegal instruction.
pub fn use_compare(on: bool) {
    COMPARE.store(on, Ordering::Relaxed);
}

/// The CPU's clock.
#[derive(Debug)]
pub struct CpuClock;

impl Clock for CpuClock {
    #[inline]
    fn counter() -> u64 {
        let v: u64;
        // SAFETY: a fence and a read of the counter. The counter is device
        // input to the memory model: `fence r, i` has earlier loads done
        // before it.
        unsafe { asm!("fence r, i", "rdtime {}", out(reg) v, options(nostack)) };
        v
    }

    #[inline]
    fn counter_unordered() -> u64 {
        crate::cpu::read_csr!("time")
    }

    #[inline]
    fn set_deadline(count: u64) {
        if COMPARE.load(Ordering::Relaxed) {
            // SAFETY: only this CPU's timer changes; the CPUs have the
            // register (`use_compare`), 0x14d.
            unsafe { asm!("csrw 0x14d, {}", in(reg) count, options(nostack)) };
        } else {
            crate::sbi::set_timer(count);
        }
    }

    /// The interrupt is there for as long as the count is past the
    /// deadline: the next one is never.
    #[inline]
    fn quiet() {
        Self::set_deadline(u64::MAX);
    }

    /// `VDSO_TH_ALGO_RISCV_RDTIME`.
    const VDSO_ALGORITHM: u32 = 1;

    fn timecounter_shift(_: u64) -> u32 {
        0
    }

    fn timecounter(_: u32) -> (&'static str, i32) {
        ("RISC-V Timecounter", 1000)
    }

    fn event_timer(frequency: u64) -> EventTimer {
        EventTimer {
            name: "RISC-V Eventtimer",
            quality: 1000,
            flags: ET_ONESHOT | ET_PERCPU,
            frequency,
        }
    }
}
