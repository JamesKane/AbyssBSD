// SPDX-License-Identifier: BSD-2-Clause
//! Faults from user mode become signals (FreeBSD's `trap` and
//! `trapsignal`), with FreeBSD's signal, `si_code`, address, and trap
//! number for each kind of fault.
//!
//! A page fault the VM did not resolve is asked again for why: nothing
//! mapped (`SEGV_MAPERR`), the wrong access (`SEGV_ACCERR`), or past the
//! end of a file (`SIGBUS`).
//!
//! What a trap means is each architecture's to say, as FreeBSD's `trap.c` is
//! one file for each machine: [`UserTrap`] is what it has to answer, in
//! `x86_64.rs` and `aarch64.rs` beside this file. What follows from the answer
//! is the same everywhere, and here (docs/kernel/isa-seam.md §5.3).
//!
//! Behavior reference: sys/amd64/amd64/trap.c, sys/arm64/arm64/trap.c,
//! sys/kern/kern_sig.c (`trapsignal`).

use abi::signal::code::*;
use abi::signal::*;
use sched::Sleepable;
use vm::fault::{Access, FaultError};

use super::{handle, post_thread};
use crate::arch::trap::TrapFrame;
use crate::proc::Process;

/// What a trap from user mode turned out to be.
pub(super) enum Cause {
    /// The architecture settled it, and the thread goes on where `frame`
    /// says: an instruction emulated, or a register file now there to use.
    Settled,
    /// An access the VM has not resolved. Any address, the kernel's and
    /// those no table can map included: the VM says what is wrong with it.
    Page {
        /// The address the access was to, which the signal reports.
        address: u64,
        /// What it was for. Cache maintenance is a read, whatever the CPU
        /// calls it: it needs no more.
        access: Access,
    },
    /// One instruction ran, and the CPU trapped because it was told to. A
    /// debugger's step ends with it; otherwise the program stepped itself.
    #[cfg_attr(target_arch = "riscv64", allow(dead_code))]
    Step,
    /// Any other fault of the program's.
    Signal {
        /// `si_signo`.
        sig: u32,
        /// `si_code`.
        code: i32,
        /// `si_addr`.
        addr: u64,
    },
}

impl Cause {
    pub(super) const fn signal(sig: u32, code: i32, addr: u64) -> Self {
        Self::Signal { sig, code, addr }
    }
}

/// What the kernel asks of an architecture about a trap from user mode, once
/// the VM had its turn at a page fault (or at once, for the kinds the first
/// handler leaves: [`Cause::Page`] asks the VM in any case). Implemented on the `arch` crate's
/// `TrapReport`.
///
/// The answers are FreeBSD's for the machine, and they differ between machines
/// where nobody would expect it (a breakpoint's address, the signal for an
/// unknown trap). `tests/user/traps.c` checks them, on FreeBSD as well.
pub(super) trait UserTrap {
    /// `si_trapno`: the machine's number for the trap, as FreeBSD counts them.
    fn number(&self) -> i32;

    /// Says what the trap was, or settles it. Called once for each trap, in
    /// the thread that took it, which may sleep; its FP registers are still
    /// the user's. `frame` is what the thread goes on with, the report's own
    /// until somebody changes it.
    ///
    /// Where a debugger asks a register which hardware breakpoint or
    /// watchpoint was hit (amd64's `DR6`), that is noted here. Elsewhere the
    /// signal's address says it.
    ///
    /// A trap that says the machine is broken, and not the program, is fatal:
    /// this does not return then.
    fn classify(&self, frame: &mut TrapFrame) -> Cause;
}

/// Why the VM refused `address` for `access`, as a signal and its code
/// (`None`: it resolves now, a race with another thread).
fn page_fault(s: &Sleepable, p: &Process, address: u64, access: Access) -> Option<(u32, i32)> {
    let space = p.space();
    let Some(va) = space.place(address) else {
        return Some((SIGSEGV, SEGV_MAPERR));
    };
    Some(match space.fault(s, va, access) {
        Ok(()) => return None,
        Err(FaultError::NotMapped) => (SIGSEGV, SEGV_MAPERR),
        Err(FaultError::Protection) => (SIGSEGV, SEGV_ACCERR),
        Err(FaultError::PastEnd) => (SIGBUS, BUS_OBJERR),
        Err(FaultError::OutOfMemory) => (SIGBUS, BUS_OOMERR),
    })
}

/// A fault from user mode the VM did not resolve (the `user_trap` hook,
/// FreeBSD's `trapsignal`): its signal is delivered at once if the
/// process catches it and does not block it (the `sigfastblock` word
/// notwithstanding). Otherwise, if it is blocked or ignored, it goes back
/// to its default action so the process cannot fault forever, and is
/// posted.
pub(crate) fn trap(s: &Sleepable, report: &crate::arch::TrapReport, frame: &mut TrapFrame) {
    let Some(t) = crate::uthread::UserThread::current() else {
        return;
    };
    let p = alloc::sync::Arc::clone(t.process());
    let (sig, code, addr) = match report.classify(frame) {
        Cause::Settled => return,
        Cause::Page { address, access } => match page_fault(s, &p, address, access) {
            Some((sig, code)) => (sig, code, address),
            None => return,
        },
        Cause::Step => {
            crate::ptrace::step_done(&t, frame);
            (SIGTRAP, TRAP_TRACE, report.pc())
        }
        Cause::Signal { sig, code, addr } => (sig, code, addr),
    };
    let info = Siginfo {
        si_signo: sig.cast_signed(),
        si_code: code,
        si_addr: addr,
        si_trapno: report.number(),
        ..Siginfo::default()
    };
    let action = p.signals.lock().action(sig);
    let blocked = t.sig.lock().mask.has(sig);
    // A traced process's go by the debugger (`trapsignal`).
    if action.sa_handler > SIG_IGN && !blocked && !p.is_traced() {
        if !handle(s, &t, frame, sig, &info, &action, None) {
            drop(t);
            drop(p);
            super::kill_self(s, SIGILL);
        }
        return;
    }
    if blocked || action.sa_handler == SIG_IGN {
        t.sig.lock().mask.remove(sig);
        p.signals.lock().reset(sig);
    }
    let _ = post_thread(&t, info);
}
