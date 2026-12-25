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
