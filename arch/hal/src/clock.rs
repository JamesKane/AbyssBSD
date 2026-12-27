// SPDX-License-Identifier: BSD-2-Clause
//! The CPU's own counter and each CPU's one-shot timer on it
//! (docs/kernel/isa-seam.md §5, contract 5).
//!
//! Each `arch/<isa>` crate implements [`Clock`] on a type without data,
//! `clock::CpuClock`, and the kernel's `time` calls it by that name. Nothing
//! here has a default that could be wrong for a new architecture: it has to
//! answer.
//!
//! Behavior reference: sys/x86/x86/tsc.c, sys/x86/x86/local_apic.c,
//! sys/arm/arm/generic_timer.c, sys/riscv/riscv/timer.c.

/// `ET_FLAGS_PERIODIC`: it can fire at an interval by itself.
pub const ET_PERIODIC: i32 = 1;
/// `ET_FLAGS_ONESHOT`.
pub const ET_ONESHOT: i32 = 2;
/// `ET_FLAGS_PERCPU`: each CPU has its own.
pub const ET_PERCPU: i32 = 4;
/// `ET_FLAGS_C3STOP`: it stops in deep idle states.
pub const ET_C3STOP: i32 = 8;

/// An event timer as `kern.eventtimer` shows it (`struct eventtimer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventTimer {
    pub name: &'static str,
    pub quality: i32,
    /// `ET_*`.
    pub flags: i32,
    /// In Hz.
    pub frequency: u64,
}

/// One counter, which every CPU reads the same, and on each CPU a
/// timer that interrupts it when the counter reaches a value.
pub trait Clock {
    /// The counter, read after every earlier load whose value the program
    /// has branched on: a reading made after another CPU's was seen, and
    /// looked at, is not less than it. That is what the time of day is made
    /// of. (amd64's waits for every earlier load.) No order with stores, and
    /// what comes after may start before the reading.
    fn counter() -> u64;

    /// The counter, read as early as the oldest load that still waits for
    /// its value: for bookkeeping that cannot afford the wait
    /// (`cpu_ticks`). It may be less than a reading of another CPU's that has
    /// been seen already, by some hundred cycles: subtract with saturation.
    fn counter_unordered() -> u64;

    /// Has this CPU's timer interrupt it once at `count`, at once if that
    /// has passed, in place of what it was set to before. The interrupt is
    /// the interrupt controller's to turn on.
    fn set_deadline(count: u64);

    /// After the timer's interrupt, when nothing more is wanted of it: makes
    /// sure that it does not come again. (arm64's and riscv's is there for
    /// as long as the count is past the deadline.)
    fn quiet();

    /// How libc is to read the counter (`VDSO_TH_ALGO_*`, the timehands'
    /// `th_algo`). 0 has it make a system call.
    const VDSO_ALGORITHM: u32;

    /// How far right the counter is shifted to be the 32-bit timecounter,
    /// for one of `frequency` Hz. It is an ABI: a program's libc reads the
    /// counter itself (`th_x86_shift`; 0 where there is no such field).
    fn timecounter_shift(frequency: u64) -> u32;

    /// The timecounter's name and quality, if it is shifted by `shift`
    /// (`kern.timecounter`).
    fn timecounter(shift: u32) -> (&'static str, i32);

    /// The event timer (`kern.eventtimer`), for a counter of `frequency` Hz.
    fn event_timer(frequency: u64) -> EventTimer;
}

/// Measures `counter` against `reference`, a counter of `hz` that wraps at
/// `mask`, over at least `ticks` of the latter: `counter`'s rate in Hz.
///
/// What passed is read from both, never taken to be what was asked for: an
/// SMI, or a virtual CPU not running, may make the wait longer. Each end is
/// the quickest of a few readings of `reference` between two of `counter`,
/// for the same reason. A wait past a whole turn of `reference` still
/// measures wrong; callers take the median of several.
pub fn measure(
    mut counter: impl FnMut() -> u64,
    mut reference: impl FnMut() -> u32,
    mask: u32,
    hz: u64,
    ticks: u32,
) -> u64 {
    let mut both = || {
        let mut best = (u64::MAX, 0, 0);
        for _ in 0..4 {
            let before = counter();
            let r = reference();
            let took = counter().wrapping_sub(before);
            if took < best.0 {
                best = (took, before.wrapping_add(took / 2), r);
            }
        }
        (best.1, best.2)
    };
    let (c0, r0) = both();
    loop {
        let (c1, r1) = both();
        let passed = r1.wrapping_sub(r0) & mask;
        if passed >= ticks.max(1) {
            let rate = u128::from(c1.wrapping_sub(c0)) * u128::from(hz) / u128::from(passed);
            return u64::try_from(rate).unwrap_or(u64::MAX);
        }
        core::hint::spin_loop();
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::measure;

    const HZ: u64 = 3_579_545;
    const TSC: u64 = 3_800_000_000;

    /// Measures over 10 ms from `start` ns, each reading taking 1 us, and
    /// the reading numbered `stalled` 5 ms more.
    fn run(start: u64, mask: u32, stalled: u64) -> u64 {
        let (now, reads) = (Cell::new(start), Cell::new(0));
        let step = || {
            reads.set(reads.get() + 1);
            now.set(
                now.get()
                    + if reads.get() == stalled {
                        5_001_000
                    } else {
                        1000
                    },
            );
            now.get()
        };
        let at = |ns: u64, hz: u64| u128::from(ns) * u128::from(hz) / 1_000_000_000;
        measure(
            || u64::try_from(at(step(), TSC)).unwrap(),
            || u32::try_from(at(step(), HZ) & u128::from(mask)).unwrap(),
            mask,
            HZ,
            35_795,
        )
    }

    /// Wherever the CPU is held up, the rate is right to 100 ppm.
    #[test]
    fn a_stall_does_not_change_the_measured_rate() {
        for stalled in 0..11_000 {
            let hz = run(7, 0xff_ffff, stalled);
            assert!(
                hz.abs_diff(TSC) < TSC / 10_000,
                "{hz} with {stalled} stalled"
            );
        }
    }

    #[test]
    fn the_reference_may_wrap() {
        // 24 bits at 3.58 MHz turn over after 4.687 s; 32 bits after 1200 s.
        for (start, mask) in [(4_680_000_000, 0xff_ffff), (1_199_860_000_000, u32::MAX)] {
            let hz = run(start, mask, 0);
            assert!(hz.abs_diff(TSC) < TSC / 10_000, "{hz}");
        }
    }
}
