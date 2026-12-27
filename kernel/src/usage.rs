// SPDX-License-Identifier: BSD-2-Clause
//! What threads and processes have used: gathered from the scheduler for
//! those that run, and kept by the process for those that are gone
//! (`p_ru`, `p_cru`). `getrusage`, `wait6` and the reports read it.
//!
//! Behavior reference: sys/kern/kern_resource.c (`calcru`, `ruadd`,
//! `kern_getrusage`).

use abi::errno::Errno;
use abi::resource::{RUSAGE_CHILDREN, RUSAGE_SELF, RUSAGE_THREAD, Rusage};
use process::usage::Usage;
use sched::Sleepable;

use crate::proc::Process;
use crate::uthread::UserThread;

/// `t`'s user and system time in microseconds, as reported: never below
/// what was reported before (`calcru1`).
pub(crate) fn thread_times(t: &sched::Thread) -> (u64, u64) {
    let us = crate::time::ticks_to_ns(t.runtime()) / 1000;
    let (user, sys) = crate::statclock::split_runtime(us, t.stat_ticks());
    t.monotonic_times(user, sys, us)
}

/// A thread's usage: its run time divided into user and system time by
/// its statistics ticks (`calcru`), its context switches, faults and
/// signals.
pub(crate) fn thread_usage(t: &sched::Thread) -> Usage {
    let (user, sys) = thread_times(t);
    let (nvcsw, nivcsw) = t.context_switches();
    Usage {
        utime_us: user,
        stime_us: sys,
        maxrss_kb: 0,
        nvcsw,
        nivcsw,
        tallies: t.tallies(),
        io: [0; 4],
    }
}

/// What `p`'s threads used, those gone included (as last reported when
/// they left, `ruxagg`).
pub(crate) fn process_usage(p: &Process) -> Usage {
    let mut u = Usage::default();
    p.each_thread(|t| {
        if let Some(s) = t.sched() {
            u.add(&thread_usage(&s));
        }
        true
    });
    let (user, sys) = p.dead_times();
    u.utime_us += user;
    u.stime_us += sys;
    let (nvcsw, nivcsw) = p.dead_switches();
    u.nvcsw += nvcsw;
    u.nivcsw += nivcsw;
    for (a, b) in u.tallies.iter_mut().zip(p.dead_tallies()) {
        *a += b;
    }
    for (a, c) in u.io.iter_mut().zip(&p.io_counts) {
        *a += c.load(core::sync::atomic::Ordering::Relaxed);
    }
    u
}

/// The time `p` has run in user mode, in nanoseconds: `CLOCK_VIRTUAL`, and
/// what `ITIMER_VIRTUAL` counts.
pub(crate) fn user_ns(p: &Process) -> u64 {
    process_usage(p).utime_us.saturating_mul(1000)
}

/// `getrusage(who)` for the current thread `t` of `p` (`kern_getrusage`):
/// the process's own use, its reaped children's, or the thread's. The
/// peak resident size is the one `kinfo_proc` reports.
pub(crate) fn getrusage(
    s: &Sleepable,
    p: &Process,
    t: &UserThread,
    who: i32,
) -> Result<Rusage, Errno> {
    let mut u = match who {
        RUSAGE_SELF => process_usage(p),
        RUSAGE_CHILDREN => return Ok(p.child_usage.lock().rusage()),
        RUSAGE_THREAD => t
            .sched()
            .map_or_else(Usage::default, |st| thread_usage(&st)),
        _ => return Err(Errno::EINVAL),
    };
    let space = p.space();
    let resident: u64 = space
        .entries(s)
        .iter()
        .map(|e| space.resident(e.range()))
        .sum();
    let kstacks = u64::try_from(p.thread_count()).unwrap_or(0) * crate::threads::STACK_PAGES;
    u.maxrss_kb = i64::try_from(resident + kstacks).unwrap_or(i64::MAX) * 4;
    Ok(u.rusage())
}

/// `p`'s child `c` was reaped: its exit usage, which holds its own
/// children's, goes to `p`'s children's usage (`proc_reap`'s `ruadd`).
pub(crate) fn reaped(p: &Process, c: &Process) {
    let (u, _) = exit_usage(c);
    p.child_usage.lock().add(&u);
}

/// What an exited `c` used, its reaped children's use included, as
/// `exit1` adds `p_cru` into `p_ru` before the parent sees it; and what
/// its reaped children used: `wait6`'s `__wrusage` (`wait_fill_wrusage`'s
/// `wru_self` and `wru_children`). `wait4`'s rusage is the first.
pub(crate) fn exit_usage(c: &Process) -> (Usage, Usage) {
    let children = *c.child_usage.lock();
    let mut own = process_usage(c);
    own.add(&children);
    (own, children)
}
