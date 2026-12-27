// SPDX-License-Identifier: BSD-2-Clause
//! Floating-point state: `f0`-`f31` (the D extension) and `fcsr`.
//!
//! The kernel is built soft-float and never touches these registers, so the
//! scheduler saves and restores them only for threads that use them. The
//! unit starts off for user mode (`sstatus.FS`): a thread's first
//! floating-point instruction is an illegal instruction, which starts it
//! ([`start`], FreeBSD's `PCB_FP_STARTED`), and only a thread that has
//! started it has the registers in its signal frames.
//!
//! `sstatus.FS` is the running thread's for as long as it runs, in the kernel
//! too: the trap entry leaves it alone, and the return takes it from the CPU
//! and not from the frame. A thread's save area says whether it has started
//! the unit; [`save`] records it and [`restore`] puts it back.
//!
//! The vector registers stay off (`sstatus.VS`): a vector instruction is an
//! illegal instruction, and `AT_HWCAP` does not list them.
//!
//! Behavior reference: `fpe_state_save` and its like in
//! sys/riscv/riscv/swtch.S, `do_trap_user` (trap.c).

use core::arch::asm;

use hal::fpstate::FpUnit;

use crate::cpu::{SSTATUS_FS, read_csr};

/// `sstatus.FS`: the registers are as last saved or loaded.
const FS_CLEAN: u64 = 2 << 13;

/// Bytes from one register to the next in a save area: `struct fpreg`'s, whose
/// upper halves are for the Q extension and zero.
pub const STRIDE: usize = 16;
/// Where `fcsr` is in a save area (8 bytes).
pub const CONTROL_OFFSET: usize = 32 * STRIDE;
/// Where a save area says whether its thread has started the unit (8 bytes).
const STARTED_OFFSET: usize = CONTROL_OFFSET + 8;
/// Bytes in a save area.
const AREA_SIZE: usize = STARTED_OFFSET + 8;

pub(crate) const fn area_size() -> usize {
    AREA_SIZE
}

/// The kernel's view of all this.
#[derive(Debug)]
pub struct Fpu;

impl FpUnit for Fpu {
    /// `cpu_copy_thread` copies the control block, registers and all.
    const THREADS_INHERIT: bool = true;

    unsafe fn init_cpu(_: bool) {
        // Off, with the other extension state (VS, bits 9 and 10).
        // SAFETY: the kernel uses neither.
        unsafe { asm!("csrc sstatus, {}", in(reg) SSTATUS_FS | 3 << 9, options(nostack)) };
    }

    /// Every CPU has the D extension: FreeBSD's userland needs it.
    fn cpus_agree() -> bool {
        true
    }

    fn set_loader(_: fn() -> bool) {}

    fn describe(out: &mut dyn core::fmt::Write) -> core::fmt::Result {
        write!(
            out,
            "double precision floating point, {AREA_SIZE} byte save areas"
        )
    }
}

/// Whether the current thread has started the unit. Only a user thread's
/// answer means anything (a kernel thread runs with whatever the CPU's last
/// user thread left).
#[must_use]
pub fn started() -> bool {
    read_csr!("sstatus") & SSTATUS_FS != 0
}

/// Whether the thread whose state `area` holds has started the unit.
#[must_use]
pub fn area_started(area: &[u8]) -> bool {
    area[STARTED_OFFSET] != 0
}

/// Sets whether the thread whose state `area` holds has started the unit.
pub fn set_started(area: &mut [u8], started: bool) {
    area[STARTED_OFFSET..AREA_SIZE].copy_from_slice(&u64::from(started).to_ne_bytes());
}

/// Turns the unit on, or off, for the current thread.
fn turn(on: bool) {
    // SAFETY: the kernel does not use the unit.
    unsafe {
        asm!("csrc sstatus, {}", in(reg) SSTATUS_FS, options(nostack));
        if on {
            asm!("csrs sstatus, {}", in(reg) FS_CLEAN, options(nostack));
        }
    }
}

/// The state every thread starts with: the registers and `fcsr` zero.
static INITIAL: [u64; AREA_SIZE / 8] = {
    let mut a = [0; AREA_SIZE / 8];
    a[STARTED_OFFSET / 8] = 1;
    a
};

/// Starts the unit for the current thread, on its first floating-point
/// instruction (an illegal instruction from user mode). `false` if it had
/// started it: then the instruction really is illegal.
#[must_use]
pub fn start() -> bool {
    if started() {
        return false;
    }
    // SAFETY: a state of a save area's size, "started"; the registers are
    // the current thread's, which could not have used them. A switch in
    // between saves "not started" and loads that, and this goes on.
    unsafe { restore((&raw const INITIAL).cast()) };
    true
}

/// Fills `area` with the initial state: not started.
///
/// # Safety
///
/// `area` is [`area_size`] writable bytes, 8-byte aligned.
pub(crate) unsafe fn init_area(area: *mut u8) {
    // SAFETY: per the contract.
    unsafe { core::ptr::write_bytes(area, 0, AREA_SIZE) };
}

/// A forked child's state is its parent's, started or not (`cpu_fork`).
///
/// # Safety
///
/// None needed: nothing changes.
pub(crate) unsafe fn fork_area(_: *mut u8) {}

/// `f0` to `f31` to or from `{a}`.
macro_rules! registers {
    ($insn:literal, $a:expr, $($options:tt)*) => {
        asm!(
            ".option push",
            ".option arch, +d",
            concat!($insn, " f0, 0({a})"), concat!($insn, " f1, 16({a})"),
            concat!($insn, " f2, 32({a})"), concat!($insn, " f3, 48({a})"),
            concat!($insn, " f4, 64({a})"), concat!($insn, " f5, 80({a})"),
            concat!($insn, " f6, 96({a})"), concat!($insn, " f7, 112({a})"),
            concat!($insn, " f8, 128({a})"), concat!($insn, " f9, 144({a})"),
            concat!($insn, " f10, 160({a})"), concat!($insn, " f11, 176({a})"),
            concat!($insn, " f12, 192({a})"), concat!($insn, " f13, 208({a})"),
            concat!($insn, " f14, 224({a})"), concat!($insn, " f15, 240({a})"),
            concat!($insn, " f16, 256({a})"), concat!($insn, " f17, 272({a})"),
            concat!($insn, " f18, 288({a})"), concat!($insn, " f19, 304({a})"),
            concat!($insn, " f20, 320({a})"), concat!($insn, " f21, 336({a})"),
            concat!($insn, " f22, 352({a})"), concat!($insn, " f23, 368({a})"),
            concat!($insn, " f24, 384({a})"), concat!($insn, " f25, 400({a})"),
            concat!($insn, " f26, 416({a})"), concat!($insn, " f27, 432({a})"),
            concat!($insn, " f28, 448({a})"), concat!($insn, " f29, 464({a})"),
            concat!($insn, " f30, 480({a})"), concat!($insn, " f31, 496({a})"),
            ".option pop",
            a = in(reg) $a,
            options($($options)*),
        )
    };
}

/// Saves the current thread's registers to `area`, and whether it has started
/// the unit. The registers stay as they are: a caller may go on running the
/// thread, as fork and signal delivery do.
///
/// # Safety
///
/// As for [`init_area`].
pub(crate) unsafe fn save(area: *mut u8) {
    // SAFETY: per the contract; the offsets are in the area. The unit is on
    // where it is used.
    unsafe {
        let words = area.cast::<u64>();
        if !started() {
            init_area(area);
            return;
        }
        registers!("fsd", area, nostack);
        let control: u64;
        asm!("csrr {}, 0x003", out(reg) control, options(nomem, nostack));
        words.add(CONTROL_OFFSET / 8).write(control);
        words.add(STARTED_OFFSET / 8).write(1);
    }
    turn(true);
}

/// Loads the current thread's registers from `area`, or turns the unit off if
/// the area's thread has not started it.
///
/// # Safety
///
/// As for [`save`]; `area` holds a state from [`save`] or [`init_area`].
pub(crate) unsafe fn restore(area: *const u8) {
    // SAFETY: per the contract.
    unsafe {
        let words = area.cast::<u64>();
        if words.add(STARTED_OFFSET / 8).read() == 0 {
            turn(false);
            return;
        }
        turn(true);
        registers!("fld", area, nostack, readonly);
        asm!("csrw 0x003, {}", in(reg) words.add(CONTROL_OFFSET / 8).read(), options(nostack));
    }
    turn(true);
}

/// Self-test support: starts the unit, loads `f0`-`f31` from `pattern`, calls
/// `between`, and stores them to `out`. Each buffer holds 32 registers of
/// [`STRIDE`] bytes, of which the first 8 are used.
///
/// # Safety
///
/// The calling thread has floating-point state (the scheduler saves it across
/// `between`).
pub unsafe fn load_call_store(pattern: &[u8; 512], out: &mut [u8; 512], between: extern "C" fn()) {
    let _ = start();
    // SAFETY: per the contract. The kernel is soft-float: neither the
    // compiler's code between the blocks nor `between` touches the
    // registers, and only a context switch could change them. A switch
    // between `start` and here keeps the unit on.
    unsafe {
        registers!("fld", pattern.as_ptr(), nostack, readonly);
        between();
        registers!("fsd", out.as_mut_ptr(), nostack);
    }
}
