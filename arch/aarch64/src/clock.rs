// SPDX-License-Identifier: BSD-2-Clause
//! The generic timer: the virtual counter as the clock, and this CPU's
//! virtual timer (EL1) as its event timer.

use core::arch::asm;

use hal::clock::{Clock, ET_ONESHOT, ET_PERCPU, EventTimer};

use crate::cpu::read_sysreg;

/// The counter frequency in Hz.
pub fn frequency() -> u64 {
    read_sysreg!("cntfrq_el0")
}

/// The clock ([`Clock`]).
#[derive(Debug)]
pub struct CpuClock;

impl Clock for CpuClock {
    #[inline]
    fn counter() -> u64 {
        let v: u64;
        // SAFETY: reading the counter is harmless. The ISB has it wait for
        // the branches before it, and so for the loads they depend on
        // (`get_cntxct`).
        unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nostack)) };
        v
    }

    /// The virtual count without the `ISB` of [`Clock::counter`]: the read may be
    /// taken a few instructions early (FreeBSD's `get_cyclecount`), which an
    /// accounting timestamp does not mind and a context switch's bookkeeping
    /// cannot afford to wait for: the `ISB` drains the pipeline.
    #[inline]
    fn counter_unordered() -> u64 {
        let v: u64;
        // SAFETY: reading the counter is harmless.
        unsafe { asm!("mrs {}, cntvct_el0", out(reg) v, options(nostack, nomem, preserves_flags)) };
        v
    }

    /// Arms this CPU's virtual timer for `count` (fires at once if it
    /// has passed).
    #[inline]
    fn set_deadline(count: u64) {
        // SAFETY: programming this CPU's own timer.
        unsafe {
            asm!(
                "msr cntv_cval_el0, {}",
                "msr cntv_ctl_el0, {}",
                "isb",
                in(reg) count,
                in(reg) 1u64,
                options(nostack),
            );
        }
    }

    /// Disarms this CPU's virtual timer (masks its output so the level
    /// interrupt drops).
    #[inline]
    fn quiet() {
        // SAFETY: as above.
        unsafe { asm!("msr cntv_ctl_el0, {}", "isb", in(reg) 2u64, options(nostack)) };
    }

    /// `VDSO_TH_ALGO_ARM_GENTIM`.
    const VDSO_ALGORITHM: u32 = 1;

    fn timecounter_shift(_: u64) -> u32 {
        0
    }

    fn timecounter(_: u32) -> (&'static str, i32) {
        ("ARM MPCore Timecounter", 1000)
    }

    fn event_timer(frequency: u64) -> EventTimer {
        EventTimer {
            name: "ARM MPCore Eventtimer",
            quality: 1000,
            flags: ET_ONESHOT | ET_PERCPU,
            frequency,
        }
    }
}
