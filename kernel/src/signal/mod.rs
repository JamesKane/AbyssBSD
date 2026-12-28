// SPDX-License-Identifier: BSD-2-Clause
//! Signals: posting, delivery on the way back to user mode, default
//! actions, job control's stops, and the sleeps a signal interrupts.
//!
//! - **Posting** ([`post`]) does at once what cannot wait. `SIGCONT`
//!   continues a stopped process and cancels pending stops; a stop
//!   cancels a pending `SIGCONT`, and stops the process there and then if
//!   that is its action; `SIGKILL` ends a stop. A signal the
//!   process ignores is dropped; the rest are queued with their
//!   `siginfo`, and the thread is interrupted unless it blocks the signal.
//! - **Delivery** happens in the process's own thread on its way back to
//!   user mode ([`user_return`], FreeBSD's `ast`). Each deliverable
//!   signal, lowest number first, is ignored, stops the process, ends it,
//!   or gets a frame on the user stack that runs its handler and returns
//!   through `sigreturn` (the trampoline is in the shared page).
//! - **Sleeps** a signal interrupts ([`sleep`]) end with `EINTR`, or with
//!   `ERESTART` when the handler has `SA_RESTART`, which re-executes the
//!   system call after the handler returns. A stop happens in place: the
//!   sleep goes on once the process continues.
//! - **Faults** ([`trap`]) are delivered at once if caught; one that is
//!   blocked or ignored is reset to its default action, so a faulting
//!   process cannot loop.
//! - libthr's `sigfastblock` word blocks everything but `SIGKILL` and
//!   `SIGSTOP` while it is nonzero; a signal held back by it sets the
//!   word's pending bit, and libthr's `SIGFASTBLOCK_UNBLOCK` brings it in.
//!
//! Each thread has its mask, alternate stack, `sigfastblock` word, and
//! the signals sent to it (faults, `thr_kill`); the process has the
//! dispositions and the signals sent to it as a whole, which go to the
//! first thread that does not block them (`sigtd`), or to another if it
//! blocks them before they are delivered. Stops stop every thread.
//!
//! Behavior reference: sys/kern/kern_sig.c, sys/kern/subr_sleepqueue.c.

#[cfg(target_arch = "riscv64")]
#[path = "riscv64.rs"]
mod machdep;
#[cfg(target_arch = "aarch64")]
#[path = "aarch64.rs"]
mod machdep;
#[cfg(target_arch = "x86_64")]
#[path = "x86_64.rs"]
mod machdep;
pub(crate) mod sigio;
mod trap;

pub(crate) use machdep::{get_context, prepare_context};
pub(crate) use process::signal::{Signals, ThreadSignals, cant_mask, valid};
pub(crate) use trap::trap;

use alloc::sync::Arc;

use abi::errno::Errno;
use abi::signal::*;
use abi::thr::{SIGFASTBLOCK_FLAGS, SIGFASTBLOCK_PEND};
use process::job::Resumed;
use process::signal::*;
use sched::{Sleepable, WaitQueue};

use core::ptr;

use crate::arch::trap::TrapFrame;
use crate::proc::{Exit, Mode, Process, Suspension};
use crate::time::Wait;
use crate::uaccess::UserPtr;
use crate::uthread::UserThread;
use hal::frame::UserFrame;

/// `ast` work bits: signals to look at, and a frame the kernel rewrote
/// (amd64 must then return with `iretq`, which restores every register).
pub(crate) const AST_SIGNAL: u32 = 1;
pub(crate) const AST_FULL_RESTORE: u32 = 2;
/// I/O port access to give (`KDENABIO`) or take away (`KDDISABIO`).
const AST_IO_ON: u32 = 4;
const AST_IO_OFF: u32 = 8;
/// A stop or single-threading wants the thread at the boundary.
pub(crate) const AST_SUSPEND: u32 = 16;
/// ktrace records are queued for the way out (`TDA_KTRACE`).
pub(crate) const AST_KTRACE: u32 = 64;
/// The debugger had the process exit (`TDA_ASYNC_EXIT`).
pub(crate) const AST_EXIT: u32 = 128;

/// `kern.sigqueue`'s limit and count.
static LIMITS: Limits = Limits::new();

/// `kern.signosys`: whether a number that is no system call also raises
/// `SIGSYS` (`kern_nosys`).
pub(crate) static SIGNOSYS: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(1);

/// Adds `kern.sigqueue` and `kern.signosys`.
pub(crate) fn sysctl_init(s: &Sleepable) {
    use core::sync::atomic::Ordering::Relaxed;
    use sysctl::{Number, Value};
    crate::sysctl::with(s, |t| {
        let kern = t.child(t.root(), "kern").expect("kern node");
        t.add_writable(
            kern,
            Number::Auto,
            "signosys",
            "Send SIGSYS on return from invalid syscall",
            0,
            Value::Int(alloc::boxed::Box::new(|| SIGNOSYS.load(Relaxed))),
            sysctl::int_writer(|v| {
                SIGNOSYS.store(v, Relaxed);
                Ok(())
            }),
        )
        .expect("kern.signosys");
        t.add_writable(
            kern,
            Number::Fixed(34),
            "logsigexit",
            "Log processes quitting on abnormal signals to syslog(3)",
            0,
            Value::Int(alloc::boxed::Box::new(|| {
                i32::from(LOGSIGEXIT.load(Relaxed))
            })),
            sysctl::int_writer(|v| {
                LOGSIGEXIT.store(v != 0, Relaxed);
                Ok(())
            }),
        )
        .expect("kern.logsigexit");
        let q = t
            .add_node(kern, Number::Auto, "sigqueue", "POSIX real time signal")
            .expect("kern.sigqueue");
        t.add_writable(
            q,
            Number::Auto,
            "max_pending_per_proc",
            "Max pending signals per proc",
            0,
            Value::Int(alloc::boxed::Box::new(|| {
                i32::try_from(LIMITS.max.load(Relaxed)).unwrap_or(i32::MAX)
            })),
            sysctl::int_writer(|v| {
                LIMITS.max.store(usize::try_from(v).unwrap_or(0), Relaxed);
                Ok(())
            }),
        )
        .expect("kern.sigqueue.max_pending_per_proc");
        t.add_value(
            q,
            Number::Auto,
            "preallocate",
            "Preallocated signal memory size",
            Value::int(1024),
        )
        .expect("kern.sigqueue.preallocate");
        t.add_value(
            q,
            Number::Auto,
            "overflow",
            "Number of signals overflew",
            Value::Int(alloc::boxed::Box::new(|| LIMITS.overflows.load(Relaxed))),
        )
        .expect("kern.sigqueue.overflow");
        t.add_value(
            q,
            Number::Auto,
            "alloc_fail",
            "signals failed to be allocated",
            Value::int(0),
        )
        .expect("kern.sigqueue.alloc_fail");
        for (name, descr, flag) in [
            (
                "sig_discard_ign",
                "Discard ignored signals on delivery, otherwise queue them to the target queue",
                &DISCARD_IGN,
            ),
            (
                "wait_dequeue_sigchld",
                "Dequeue SIGCHLD on wait(2) for live process",
                &WAIT_DEQUEUE_SIGCHLD,
            ),
        ] {
            t.add_writable(
                kern,
                Number::Auto,
                name,
                descr,
                0,
                Value::U8(alloc::boxed::Box::new(|| u8::from(flag.load(Relaxed)))),
                // `SYSCTL_BOOL`: any nonzero byte is true.
                sysctl::u8_writer(|v| {
                    flag.store(v != 0, Relaxed);
                    Ok(())
                }),
            )
            .expect(name);
        }
    });
}

/// A copy of this thread's FP/SIMD registers (the kernel never uses
/// them, so the live ones are the user's), in the save-area format.
pub(crate) struct FpuImage {
    ptr: core::ptr::NonNull<u8>,
    len: usize,
}

const _: () = assert!(hal::fpu::ALIGN >= align_of::<u64>());

impl FpuImage {
    fn layout(len: usize) -> core::alloc::Layout {
        core::alloc::Layout::from_size_align(len.max(16), hal::fpu::ALIGN)
            .unwrap_or(core::alloc::Layout::new::<u8>())
    }

    /// The registers as they are now, or `None` without memory.
    pub(crate) fn saved() -> Option<Self> {
        let len = hal::fpu::area_size();
        let ptr = match core::ptr::NonNull::new(
            Self::cache_slot().swap(core::ptr::null_mut(), core::sync::atomic::Ordering::Acquire),
        ) {
            Some(p) => {
                // As fresh: XSAVE leaves most of its header alone
                // (XCOMP_BV and the reserved bytes must read as zero to be
                // loaded again).
                // SAFETY: a cached area of `len` bytes, now ours alone.
                unsafe { core::ptr::write_bytes(p.as_ptr(), 0, len) };
                p
            }
            None => {
                // SAFETY: a nonzero size and a valid alignment.
                let fresh = unsafe { alloc::alloc::alloc_zeroed(Self::layout(len)) };
                core::ptr::NonNull::new(fresh)?
            }
        };
        // The thread's state wherever it is: in the registers, or in its
        // area (nothing is loaded to get it).
        // SAFETY: a zeroed area of the size and alignment the HAL needs.
        unsafe { sched::fpu_read(ptr.as_ptr()) };
        Some(Self { ptr, len })
    }

    /// An image of nothing: every byte zero, for a caller that sets all
    /// of it (no registers are saved).
    pub(crate) fn zeroed() -> Option<Self> {
        let len = hal::fpu::area_size();
        let cached =
            Self::cache_slot().swap(core::ptr::null_mut(), core::sync::atomic::Ordering::Acquire);
        let ptr = match core::ptr::NonNull::new(cached) {
            Some(p) => {
                // SAFETY: a cached area of `len` bytes, now ours alone.
                unsafe { core::ptr::write_bytes(p.as_ptr(), 0, len) };
                p
            }
            None => {
                // SAFETY: a nonzero size and a valid alignment.
                let fresh = unsafe { alloc::alloc::alloc_zeroed(Self::layout(len)) };
                core::ptr::NonNull::new(fresh)?
            }
        };
        Some(Self { ptr, len })
    }

    /// This CPU's one cached area: every signal delivered and every
    /// `sigreturn` takes an image and drops it, so they come from here
    /// rather than from the allocator. Atomic, so a thread that moves to
    /// another CPU meanwhile uses that CPU's slot, which is as good.
    fn cache_slot() -> &'static core::sync::atomic::AtomicPtr<u8> {
        static CACHE: [core::sync::atomic::AtomicPtr<u8>; hal::MAX_CPUS] =
            [const { core::sync::atomic::AtomicPtr::new(core::ptr::null_mut()) }; hal::MAX_CPUS];
        &CACHE[hal::cpu_id().0 as usize % hal::MAX_CPUS]
    }

    /// Replaces the image with the initial state.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    pub(super) fn reset(&mut self) {
        // SAFETY: an area of the size and alignment the HAL needs.
        unsafe { hal::fpu::init(self.ptr.as_ptr()) };
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        // SAFETY: `len` initialized bytes, ours.
        unsafe { core::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }

    /// The image as 64-bit words, for moving registers a word at a time:
    /// the kernel's arm64 target makes no unaligned access, so a word read
    /// out of the byte view is eight byte loads.
    #[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
    pub(super) fn words(&self) -> &[u64] {
        // SAFETY: the area is `len` initialized bytes, aligned to
        // `hal::fpu::ALIGN` (at least a word's), ours.
        unsafe { core::slice::from_raw_parts(self.ptr.as_ptr().cast::<u64>(), self.len / 8) }
    }

    /// [`Self::words`], to write.
    #[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
    pub(super) fn words_mut(&mut self) -> &mut [u64] {
        // SAFETY: as `words`, borrowed mutably.
        unsafe { core::slice::from_raw_parts_mut(self.ptr.as_ptr().cast::<u64>(), self.len / 8) }
    }

    pub(super) fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, borrowed mutably.
        unsafe { core::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }

    /// Makes the image the thread's FP state.
    ///
    /// # Safety
    ///
    /// The image must be one the CPU loads without faulting: a saved or
    /// initial state, changed only in ways the caller checked.
    pub(crate) unsafe fn load(&self) {
        // Loaded now if the registers are the thread's, else kept for its
        // first instruction.
        // SAFETY: per the contract.
        unsafe { sched::fpu_write(self.ptr.as_ptr()) };
    }
}

impl Drop for FpuImage {
    fn drop(&mut self) {
        // Back to this CPU's cache if it is empty (every image has the
        // one size, `area_size`).
        if Self::cache_slot()
            .compare_exchange(
                core::ptr::null_mut(),
                self.ptr.as_ptr(),
                core::sync::atomic::Ordering::Release,
                core::sync::atomic::Ordering::Relaxed,
            )
            .is_ok()
        {
            return;
        }
        // SAFETY: allocated in `saved` with this layout.
        unsafe { alloc::alloc::dealloc(self.ptr.as_ptr(), Self::layout(self.len)) };
    }
}

/// A context checked and put in a frame (`prepare_context`), with what
/// else it sets for the thread that loads it: its FP state, and on amd64
/// its FS base.
pub(crate) struct Prepared {
    /// Checked to load without faulting.
    fpu: Option<FpuImage>,
    tls: Option<u64>,
    /// The second thread register (amd64's GS base).
    tls2: Option<u64>,
}

impl Prepared {
    /// The user thread pointer it sets, if any.
    pub(crate) const fn tls(&self) -> Option<u64> {
        self.tls
    }

    /// The second user thread register it sets, if any.
    pub(crate) const fn tls2(&self) -> Option<u64> {
        self.tls2
    }

    /// Loads it into the current thread.
    pub(crate) fn load(self) {
        if let Some(f) = &self.fpu {
            // SAFETY: `prepare_context` checked the image as the CPU will.
            unsafe { f.load() };
        }
        // SAFETY: canonical user addresses; the kernel does not use the
        // thread registers.
        unsafe {
            if let Some(t) = self.tls {
                hal::user::set_tls(t);
            }
            if let Some(t) = self.tls2 {
                hal::user::set_tls2(t);
            }
        }
    }
}

/// Checks `mc` and loads it into `frame` and the current thread (`sigreturn`,
/// `setcontext`). On an error nothing has changed.
pub(crate) fn set_context(
    frame: &mut TrapFrame,
    mc: &abi::ucontext::Mcontext,
) -> Result<(), Errno> {
    prepare_context(frame, mc, false)?.load();
    Ok(())
}

/// What `sendsig` needs to build a handler's frame.
pub(super) struct Delivery<'a> {
    pub(super) sig: u32,
    pub(super) info: &'a Siginfo,
    pub(super) action: &'a Sigaction,
    /// The mask `sigreturn` restores.
    pub(super) mask: Sigset,
    pub(super) altstack: StackT,
    /// The trampoline in the shared page.
    pub(super) trampoline: u64,
}

impl Delivery<'_> {
    /// Whether the handler runs on the alternate stack, and the context's
    /// `uc_stack` (whose flags say where the thread was).
    pub(super) fn stack(&self, sp: u64) -> (Option<u64>, StackT) {
        let st = &self.altstack;
        let enabled = st.ss_flags & SS_DISABLE == 0;
        let on = enabled && sp.wrapping_sub(st.ss_sp) < st.ss_size;
        let switch = enabled && !on && self.action.sa_flags & SA_ONSTACK != 0;
        let flags = if !enabled {
            SS_DISABLE
        } else if on {
            SS_ONSTACK
        } else {
            0
        };
        (
            switch.then(|| st.ss_sp.wrapping_add(st.ss_size)),
            StackT {
                ss_flags: flags,
                ..*st
            },
        )
    }
}

/// A signal sent by a process (`kill`).
pub(crate) fn user_info(sig: u32, from: i32, code: i32) -> Siginfo {
    Siginfo {
        si_signo: sig.cast_signed(),
        si_code: code,
        si_pid: from,
        // The sender's real uid (`ksi_uid`).
        si_uid: Process::with_current(|p| p.cred().ruid).unwrap_or(0),
        ..Siginfo::default()
    }
}

/// The thread to take `sig`, sent to `p` (FreeBSD's `sigtd`): the
/// current thread if it is `p`'s and does not block it, else the first
/// that does not, else the first. `None` for a process with no threads.
fn sigtd(p: &Process, sig: u32) -> Option<Arc<UserThread>> {
    sigtd_masked(p, sig).map(|(t, _)| t)
}

/// [`sigtd`], and whether the thread it found has `sig` blocked (only
/// the last resort, the first thread, has).
fn sigtd_masked(p: &Process, sig: u32) -> Option<(Arc<UserThread>, bool)> {
    let mine = UserThread::current()
        .filter(|t| ptr::eq(t.process().as_ref(), p) && !t.sig.lock().mask.has(sig));
    if let Some(t) = mine {
        return Some((t, false));
    }
    let mut pick = None;
    p.each_thread(|t| {
        if t.sig.lock().mask.has(sig) {
            return true;
        }
        pick = Some(Arc::clone(t));
        false
    });
    match pick {
        Some(t) => Some((t, false)),
        None => p.first_thread().map(|t| (t, true)),
    }
}

/// Drops every pending signal of `set` sent to `p` or to any of its
/// threads (FreeBSD's `sigqueue_delete_set_proc`); `st` is `p`'s, locked.
fn discard_everywhere(p: &Process, st: &mut Signals, set: Sigset) {
    st.discard(None, set);
    p.each_thread(|t| {
        st.discard(Some(&mut t.sig.lock()), set);
        true
    });
}

/// Drops every pending `sig` sent to thread `t` itself.
pub(crate) fn discard_thread(t: &UserThread, sig: u32) {
    let mut st = t.process().signals.lock();
    st.discard(Some(&mut t.sig.lock()), set_of(&[sig]));
}

/// Drops every pending `sig` sent to process `p` as a whole.
pub(crate) fn discard_process(p: &Process, sig: u32) {
    p.signals.lock().discard(None, set_of(&[sig]));
}

/// Puts a signal the debugger saw back at the head (`sigqueue_add` with
/// `KSI_HEAD`): on thread `t`'s queue, or with none the process's; and has
/// it looked at.
pub(crate) fn requeue(p: &Process, t: Option<&UserThread>, info: Siginfo, handed_on: bool) {
    let how = How::PutBack { handed_on };
    match t {
        Some(t) => {
            {
                let mut st = p.signals.lock();
                // One from `sigqueue` that finds no room is lost, as on FreeBSD.
                let _ = st.add(Some(&mut t.sig.lock()), info, how, &LIMITS);
            }
            t.interrupt(AST_SIGNAL);
        }
        None => {
            let _ = p.signals.lock().add(None, info, how, &LIMITS);
            if let Some(t) = sigtd(p, info.si_signo.cast_unsigned()) {
                t.interrupt(AST_SIGNAL);
            }
        }
    }
}

/// Sends `sig`, which the debugger chose, to the thread of `p` that takes
/// it (`sigtd`, `tdsendsignal` with `KSI_PTRACE`): it goes to its action
/// without stopping again. Returns that thread.
pub(crate) fn post_from_debugger(p: &Arc<Process>, sig: u32) -> Option<Arc<UserThread>> {
    let td2 = sigtd(p, sig)?;
    let _ = send_as(p, Some(&td2), user_info(sig, 0, code::SI_USER), true);
    Some(td2)
}

/// Tells `parent` that zombie `z`, now its child, exited: `SIGCHLD`, and
/// its `wait` looks again.
pub(crate) fn notify_exit(parent: &Arc<Process>, z: &Process) {
    post_exit(parent, z);
    parent.child_changed();
}

/// `SIGCHLD` for `parent` with zombie `z`'s own status
/// (`childproc_exited`).
pub(crate) fn post_exit(parent: &Arc<Process>, z: &Process) {
    let (c, status) = match z.how_ended() {
        Exit::Code(c) => (code::CLD_EXITED, c),
        Exit::Dumped(sig) => (code::CLD_DUMPED, sig.cast_signed()),
        Exit::Signal(sig) => (code::CLD_KILLED, sig.cast_signed()),
    };
    let _ = post(
        parent,
        Siginfo {
            si_signo: SIGCHLD.cast_signed(),
            si_code: c,
            si_pid: z.pid(),
            si_uid: z.cred().ruid,
            si_status: status,
            ..Siginfo::default()
        },
    );
}

/// Sets `sig`'s action in `p` (`sigaction`), and returns the old one;
/// pending signals whose delivery now does nothing are dropped, the
/// process's and its threads'.
pub(crate) fn set_action(p: &Process, sig: u32, a: &Sigaction) -> Result<Sigaction, Errno> {
    let mut st = p.signals.lock();
    let old = st.action(sig);
    st.set_action(sig, a)?;
    if st.discards(sig) {
        discard_everywhere(p, &mut st, set_of(&[sig]));
    }
    Ok(old)
}

/// Sends `info.si_signo` to `p` (FreeBSD's `tdsendsignal` without a
/// thread): it is queued for the process, and [`sigtd`]'s pick is
/// interrupted. Fails only when a real-time signal's queue is full.
pub(crate) fn post(p: &Arc<Process>, info: Siginfo) -> Result<(), Errno> {
    send(p, None, info)
}

/// Sends `info.si_signo` to thread `t` (`tdsendsignal` with a thread:
/// `thr_kill`, faults, `SIGPIPE`): it is queued for that thread.
pub(crate) fn post_thread(t: &Arc<UserThread>, info: Siginfo) -> Result<(), Errno> {
    send(t.process(), Some(t), info)
}

/// Sends a signal (see [`post`]) and does at once what cannot wait:
/// `SIGCONT` continues a stopped process and cancels pending stops; a stop
/// cancels a pending `SIGCONT`, and stops the process, threads asleep where
/// they are; `SIGKILL` ends a stop. A signal the
/// process ignores is dropped, and one to a zombie succeeds doing nothing.
fn send(p: &Arc<Process>, to: Option<&Arc<UserThread>>, info: Siginfo) -> Result<(), Errno> {
    send_as(p, to, info, false)
}

/// [`send`], for a signal a debugger handed on if `ptrace`.
fn send_as(
    p: &Arc<Process>,
    to: Option<&Arc<UserThread>>,
    info: Siginfo,
    ptrace: bool,
) -> Result<(), Errno> {
    if p.is_zombie() {
        return Ok(());
    }
    let sig = info.si_signo.cast_unsigned();
    crate::event::signal_sent(p, sig);
    let prop = prop(sig);
    // A traced process: `SIGKILL` marks it killed, and the attach's
    // `SIGSTOP` stops it at once (`tdsendsignal`).
    let traced = p.is_traced();
    if traced && !ptrace && crate::ptrace::signal_sent(p, sig, prop & STOP != 0) {
        return Ok(());
    }
    // Decided before taking the signal lock (it reads the process tree).
    let orphaned = prop & TTYSTOP != 0 && crate::proc::pgrp_orphaned(p.pgid());
    let how = if ptrace { How::FromDebugger } else { How::Sent };
    let parent = if prop & STOP != 0 { p.parent() } else { None };
    // Outlives the lock: this may be the last reference to a thread.
    let target;
    let (resumed, interrupt) = {
        let mut st = p.signals.lock();
        // With `kern.sig_discard_ign` off, an ignored signal is queued
        // all the same, for `sigwait` (delivery drops it otherwise).
        let ignored = st.ignored(sig);
        if ignored && DISCARD_IGN.load(core::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        // The thread to tell, and whether it has the signal blocked.
        target = match to {
            Some(t) => Some((Arc::clone(t), t.sig.lock().mask.has(sig))),
            None => sigtd_masked(p, sig),
        };
        let masked = target.as_ref().is_some_and(|(_, m)| *m);
        let default = !ignored && !masked && !st.caught(sig);
        if prop & CONT != 0 {
            discard_everywhere(p, &mut st, stops());
        }
        if prop & STOP != 0 {
            // A terminal's stop does nothing to an orphaned group, not
            // even to a `SIGCONT` that waits.
            if orphaned && default {
                return Ok(());
            }
            discard_everywhere(p, &mut st, set_of(&[SIGCONT]));
            // Before the stop can be told: that `SIGCHLD` stays. A
            // process's signal lock comes before its parent's.
            if p.withdraw_continue()
                && let Some(parent) = &parent
            {
                dequeue_child(parent, p.pid());
            }
            // Stopped already, it has nothing more to do, caught or not.
            if !masked && !traced && p.is_stopped() {
                return Ok(());
            }
            // The stop is the process's from here on, and nothing waits
            // for a thread to take. A `vfork` child has it wait until its
            // parent runs again (`P_PPWAIT`), and one being killed is not
            // held up.
            if default
                && !traced
                && !p.vforked()
                && !st.pending().has(SIGKILL)
                && let Some(changed) = p.begin_stop(sig)
            {
                drop(st);
                p.stop_begun(None, changed);
                return Ok(());
            }
        }
        match to {
            Some(t) => st.add(Some(&mut t.sig.lock()), info, how, &LIMITS)?,
            None => st.add(None, info, how, &LIMITS)?,
        }
        // SIGCONT continues even when caught, blocked, or ignored; SIGKILL
        // ends a stop to end the process.
        // A traced process stays stopped for its debugger.
        let held = traced && p.is_stopped();
        let resumed = if (sig == SIGCONT || sig == SIGKILL) && !held {
            p.resume(sig)
        } else {
            Resumed::No
        };
        if resumed != Resumed::No && sig == SIGCONT && default {
            // It has done all it does.
            match to {
                Some(t) => st.discard(Some(&mut t.sig.lock()), set_of(&[sig])),
                None => st.discard(None, set_of(&[sig])),
            }
            (resumed, None)
        } else {
            // The target looks at its signals on its way out
            // (`signotify`); a stop keeps it asleep, but for a `SIGKILL`
            // to a process not traced (`tdsendsignal`). One held in its
            // sleep leaves that, to look at the signal once it is let go.
            // One making a call for its debugger runs, whatever the
            // process does.
            let stopped = p.is_stopped();
            let notify = target.filter(|(_, masked)| !masked).map(|(t, _)| {
                let wake = !stopped
                    || (sig == SIGKILL && !traced)
                    || t.is_held()
                    || t.dbg.has(crate::ptrace::tdb::INREMOTEREQ);
                (t, wake)
            });
            (resumed, notify)
        }
    };
    if resumed != Resumed::No {
        p.go_on();
    }
    if resumed == Resumed::Told {
        notify_parent(p, code::CLD_CONTINUED, SIGCONT.cast_signed());
    }
    match interrupt {
        Some((t, true)) => t.interrupt(AST_SIGNAL),
        // Without this, a thread that traps while another stops the
        // process would return to user mode with its signal pending.
        Some((t, false)) => t.poke(AST_SIGNAL),
        None => {}
    }
    Ok(())
}

/// Process-directed signals in `blocked`, which a thread no longer takes
/// (it blocked them or left), go to another thread that can (FreeBSD's
/// `reschedule_signals`).
fn reschedule(p: &Process, blocked: Sigset) {
    let pending = p.signals.lock().pending().intersect(blocked);
    if pending.is_empty() {
        return;
    }
    for sig in 1..=SIG_MAXSIG {
        if pending.has(sig)
            && let Some(t) = sigtd(p, sig)
            && !t.sig.lock().mask.has(sig)
        {
            t.interrupt(AST_SIGNAL);
        }
    }
}

/// Tells `child`'s parent of a stop or a continue: its waiters wake, and
/// it gets `SIGCHLD` unless it asked for `SA_NOCLDSTOP`. (An exit:
/// [`post_exit`].)
pub(crate) fn notify_parent(child: &Process, code: i32, status: i32) {
    // A stop or continue is news for its process descriptor too
    // (`childproc_jobstate`).
    crate::event::proc_jobstate(child);
    let Some(parent) = child.parent() else {
        return;
    };
    let nocldstop = parent.signals.lock().action(SIGCHLD).sa_flags & SA_NOCLDSTOP != 0;
    if nocldstop
        && (code == code::CLD_STOPPED || code == code::CLD_TRAPPED || code == code::CLD_CONTINUED)
    {
        parent.child_changed();
        return;
    }
    // The signal first, then the wakeup, as FreeBSD's exit does: a
    // parent waiting with a handler (and no `SA_RESTART`) sees `EINTR`.
    let _ = post(
        &parent,
        Siginfo {
            si_signo: SIGCHLD.cast_signed(),
            si_code: code,
            si_pid: child.pid(),
            si_uid: child.cred().ruid,
            si_status: status,
            ..Siginfo::default()
        },
    );
    parent.child_changed();
}

/// Sends `sig` from the kernel to every process in group `pgid`.
pub(crate) fn post_group(pgid: i32, sig: u32) {
    for p in &crate::proc::group(pgid) {
        let _ = post(p, user_info(sig, 0, code::SI_KERNEL));
    }
}

/// Whether `p` ignores `sig` or the current thread blocks it (a terminal
/// then does not send it, FreeBSD's `tty_wait_background`).
pub(crate) fn ignores_or_blocks(p: &Process, sig: u32) -> bool {
    p.signals.lock().action(sig).sa_handler == SIG_IGN
        || UserThread::with_current(|t| t.sig.lock().mask.has(sig)).unwrap_or(false)
}

/// Whether `p`'s parent asked not to keep zombies (`SIGCHLD` ignored, or
/// `SA_NOCLDWAIT`).
pub(crate) fn parent_reaps_nothing(parent: &Process) -> bool {
    let a = parent.signals.lock().action(SIGCHLD);
    a.sa_handler == SIG_IGN || a.sa_flags & SA_NOCLDWAIT != 0
}

/// What thread `t`'s `sigfastblock` word blocks now (empty without one).
fn fastblocked(t: &UserThread) -> Sigset {
    let ptr = t.sig.lock().fastblock;
    if ptr == 0 {
        return Sigset::default();
    }
    match UserPtr::<u32>::new(ptr).read() {
        Ok(w) if w & !SIGFASTBLOCK_FLAGS != 0 => fastblock_mask(),
        _ => Sigset::default(),
    }
}

/// Marks `t`'s `sigfastblock` word: a signal waits for libthr's unblock.
fn set_fastblock_pending(t: &UserThread) {
    let ptr = t.sig.lock().fastblock;
    let w = UserPtr::<u32>::new(ptr);
    if let Ok(v) = w.read() {
        let _ = w.write(&(v | SIGFASTBLOCK_PEND));
    }
}

/// What to do about the next deliverable signal.
enum Next {
    /// Run its handler.
    Handle(u32, Siginfo, Sigaction, (Sigset, StackT)),
    /// End the process (with the signal's `si_code`).
    Kill(u32, i32),
    /// Stop the process (done in place, after which delivery goes on).
    Stop(u32),
    /// Stop for the debugger to see it first (a traced process).
    Trace(u32, Siginfo),
}

/// What thread `t` of `p`, with signal state `ts`, may act on now, its
/// `sigfastblock` word aside: no stop while a `vfork` parent waits for the
/// process (`P_PPWAIT` in `issignal`).
fn ready(p: &Process, st: &Signals, ts: &ThreadSignals) -> Sigset {
    let ready = st.ready(ts);
    if p.vforked() {
        return ready.minus(stops());
    }
    ready
}

/// Takes the next signal that needs action from those sent to thread `t`
/// or its process (the thread's first), dropping ignored ones on the way.
/// `None` when nothing is deliverable.
fn next(t: &UserThread) -> Option<Next> {
    let p = t.process();
    let fast = fastblocked(t);
    let mut st = p.signals.lock();
    let mut ts = t.sig.lock();
    loop {
        let ready = ready(p, &st, &ts);
        let Some(sig) = ready.minus(fast).first() else {
            // A `sigsuspend` whose signal reached no handler gets its
            // mask back.
            if let Some(m) = ts.saved_mask.take() {
                ts.mask = m;
            }
            if !ready.is_empty() {
                drop(ts);
                drop(st);
                set_fastblock_pending(t);
            }
            return None;
        };
        let (info, handed_on) = st.take(&mut ts, sig).unwrap_or_default();
        // Traced: every signal goes by the debugger first (`sigprocess`),
        // but one it handed on.
        if !handed_on && crate::ptrace::wants_signal(p) {
            return Some(Next::Trace(sig, info));
        }
        let action = st.action(sig);
        if action.sa_handler == SIG_IGN {
            continue;
        }
        if action.sa_handler != SIG_DFL {
            // With the mask `sigreturn` restores and the alternate stack,
            // which `handle` needs: the lock is held here.
            let state = (ts.saved_mask.take().unwrap_or(ts.mask), ts.altstack);
            return Some(Next::Handle(sig, accepted(p, info), action, state));
        }
        let prop = prop(sig);
        if prop & STOP != 0 {
            // A traced process's stops are its debugger's to make.
            if p.is_traced() {
                continue;
            }
            // A terminal's stop does not stop an orphaned group. Whether
            // it is one is looked up only here, the one case that asks
            // (FreeBSD's `issignal` tests `PGRP_ORPHANED` there alone),
            // and with the locks let go: it reads the process table.
            if prop & TTYSTOP != 0 {
                drop(ts);
                drop(st);
                if crate::proc::pgrp_orphaned(p.pgid()) {
                    st = p.signals.lock();
                    ts = t.sig.lock();
                    continue;
                }
            }
            return Some(Next::Stop(sig));
        }
        if prop & IGNORE != 0 {
            continue;
        }
        return Some(Next::Kill(sig, info.si_code));
    }
}

/// Stops the current thread `t`'s process for `sig`: every thread parks
/// until it is continued (or killed); the parent hears once all have.
fn stop(s: &Sleepable, t: &UserThread, sig: u32) {
    let p = t.process();
    if let Some(changed) = p.begin_stop(sig) {
        p.stop_begun(Some(t), changed);
        p.park(s, t);
    }
}

/// The current thread at the user boundary: it parks while the process
/// is stopped or another thread single-threads for exec, and leaves if
/// another single-threads to exit (FreeBSD's `thread_suspend_check(0)`).
/// The caller holds no references (see [`leave`]).
pub(crate) fn suspend_check(s: &Sleepable) {
    loop {
        let leave_now = UserThread::with_current(|t| {
            let p = t.process();
            match p.suspension(t) {
                Suspension::None => Some(false),
                Suspension::Single(Mode::Exit) => Some(true),
                Suspension::Stop | Suspension::Single(Mode::Boundary) => {
                    p.park(s, t);
                    None
                }
            }
        });
        match leave_now {
            Some(None) => {}
            Some(Some(true)) => leave(s),
            _ => return,
        }
    }
}

/// Ends the current thread, which another's single-threading sent away.
/// Nothing on the caller's stack may hold a reference: it never unwinds.
fn leave(s: &Sleepable) -> ! {
    if let Some(t) = UserThread::current() {
        // Its exit is a debugger's event (`kern_thr_exit`).
        crate::ptrace::thread_exit(s, &t);
        crate::umtx::thread_exit(s, &t);
        t.process().remove_thread(&t, false);
        Process::thread_exit(t);
    }
    sched::exit()
}

/// After thread `t` left its process: the signals sent to it go, and
/// those sent to the process that it did not block go to another thread
/// (FreeBSD's `tdsigcleanup`).
pub(crate) fn thread_gone(t: &UserThread) {
    let all = Sigset {
        bits: [u32::MAX; SIG_WORDS],
    };
    let unblocked = {
        let mut st = t.process().signals.lock();
        let mut ts = t.sig.lock();
        st.discard(Some(&mut ts), all);
        let u = all.minus(ts.mask);
        ts.mask = all;
        u
    };
    reschedule(t.process(), unblocked);
}

/// The kernel's last word before a thread returns to user mode (the
/// `user_return` hook): pending signals. Interrupts masked on entry and
/// exit. Returns whether the frame was rewritten.
#[inline]
pub(crate) fn user_return(frame: &mut TrapFrame) -> bool {
    // Nothing to do, nearly always: the work is kept out of line, so a
    // system call's way out is this test.
    let rewritten = sched::current().ast_pending() && user_return_work(frame);
    // A debugger's single step, for the thread going out.
    frame.sync_step();
    rewritten
}

/// [`user_return`] with work pending.
#[inline(never)]
fn user_return_work(frame: &mut TrapFrame) -> bool {
    // `ast_prep` counts a trap.
    crate::vmmeter::COUNTS.count_masked(crate::vmmeter::Count::Traps as usize);
    let t = sched::current();
    let mut rewritten = false;
    // Where a debugger finds this thread's registers if it stops on the
    // way out.
    let had_ast = t.ast_pending();
    if had_ast {
        UserThread::with_current(|u| {
            u.dbg.entered(frame);
            // SAFETY: the thread's own, on its way back to user mode:
            // this runs under the trap or system call exit (or a new
            // thread's start, which has borrowed none), after the entry's
            // handler returned, so no borrow of the credential is live
            // (`ast_prep`'s `thread_cow_update`).
            unsafe { u.cred_entered() };
        });
    }
    while t.ast_pending() {
        let bits = t.take_ast();
        hal::irq::enable();
        // SAFETY: a thread on its way back to user mode holds nothing.
        let s = unsafe { Sleepable::assume() };
        if bits & AST_FULL_RESTORE != 0 {
            rewritten = true;
        }
        // Before any signal: the exit asked for first is the outcome.
        if bits & AST_EXIT != 0
            && let Some(code) = crate::ptrace::exit_asked()
        {
            Process::exit_current(&s, crate::proc::Exit::Code(code));
        }
        if bits & (AST_IO_ON | AST_IO_OFF) != 0 {
            machdep::set_io_access(frame, bits & AST_IO_ON != 0);
            rewritten = true;
        }
        if bits & (AST_SIGNAL | AST_SUSPEND) != 0 {
            // At the boundary while signals are acted on (`ast_sig`): a
            // debugger may make calls in the thread (`PT_SC_REMOTE`).
            let boundary = UserThread::with_current(|u| {
                let was = u.dbg.has(crate::ptrace::tdb::BOUNDARY);
                u.dbg.set(crate::ptrace::tdb::BOUNDARY);
                was
            });
            rewritten |= deliver(&s, frame);
            if boundary == Some(false) {
                UserThread::with_current(|u| u.dbg.clear(crate::ptrace::tdb::BOUNDARY));
            }
        }
        if bits & AST_KTRACE != 0 {
            crate::ktrace::user_return(&s);
        }
        let _ = hal::irq::disable();
    }
    // The call's arguments are gone for a debugger from here on
    // (`ast_sig` clears `td_sa.code`).
    if had_ast {
        UserThread::with_current(|u| u.set_syscall_code(0));
    }
    rewritten
}

/// Gives the current thread access to the I/O ports (`KDENABIO`), or
/// takes it away (`KDDISABIO`), as it returns to user mode: on amd64,
/// IOPL 3 in its flags (FreeBSD sets `PSL_IOPL` in `td_frame`); aarch64
/// has no ports.
///
/// # Errors
///
/// `EPERM` without `PRIV_IO`, or above securelevel 0.
pub(crate) fn io_access(on: bool) -> Result<(), Errno> {
    if on {
        let cred = crate::fs::cred_arc();
        cred.priv_check(crate::cred::Priv::Io)?;
        cred.securelevel_gt(0)?;
    }
    sched::current().request_ast(if on { AST_IO_ON } else { AST_IO_OFF });
    Ok(())
}

/// Acts on every deliverable signal, after any suspension. Returns
/// whether a handler's frame was built.
fn deliver(s: &Sleepable, frame: &mut TrapFrame) -> bool {
    let me = sched::current();
    let mut built = false;
    loop {
        // Cleared before looking, so a signal posted after the look
        // interrupts the next sleep.
        me.clear_interrupted();
        suspend_check(s);
        let Some(t) = UserThread::current() else {
            return false;
        };
        match next(&t) {
            // (`next` gave a `sigsuspend` its mask back.)
            None => return built,
            // Nothing on this stack may keep a reference.
            Some(Next::Kill(sig, code)) => {
                if crate::ktrace::point(abi::ktrace::KTR_PSIG) {
                    let mask = {
                        let ts = t.sig.lock();
                        ts.saved_mask.unwrap_or(ts.mask)
                    };
                    crate::ktrace::psig(sig, SIG_DFL, &mask, code);
                }
                drop(t);
                kill_self(s, sig)
            }
            Some(Next::Stop(sig)) => stop(s, &t, sig),
            Some(Next::Trace(sig, info)) => crate::ptrace::signal_stop(s, &t, sig, info),
            Some(Next::Handle(sig, info, action, state)) => {
                if !handle(s, &t, frame, sig, &info, &action, Some(state)) {
                    drop(t);
                    kill_self(s, SIGILL);
                }
                built = true;
            }
        }
    }
}

/// `kern.sig_discard_ign`: whether a signal sent to a process that
/// ignores it is dropped at once, even while a thread waits for it in
/// `sigwait`.
pub(crate) static DISCARD_IGN: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(true);

/// `kern.wait_dequeue_sigchld`: whether `wait` reporting a live child's
/// stop or continue also takes that child's pending `SIGCHLD`.
pub(crate) static WAIT_DEQUEUE_SIGCHLD: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(true);

/// Takes `child`'s state-change `SIGCHLD` from `p`'s queue, if pending
/// (`sigqueue_take(p->p_ksi)`).
pub(crate) fn dequeue_child(p: &Process, child: i32) {
    p.signals.lock().take_child(child);
}

/// `kern.logsigexit`: whether a process a core-dumping signal ends is
/// logged, unless it says otherwise (`PROC_LOGSIGEXIT_CTL`).
pub(crate) static LOGSIGEXIT: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(true);

/// Ends the current process by `sig` (FreeBSD's `sigexit`). A signal
/// that dumps core does so with the other threads stopped at the
/// boundary (`thread_single(SINGLE_NO_EXIT)`; if another thread is
/// single-threading, there is no dump), and is logged as
/// `kern.logsigexit` or the process's `PROC_LOGSIGEXIT_CTL` says. The
/// caller holds no references: nothing on a stack that never unwinds may
/// keep them.
pub(crate) fn kill_self(s: &Sleepable, sig: u32) -> ! {
    let mut how = Exit::Signal(sig);
    if prop(sig) & CORE != 0 {
        let outcome = UserThread::with_current(|t| {
            let p = t.process();
            p.single(s, t, crate::proc::Mode::Boundary).ok()?;
            let dumped = crate::coredump::dump(s, t, sig);
            use crate::proc::p2;
            let f2 = p.flag2.load(core::sync::atomic::Ordering::Relaxed);
            let log = if f2 & p2::LOGSIGEXIT_CTL == 0 {
                LOGSIGEXIT.load(core::sync::atomic::Ordering::Relaxed)
            } else {
                f2 & p2::LOGSIGEXIT_ENABLE != 0
            };
            if log {
                let c = p.cred();
                let comm = p.with_comm(|n| alloc::string::String::from_utf8_lossy(n).into_owned());
                let (pid, jid, uid) = (p.pid(), c.jail_id(), c.uid);
                // `log(LOG_INFO, ...)`, for syslogd.
                let info = abi::syslog::LOG_INFO;
                match &dumped {
                    Ok(()) => crate::klog::log(info, format_args!(
                        "pid {pid} ({comm}), jid {jid}, uid {uid}: exited on signal {sig} (core dumped)\n"
                    )),
                    Err(e) => crate::klog::log(info, format_args!(
                        "pid {pid} ({comm}), jid {jid}, uid {uid}: exited on signal {sig} (no core dump - {})\n",
                        e.reason()
                    )),
                }
            }
            Some(dumped.is_ok())
        })
        .flatten();
        if outcome == Some(true) {
            how = Exit::Dumped(sig);
        }
    }
    Process::exit_current(s, how)
}

/// Builds `sig`'s handler frame on the user stack and updates thread
/// `t`'s mask (FreeBSD's `postsig`). Returns `false` if the frame cannot
/// be written: the caller ends the process with `SIGILL` (dropping its
/// references first, see [`kill_self`]).
#[must_use]
fn handle(
    _s: &Sleepable,
    t: &UserThread,
    frame: &mut TrapFrame,
    sig: u32,
    info: &Siginfo,
    action: &Sigaction,
    state: Option<(Sigset, StackT)>,
) -> bool {
    let p = t.process();
    // The mask `sigreturn` restores and the alternate stack: `next`'s,
    // taken under its lock, or looked up here (a trap's signal).
    let (mask, altstack) = state.unwrap_or_else(|| {
        let mut ts = t.sig.lock();
        (ts.saved_mask.take().unwrap_or(ts.mask), ts.altstack)
    });
    if crate::ktrace::point(abi::ktrace::KTR_PSIG) {
        crate::ktrace::psig(sig, action.sa_handler, &mask, info.si_code);
    }
    let d = Delivery {
        sig,
        info,
        action,
        mask,
        altstack,
        trampoline: crate::shared_page::sigcode_address(p.layout().shared_page),
    };
    if machdep::sendsig(frame, &d).is_err() {
        kprintln!(
            "pid {}: cannot write a signal frame for signal {sig}; killing it",
            p.pid()
        );
        return false;
    }
    // `postsig_done`'s `ru_nsignals`.
    sched::current().tally(sched::Tally::Signal);
    let blocked = {
        let mut st = p.signals.lock();
        let mut ts = t.sig.lock();
        let old = ts.mask;
        let mut m = old.union(action.sa_mask);
        if action.sa_flags & SA_NODEFER == 0 {
            m.add(sig);
        }
        ts.mask = m.minus(cant_mask());
        if action.sa_flags & SA_RESETHAND != 0 && sig != SIGILL && sig != SIGTRAP {
            st.reset(sig);
        }
        // Only what is pending for the process and newly blocked here
        // can need another thread.
        st.pending().intersect(ts.mask.minus(old))
    };
    if !blocked.is_empty() {
        reschedule(p, blocked);
    }
    true
}

/// After the current thread `t` unblocked signals or changed its pending
/// set: a deliverable one is looked at before user mode, and ends the next
/// interruptible sleep (a signal posted while blocked interrupted
/// nothing).
pub(crate) fn recheck(t: &UserThread) {
    let deliverable = {
        let st = t.process().signals.lock();
        let ts = t.sig.lock();
        !st.ready(&ts).is_empty()
    };
    if deliverable {
        sched::current_thread().interrupt(AST_SIGNAL);
    }
}

/// Sets the current thread `t`'s mask to `mask` (less what cannot be
/// blocked), as `sigprocmask` and contexts do; returns the old one.
/// Process-directed signals it now blocks go to another thread.
pub(crate) fn set_mask(t: &UserThread, mask: Sigset) -> Sigset {
    // One look under the locks: the mask changes, and what follows from
    // it (FreeBSD's `kern_sigprocmask` does both under the process lock).
    let (old, blocked, deliverable) = {
        let st = t.process().signals.lock();
        let mut ts = t.sig.lock();
        let old = ts.mask;
        ts.mask = mask.minus(cant_mask());
        let pending = st.pending();
        (
            old,
            // Pending for the process and newly blocked here: another
            // thread's to take.
            pending.intersect(ts.mask.minus(old)),
            !st.ready(&ts).is_empty(),
        )
    };
    if !blocked.is_empty() {
        reschedule(t.process(), blocked);
    }
    // As `recheck`: a deliverable one is looked at before user mode.
    if deliverable {
        sched::interrupt_current(AST_SIGNAL);
    }
    old
}

/// Why an interrupted sleep ended, if a signal must be handled
/// (FreeBSD's `sleepq_catch_signals`): `EINTR`, or `ERESTART` for a
/// handler with `SA_RESTART`; also `EINTR` when another thread
/// single-threads to exit, and `ERESTART` to exec, so this one gets to
/// the boundary. `None` means sleep on: what interrupted it was blocked,
/// ignored, or a stop (done here, in place).
/// Whether the running thread's process has `SIGKILL` pending: a sleep that
/// nothing else interrupts (one for memory) ends for it.
pub(crate) fn killed_pending() -> bool {
    UserThread::current().is_some_and(|t| {
        t.process()
            .signals
            .lock()
            .pending()
            .has(abi::signal::SIGKILL)
    })
}

pub(crate) fn interruption(s: &Sleepable) -> Option<Errno> {
    interrupted_by(s).0
}

/// [`interruption`] in a call the debugger makes in `t` (`PT_SC_REMOTE`):
/// a signal ends the sleep and stays where it is, for the debugger to see
/// once the process goes on (`TDB_INREMOTEREQ` in `issignal`). The stop
/// the process is in does not count (`thread_suspend_check_needed`).
fn remote_interruption(p: &Process, t: &UserThread) -> Option<Errno> {
    sched::current().clear_interrupted();
    if matches!(p.suspension(t), Suspension::Single(Mode::Exit)) {
        return Some(Errno::EINTR);
    }
    let st = p.signals.lock();
    let ts = t.sig.lock();
    let ready = st.ready(&ts);
    let sig = ready.first()?;
    Some(
        if st.caught(sig) && st.action(sig).sa_flags & SA_RESTART != 0 {
            Errno::ERESTART
        } else {
            Errno::EINTR
        },
    )
}

/// [`interruption`], and whether the process stopped (and has been
/// continued) meanwhile.
fn interrupted_by(s: &Sleepable) -> (Option<Errno>, bool) {
    let Some(t) = UserThread::current() else {
        return (None, false);
    };
    let p = t.process();
    let me = sched::current();
    let mut stopped = false;
    if t.dbg.has(crate::ptrace::tdb::INREMOTEREQ) {
        return (remote_interruption(p, &t), false);
    }
    loop {
        me.clear_interrupted();
        match p.suspension(&t) {
            Suspension::None => {}
            Suspension::Single(Mode::Exit) => return (Some(Errno::EINTR), stopped),
            Suspension::Single(Mode::Boundary) => return (Some(Errno::ERESTART), stopped),
            Suspension::Stop => {
                p.park(s, &t);
                stopped = true;
                continue;
            }
        }
        let fast = fastblocked(&t);
        let mut st = p.signals.lock();
        let mut ts = t.sig.lock();
        let ready = ready(p, &st, &ts);
        let Some(sig) = ready.minus(fast).first() else {
            return (None, stopped);
        };
        // Traced: the debugger sees it here, in the sleep (`cursig`).
        if !st.next_handed_on(&ts, sig) && crate::ptrace::wants_signal(p) {
            let (info, _) = st.take(&mut ts, sig).unwrap_or_default();
            drop(ts);
            drop(st);
            crate::ptrace::signal_stop(s, &t, sig, info);
            continue;
        }
        let action = st.action(sig);
        if st.discards(sig) {
            st.discard(Some(&mut ts), set_of(&[sig]));
            st.discard(None, set_of(&[sig]));
            continue;
        }
        if action.sa_handler == SIG_DFL && prop(sig) & STOP != 0 {
            let _ = st.take(&mut ts, sig);
            drop(ts);
            drop(st);
            // An orphaned group's terminal stops are dropped (looked up
            // here, with the locks let go).
            let orphaned = prop(sig) & TTYSTOP != 0 && crate::proc::pgrp_orphaned(p.pgid());
            if !orphaned && !p.is_traced() {
                stop(s, &t, sig);
                stopped = true;
            }
            continue;
        }
        // Delivery happens on the way out; the thread looks again there.
        me.request_ast(AST_SIGNAL);
        let e = if st.caught(sig) && action.sa_flags & SA_RESTART != 0 {
            Errno::ERESTART
        } else {
            Errno::EINTR
        };
        return (Some(e), stopped);
    }
}

/// How a [`sleep`] ended without a signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Woke {
    /// The condition held.
    Done,
    TimedOut,
}

/// Whether the current thread has something to do at the boundary first: a
/// signal to handle, a stop, another thread's single-threading
/// (`sig_intr`). Not in a call the debugger makes in it, which signals
/// leave alone.
pub(crate) fn is_due() -> bool {
    UserThread::with_current(|t| {
        let p = t.process();
        !t.dbg.has(crate::ptrace::tdb::INREMOTEREQ)
            && (p.suspension(t) != Suspension::None || {
                let fast = fastblocked(t);
                let st = p.signals.lock();
                let ready = ready(p, &st, &t.sig.lock());
                ready.minus(fast).first().is_some()
            })
    })
    .unwrap_or(false)
}

/// [`crate::time::wait_interruptible`], in which a stop holds a user thread
/// without waking it. The caller goes on with [`interruption`] if it was
/// interrupted, where it parks if it was not held.
pub(crate) fn wait_stoppable(
    s: &Sleepable,
    q: &WaitQueue,
    mut cond: impl FnMut() -> bool,
    ns: Option<u64>,
) -> Wait {
    let mut wait = || crate::time::wait_interruptible(s, q, &mut cond, ns);
    match UserThread::with_current(|t| t.asleep(s, &mut wait)) {
        Some(w) => w,
        None => wait(),
    }
}

/// Sleeps on `q` until `cond` holds or `ns` nanoseconds pass (`None`: no
/// limit), unless a signal must be handled first: then `EINTR` or
/// `ERESTART` (see [`interruption`]). Kernel threads sleep through
/// interruptions.
pub(crate) fn sleep(
    s: &Sleepable,
    q: &WaitQueue,
    mut cond: impl FnMut() -> bool,
    ns: Option<u64>,
) -> Result<Woke, Errno> {
    let deadline = ns.map(|ns| crate::time::now_ns().saturating_add(ns));
    loop {
        let left = deadline.map(|d| d.saturating_sub(crate::time::now_ns()));
        match wait_stoppable(s, q, &mut cond, left) {
            Wait::Done => return Ok(Woke::Done),
            Wait::TimedOut => return Ok(Woke::TimedOut),
            Wait::Interrupted => {
                if let Some(e) = interruption(s) {
                    return Err(e);
                }
            }
        }
    }
}

/// [`sleep`] for one who holds what others need, as a thread that waits for a file system's
/// daemon with a vnode locked: a stop does not take effect here but on the way out
/// (FreeBSD's `sigdeferstop`), and with `killed_only` no signal but `SIGKILL` ends it (its
/// `SIGFILLSET` around `msleep`). What was pending still is, and is looked at on the way out.
pub(crate) fn sleep_deferring(
    s: &Sleepable,
    q: &WaitQueue,
    cond: &mut dyn FnMut() -> bool,
    ns: Option<u64>,
    killed_only: bool,
) -> Result<Woke, Errno> {
    let deadline = ns.map(|ns| crate::time::now_ns().saturating_add(ns));
    let mut deferred = false;
    let r = loop {
        let left = deadline.map(|d| d.saturating_sub(crate::time::now_ns()));
        match crate::time::wait_interruptible(s, q, &mut *cond, left) {
            Wait::Done => break Ok(Woke::Done),
            Wait::TimedOut => break Ok(Woke::TimedOut),
            Wait::Interrupted => {
                deferred = true;
                // Cleared before the look: a signal that comes after it interrupts again.
                sched::current().clear_interrupted();
                if let Some(e) = deferred_reason(killed_only) {
                    break Err(e);
                }
            }
        }
    };
    if deferred {
        sched::interrupt_current(AST_SIGNAL);
    }
    r
}

/// [`sleep`] in a process that is exiting. Nothing is delivered to it any more, and a stop does
/// not hold it, but a signal sent while it sleeps still ends the sleep (`tdsigwakeup`), if it
/// is one to act on; what was pending before does not (`P2_WEXIT` in `sigprocess`).
pub(crate) fn sleep_exiting(
    s: &Sleepable,
    q: &WaitQueue,
    mut cond: impl FnMut() -> bool,
    ns: u64,
) -> Result<Woke, Errno> {
    let deadline = crate::time::now_ns().saturating_add(ns);
    let before = to_act_on();
    loop {
        let left = deadline.saturating_sub(crate::time::now_ns());
        match crate::time::wait_interruptible(s, q, &mut cond, Some(left)) {
            Wait::Done => return Ok(Woke::Done),
            Wait::TimedOut => return Ok(Woke::TimedOut),
            Wait::Interrupted => {
                // Cleared before the look: a signal that comes after it interrupts again.
                sched::current().clear_interrupted();
                if to_act_on().minus(before).first().is_some() {
                    return Err(Errno::EINTR);
                }
            }
        }
    }
}

/// The signals pending for this thread that are caught, or that end the process.
fn to_act_on() -> Sigset {
    let Some(t) = UserThread::current() else {
        return Sigset::default();
    };
    let st = t.process().signals.lock();
    let ts = t.sig.lock();
    let mut ready = st.pending().union(ts.pending()).minus(ts.mask);
    let mut rest = ready;
    while let Some(sig) = rest.first() {
        rest.remove(sig);
        if !st.caught(sig) && (st.discards(sig) || prop(sig) & STOP != 0) {
            ready.remove(sig);
        }
    }
    ready
}

/// Why a [`sleep_deferring`] ends, if a signal is to end it; nothing is taken off a queue.
fn deferred_reason(killed_only: bool) -> Option<Errno> {
    let t = UserThread::current()?;
    let p = t.process();
    match p.suspension(&t) {
        Suspension::Single(Mode::Exit) => return Some(Errno::EINTR),
        Suspension::Single(Mode::Boundary) => return Some(Errno::ERESTART),
        Suspension::None | Suspension::Stop => {}
    }
    let st = p.signals.lock();
    let ts = t.sig.lock();
    let pending = st.pending().union(ts.pending());
    if pending.has(abi::signal::SIGKILL) {
        return Some(Errno::EINTR);
    }
    if killed_only {
        return None;
    }
    let mut ready = pending.minus(ts.mask);
    while let Some(sig) = ready.first() {
        let caught = st.caught(sig);
        if caught && st.action(sig).sa_flags & SA_RESTART != 0 {
            return Some(Errno::ERESTART);
        }
        if caught || !(st.discards(sig) || prop(sig) & STOP != 0) {
            return Some(Errno::EINTR);
        }
        ready.remove(sig);
    }
    None
}

/// [`sleep`] (with no timeout) for a thread that just sent its own group a
/// stop signal (a terminal's `SIGTTIN` or `SIGTTOU`): once the stop is
/// over, the sleep ends with `EINTR`, as FreeBSD's does.
pub(crate) fn sleep_after_stop_signal(
    s: &Sleepable,
    q: &WaitQueue,
    mut cond: impl FnMut() -> bool,
) -> Result<(), Errno> {
    loop {
        match wait_stoppable(s, q, &mut cond, None) {
            Wait::Done => return Ok(()),
            Wait::TimedOut => {}
            Wait::Interrupted => match interrupted_by(s) {
                (Some(e), _) => return Err(e),
                (None, true) => return Err(Errno::EINTR),
                (None, false) => {}
            },
        }
    }
}

/// `sigsuspend`'s and `sigtimedwait`'s temporary mask: `mask` now, the
/// current one back once a handler's frame is built (or delivery finds
/// nothing to handle).
pub(crate) fn swap_mask(t: &UserThread, mask: Sigset) {
    {
        let mut ts = t.sig.lock();
        ts.saved_mask = Some(ts.mask);
    }
    set_mask(t, mask);
}

/// Undoes [`swap_mask`] when the call returns without a handler to run.
pub(crate) fn restore_mask(t: &UserThread) {
    let saved = t.sig.lock().saved_mask.take();
    if let Some(m) = saved {
        set_mask(t, m);
    }
}

/// Whether a signal from POSIX timer `id` waits for delivery to `p` or
/// one of its threads (`KSI_ONQ` of the timer's `ksiginfo`).
pub(crate) fn timer_queued(p: &Process, id: i32) -> bool {
    if p.signals.lock().has_timer(id) {
        return true;
    }
    p.threads().iter().any(|t| t.sig.lock().has_timer(id))
}

/// Takes a pending signal in `set` sent to thread `t` or its process (the
/// thread's first), if any (`sigtimedwait`). One whose delivery does
/// nothing is dropped, as `cursig` does, but with `kern.sig_discard_ign`
/// off.
pub(crate) fn take_from(t: &UserThread, set: Sigset) -> Option<Siginfo> {
    let mut st = t.process().signals.lock();
    let mut ts = t.sig.lock();
    let drop = DISCARD_IGN.load(core::sync::atomic::Ordering::Relaxed);
    let info = st.take_in(&mut ts, set, drop)?;
    Some(accepted(t.process(), info))
}

/// A signal taken by a handler or `sigwait`, not one its debugger is shown: a POSIX timer's says how often the timer fired since it was sent
/// (`itimer_accept`). The process's signals are locked.
fn accepted(p: &Process, mut info: Siginfo) -> Siginfo {
    if info.si_code == abi::signal::code::SI_TIMER
        && let Some(n) = p.timers_if_any().and_then(|t| t.accept(info.si_trapno))
    {
        info._reason[0] = n;
    }
    info
}
