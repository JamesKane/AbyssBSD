// SPDX-License-Identifier: BSD-2-Clause
//! The time-stamp counter as the clock, and the local APIC's timer.

use core::arch::asm;
use core::sync::atomic::{AtomicU8, Ordering};

use hal::clock::{Clock, ET_C3STOP, ET_ONESHOT, ET_PERCPU, ET_PERIODIC, EventTimer};

use crate::{apic, cpu};

/// The clock ([`Clock`]).
#[derive(Debug)]
pub struct CpuClock;

/// How [`Clock::counter`] keeps `rdtsc` after earlier loads. `lfence` will
/// do until [`init`], while there is one CPU (AMD's need not wait at one).
static ORDER: AtomicU8 = AtomicU8::new(LFENCE);
const LFENCE: u8 = 0;
/// `rdtscp` waits for them by itself.
const RDTSCP: u8 = 1;
const MFENCE: u8 = 2;

/// Chooses how the counter is read (`init_TSC_tc`): with `rdtscp` if there is
/// one, else behind `mfence` on AMD's CPUs and `lfence` on others. Call on
/// the boot CPU; the others are taken to be alike.
pub fn init() {
    use core::arch::x86_64::__cpuid;
    let extended = __cpuid(0x8000_0000).eax;
    let order = if extended >= 0x8000_0001 && __cpuid(0x8000_0001).edx & (1 << 27) != 0 {
        RDTSCP
    } else {
        // "AuthenticAMD" and "HygonGenuine", by their first letters.
        match &__cpuid(0).ebx.to_le_bytes() {
            b"Auth" | b"Hygo" => MFENCE,
            _ => LFENCE,
        }
    };
    ORDER.store(order, Ordering::Relaxed);
}

impl Clock for CpuClock {
    #[inline]
    fn counter() -> u64 {
        let (lo, hi): (u32, u32);
        // SAFETY: the reads are unprivileged and change nothing; `rdtscp`,
        // which also writes ECX, is used only where CPUID has it. Neither
        // `nomem` nor `readonly`: the compiler is not to move an earlier
        // load past them either.
        unsafe {
            match ORDER.load(Ordering::Relaxed) {
                RDTSCP => asm!(
                    "rdtscp",
                    out("eax") lo, out("edx") hi, out("ecx") _,
                    options(nostack, preserves_flags)
                ),
                MFENCE => asm!(
                    "mfence", "rdtsc",
                    out("eax") lo, out("edx") hi,
                    options(nostack, preserves_flags)
                ),
                _ => asm!(
                    "lfence", "rdtsc",
                    out("eax") lo, out("edx") hi,
                    options(nostack, preserves_flags)
                ),
            }
        }
        u64::from(hi) << 32 | u64::from(lo)
    }

    #[inline]
    fn counter_unordered() -> u64 {
        cpu::timestamp()
    }

    #[inline]
    fn set_deadline(count: u64) {
        apic::set_deadline(count);
    }

    /// Both one-shot modes disarm themselves.
    #[inline]
    fn quiet() {}

    /// `VDSO_TH_ALGO_X86_TSC`.
    const VDSO_ALGORITHM: u32 = 1;

    /// The count has to fit in 31 bits a second (`tsc_shift` is 1).
    fn timecounter_shift(frequency: u64) -> u32 {
        (u64::BITS - frequency.leading_zeros()).saturating_sub(31)
    }

    fn timecounter(shift: u32) -> (&'static str, i32) {
        (
            if shift > 0 { "TSC-low" } else { "TSC" },
            if cpu::tsc_invariant() { 1000 } else { 800 },
        )
    }

    fn event_timer(frequency: u64) -> EventTimer {
        let always = cpu::apic_timer_always_running();
        EventTimer {
            name: "LAPIC",
            quality: if always { 600 } else { 100 },
            flags: ET_PERIODIC | ET_ONESHOT | ET_PERCPU | if always { 0 } else { ET_C3STOP },
            frequency: apic::timer_frequency(frequency),
        }
    }
}
