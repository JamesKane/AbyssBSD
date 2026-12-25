// SPDX-License-Identifier: BSD-2-Clause
//! The floating-point and vector registers of user threads, as far as the
//! kernel itself has to know (docs/kernel/isa-seam.md §5, contract 4). Saving and
//! loading them is the scheduler's, through `hal::fpu`.
//!
//! Each `arch/<isa>` crate implements [`FpUnit`] on a type without data,
//! `fpu::Fpu`. Nothing here has a default that could be wrong for a new
//! architecture: it has to answer.
//!
//! Behavior reference: `fpuinit` (sys/amd64/amd64/fpu.c), `vfp_init`,
//! `sve_init` (sys/arm64/arm64/vfp.c), `cpu_copy_thread` (vm_machdep.c).

/// An architecture's floating-point unit.
pub trait FpUnit {
    /// Whether a thread made by `thr_new` or `thr_create` starts with its
    /// creator's registers (amd64; riscv's as last saved) or with the initial state (arm64:
    /// `vfp_new_thread`). A forked child always has its parent's.
    const THREADS_INHERIT: bool;

    /// Turns the unit on for this CPU, for user mode and for the
    /// scheduler's saves and loads.
    ///
    /// # Safety
    ///
    /// Call once per CPU, before any thread with such registers runs on it;
    /// the boot CPU (`boot`) first, as it sizes the save areas.
    unsafe fn init_cpu(boot: bool);

    /// Whether every CPU started so far saves what the boot CPU's areas
    /// hold. A CPU that does not may run no user thread.
    fn cpus_agree() -> bool;

    /// Takes the function that loads the running thread's registers when it
    /// uses the unit while they are not loaded; it returns false if the
    /// thread has none. Without `hal::fpu::LAZY` that never happens.
    fn set_loader(load: fn() -> bool);

    /// Says what was found, for the boot messages.
    ///
    /// # Errors
    ///
    /// `out`'s.
    fn describe(out: &mut dyn core::fmt::Write) -> core::fmt::Result;
}
