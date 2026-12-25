// SPDX-License-Identifier: BSD-2-Clause
//! Signal state: what each signal does ([`Signals`], FreeBSD's
//! `sigacts`), and the signals that wait for delivery ([`Queue`],
//! `sigqueue_t`), of a process and of each thread ([`ThreadSignals`]).
//! Whom a signal goes to and what its delivery does is the kernel's.
//!
//! Behavior reference: sys/kern/kern_sig.c.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use core::sync::atomic::Ordering::Relaxed;
use core::sync::atomic::{AtomicI32, AtomicUsize};

use abi::errno::Errno;
use abi::signal::*;

#[cfg(test)]
mod tests;

/// Default-action properties (FreeBSD's `sigprop`).
pub const KILL: u8 = 1;
pub const CORE: u8 = 2;
pub const STOP: u8 = 4;
pub const TTYSTOP: u8 = 8;
pub const IGNORE: u8 = 16;
pub const CONT: u8 = 32;

/// What `sig` does by default. Signals past `SIGUSR2` end the process.
pub const fn prop(sig: u32) -> u8 {
    match sig {
        SIGHUP | SIGINT | SIGKILL | SIGPIPE | SIGALRM | SIGTERM | SIGXCPU | SIGXFSZ | SIGVTALRM
        | SIGPROF | SIGUSR1 | SIGUSR2 => KILL,
        SIGQUIT | SIGILL | SIGTRAP | SIGABRT | SIGEMT | SIGFPE | SIGBUS | SIGSEGV | SIGSYS => {
            KILL | CORE
        }
        SIGURG | SIGCHLD | SIGIO | SIGWINCH | SIGINFO => IGNORE,
        SIGSTOP => STOP,
        SIGTSTP | SIGTTIN | SIGTTOU => STOP | TTYSTOP,
        SIGCONT => IGNORE | CONT,
        _ => 0,
    }
}

/// Whether `sig` is a valid signal number.
pub const fn valid(sig: u32) -> bool {
    sig >= 1 && sig <= SIG_MAXSIG
}

fn set_of(sigs: &[u32]) -> Sigset {
    let mut s = Sigset::default();
    for &sig in sigs {
        s.add(sig);
    }
    s
}

/// What no mask blocks.
pub fn cant_mask() -> Sigset {
    set_of(&[SIGKILL, SIGSTOP])
}

/// What the `sigfastblock` word blocks.
pub fn fastblock_mask() -> Sigset {
    let mut s = Sigset {
        bits: [u32::MAX; SIG_WORDS],
    };
    s.remove(SIGKILL);
    s.remove(SIGSTOP);
    s
}

/// The limit on queued signals, and how often it was met.
#[derive(Debug)]
pub struct Limits {
    /// Queued signals a queue may have beyond one of each:
    /// `kern.sigqueue.max_pending_per_proc`.
    pub max: AtomicUsize,
    /// `kern.sigqueue.overflow`: signals the limit turned away.
    pub overflows: AtomicI32,
}

impl Limits {
    /// FreeBSD's default limit.
    pub const fn new() -> Self {
        Self {
            max: AtomicUsize::new(128),
            overflows: AtomicI32::new(0),
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::new()
    }
}

/// Signals waiting for delivery, and each one's information (FreeBSD's
/// `sigqueue_t`): a process has one for signals sent to it, and each
/// thread one for signals sent to that thread.
///
/// As FreeBSD's, every signal sent with information queues, standard
/// ones too, up to `kern.sigqueue.max_pending_per_proc`; past that, and
/// for `SIGKILL` and `SIGSTOP`, a signal is pending without information
/// (`sq_kill`), and one a debugger handed on (`KSI_PTRACE`) is still
/// marked so (`sq_ptrace`). A child's `SIGCHLD` waits once, its
/// information brought up to date (the child's own `p_ksi`).
#[derive(Clone, Debug, Default)]
pub struct Queue {
    pending: Sigset,
    /// Oldest first.
    info: VecDeque<Queued>,
    /// Pending without information (`sq_kill`).
    bare: Sigset,
    /// Handed on by a debugger, without information (`sq_ptrace`).
    ptrace: Sigset,
}

/// One queued signal's information, and whether a debugger handed it on
/// (`KSI_PTRACE`): it goes to its action without stopping again.
#[derive(Clone, Copy, Debug)]
struct Queued {
    info: Siginfo,
    ptrace: bool,
}

impl Queue {
    pub fn pending(&self) -> Sigset {
        self.pending
    }

    pub fn add(&mut self, info: Siginfo, limits: &Limits) -> Result<(), Errno> {
        self.add_as(info, false, limits)
    }

    /// Queues `info`, handed on by a debugger if `ptrace` (FreeBSD's
    /// `sigqueue_add`).
    pub fn add_as(&mut self, info: Siginfo, ptrace: bool, limits: &Limits) -> Result<(), Errno> {
        let sig = info.si_signo.cast_unsigned();
        if sig == SIGKILL || sig == SIGSTOP {
            self.bare.add(sig);
            if ptrace {
                self.ptrace.add(sig);
            }
            self.pending.add(sig);
            return Ok(());
        }
        // A child's state change: its one `SIGCHLD`, brought up to date.
        if sig == SIGCHLD
            && (code::CLD_EXITED..=code::CLD_CONTINUED).contains(&info.si_code)
            && let Some(q) = self.info.iter_mut().find(|q| {
                q.info.si_signo == info.si_signo
                    && q.info.si_pid == info.si_pid
                    && (code::CLD_EXITED..=code::CLD_CONTINUED).contains(&q.info.si_code)
            })
        {
            q.info = info;
            return Ok(());
        }
        if self.info.len() >= limits.max.load(Relaxed) {
            limits.overflows.fetch_add(1, Relaxed);
            // Only `sigqueue` hears of it; the rest wait without
            // information.
            if info.si_code == code::SI_QUEUE && !ptrace {
                return Err(Errno::EAGAIN);
            }
            if ptrace {
                self.ptrace.add(sig);
            } else {
                self.bare.add(sig);
            }
            self.pending.add(sig);
            return Ok(());
        }
        self.info.push_back(Queued { info, ptrace });
        self.pending.add(sig);
        Ok(())
    }

    /// Drops `child`'s state-change `SIGCHLD`, which waits once
    /// ([`add_as`](Self::add_as)); `SIGCHLD` stays pending while another
    /// does.
    pub fn take_child(&mut self, child: i32) {
        let is_child = |q: &Queued| {
            q.info.si_signo == SIGCHLD.cast_signed()
                && q.info.si_pid == child
                && (code::CLD_EXITED..=code::CLD_CONTINUED).contains(&q.info.si_code)
        };
        let Some(at) = self.info.iter().position(is_child) else {
            return;
        };
        self.info.remove(at);
        let more = self.bare.has(SIGCHLD)
            || self.ptrace.has(SIGCHLD)
            || self
                .info
                .iter()
                .any(|q| q.info.si_signo == SIGCHLD.cast_signed());
        if !more {
            self.pending.remove(SIGCHLD);
        }
    }

    /// Takes one pending `sig` (FreeBSD's `sigqueue_get`): one handed on
    /// without information first, then one without, then the oldest
    /// information. It stays pending while more wait. With whether a
    /// debugger handed it on.
    fn take_marked(&mut self, sig: u32) -> Option<(Siginfo, bool)> {
        if !self.pending.has(sig) {
            return None;
        }
        let signo = sig.cast_signed();
        let bare = Siginfo {
            si_signo: signo,
            ..Siginfo::default()
        };
        let mut count = 0;
        let mut got = None;
        if self.ptrace.has(sig) {
            count += 1;
            self.ptrace.remove(sig);
            got = Some((bare, true));
        }
        if self.bare.has(sig) {
            count += 1;
            if count == 1 {
                self.bare.remove(sig);
                got = Some((bare, false));
            }
        }
        let mut i = 0;
        while i < self.info.len() {
            if self.info[i].info.si_signo == signo {
                if count == 0 {
                    let q = self.info.remove(i).unwrap_or(Queued {
                        info: bare,
                        ptrace: false,
                    });
                    got = Some((q.info, q.ptrace));
                    count += 1;
                    continue;
                }
                count += 1;
                if count > 1 {
                    break;
                }
            }
            i += 1;
        }
        if count <= 1 {
            self.pending.remove(sig);
        }
        Some(got.unwrap_or((bare, false)))
    }

    /// Whether the `sig` [`take_marked`](Self::take_marked) would give next
    /// is one a debugger handed on.
    fn next_handed_on(&self, sig: u32) -> bool {
        if self.ptrace.has(sig) {
            return true;
        }
        if self.bare.has(sig) {
            return false;
        }
        let signo = sig.cast_signed();
        self.info
            .iter()
            .find(|q| q.info.si_signo == signo)
            .is_some_and(|q| q.ptrace)
    }

    /// Puts a signal taken off back at the head, marked handed on
    /// (`KSI_HEAD`, `KSI_PTRACE`).
    pub fn put_back(&mut self, info: Siginfo) {
        let sig = info.si_signo.cast_unsigned();
        if sig == SIGKILL || sig == SIGSTOP {
            self.bare.add(sig);
            self.ptrace.add(sig);
        } else {
            self.info.push_front(Queued { info, ptrace: true });
        }
        self.pending.add(sig);
    }

    /// Whether one with information that `is` accepts waits.
    pub fn any(&self, is: impl Fn(&Siginfo) -> bool) -> bool {
        self.info.iter().any(|q| is(&q.info))
    }

    /// Drops every pending `sig`.
    pub fn discard(&mut self, sig: u32) {
        let signo = sig.cast_signed();
        self.info.retain(|q| q.info.si_signo != signo);
        self.pending.remove(sig);
        self.bare.remove(sig);
        self.ptrace.remove(sig);
    }
}

/// A process's signal state: the dispositions (FreeBSD's `sigacts`) and
/// the signals sent to the process as a whole.
#[derive(Clone, Debug)]
pub struct Signals {
    /// Indexed by signal number minus one. On the heap: 4 KiB that would
    /// otherwise make every `Process` built on a kernel stack that much
    /// bigger.
    actions: Box<[Sigaction]>,
    pub queue: Queue,
}

impl Signals {
    /// The state of a process with nothing set.
    pub fn new() -> Self {
        Self {
            actions: alloc::vec![Sigaction::default(); SIG_MAXSIG as usize].into_boxed_slice(),
            queue: Queue::default(),
        }
    }

    /// A forked child's: the dispositions; nothing pending.
    pub fn forked(&self) -> Self {
        Self {
            actions: self.actions.clone(),
            queue: Queue::default(),
        }
    }

    /// After exec: caught signals go back to their defaults; pending
    /// signals stay.
    pub fn exec(&mut self) {
        for a in &mut self.actions {
            if a.sa_handler != SIG_IGN {
                *a = Sigaction::default();
            }
        }
    }

    pub fn action(&self, sig: u32) -> Sigaction {
        self.actions[(sig - 1) as usize]
    }

    /// Sets `sig`'s action (`sigaction`). The caller drops pending signals
    /// it now ignores ([`ignored`](Self::ignored)), its threads' too.
    pub fn set_action(&mut self, sig: u32, mut a: Sigaction) {
        a.sa_mask = a.sa_mask.minus(cant_mask());
        self.actions[(sig - 1) as usize] = a;
    }

    /// Puts `sig` back to its default action, for `SA_RESETHAND`.
    pub fn reset(&mut self, sig: u32) {
        self.actions[(sig - 1) as usize] = Sigaction::default();
    }

    /// Whether posting `sig` drops it (FreeBSD's `ps_sigignore`).
    pub fn ignored(&self, sig: u32) -> bool {
        let h = self.action(sig).sa_handler;
        h == SIG_IGN || (h == SIG_DFL && prop(sig) & IGNORE != 0)
    }

    /// Whether a handler catches `sig`.
    pub fn caught(&self, sig: u32) -> bool {
        self.action(sig).sa_handler > SIG_IGN
    }

    /// The signals ignored and the signals caught (`ki_sigignore`,
    /// `ki_sigcatch`).
    pub fn dispositions(&self) -> (Sigset, Sigset) {
        let (mut ignored, mut caught) = (Sigset::default(), Sigset::default());
        for sig in 1..=SIG_MAXSIG {
            // `SIGCONT` at its default counts as ignored only when set so
            // (`sigdflt`'s `ps_sigignore`, which leaves it out).
            let dfl_cont = sig == abi::signal::SIGCONT && self.action(sig).sa_handler == SIG_DFL;
            if self.ignored(sig) && !dfl_cont {
                ignored.add(sig);
            } else if self.caught(sig) {
                caught.add(sig);
            }
        }
        (ignored, caught)
    }

    pub fn pending(&self) -> Sigset {
        self.queue.pending
    }

    /// What waits for thread `ts` of the process and is not blocked: sent
    /// to it, or to the process.
    pub fn ready(&self, ts: &ThreadSignals) -> Sigset {
        self.pending().union(ts.queue.pending).minus(ts.mask)
    }

    /// Takes one pending `sig` for thread `ts`, one sent to it first; with
    /// whether a debugger handed it on.
    pub fn take(&mut self, ts: &mut ThreadSignals, sig: u32) -> Option<(Siginfo, bool)> {
        ts.queue
            .take_marked(sig)
            .or_else(|| self.queue.take_marked(sig))
    }

    /// Takes the lowest signal of `set` that waits for thread `ts`,
    /// blocked or not (`sigtimedwait`).
    pub fn take_in(&mut self, ts: &mut ThreadSignals, set: Sigset) -> Option<Siginfo> {
        let sig = self
            .pending()
            .union(ts.queue.pending)
            .intersect(set)
            .first()?;
        self.take(ts, sig).map(|(info, _)| info)
    }

    /// Whether the `sig` [`take`](Self::take) would give next is one a
    /// debugger handed on.
    pub fn next_handed_on(&self, ts: &ThreadSignals, sig: u32) -> bool {
        if ts.queue.pending.has(sig) {
            ts.queue.next_handed_on(sig)
        } else {
            self.queue.next_handed_on(sig)
        }
    }
}

impl Default for Signals {
    fn default() -> Self {
        Self::new()
    }
}

/// A thread's signal state, under its own lock, taken after the
/// process's [`Signals`] lock when both are held.
#[derive(Clone, Debug)]
pub struct ThreadSignals {
    /// Blocked signals.
    pub mask: Sigset,
    /// The `sigfastblock` word's address, 0 for none.
    pub fastblock: u64,
    /// Signals sent to this thread.
    pub queue: Queue,
    /// The alternate signal stack (`ss_flags` `SS_DISABLE` when none).
    pub altstack: StackT,
    /// The mask to restore once a handler's frame is built (FreeBSD's
    /// `td_oldsigmask`, set by `sigsuspend` and `sigtimedwait`).
    pub saved_mask: Option<Sigset>,
}

impl ThreadSignals {
    /// A thread with nothing blocked and no alternate stack.
    pub fn new() -> Self {
        Self {
            mask: Sigset::default(),
            fastblock: 0,
            queue: Queue::default(),
            altstack: StackT {
                ss_flags: SS_DISABLE,
                ..StackT::default()
            },
            saved_mask: None,
        }
    }

    /// A forked child's thread: the mask, the alternate stack, and the
    /// `sigfastblock` word; nothing pending.
    pub fn forked(&self) -> Self {
        Self {
            mask: self.mask,
            fastblock: self.fastblock,
            altstack: self.altstack,
            ..Self::new()
        }
    }

    /// A thread `thr_new` creates: the creator's mask (FreeBSD's
    /// `td_startcopy`); no alternate stack and no `sigfastblock` word
    /// (`TDP_SIGFASTBLOCK` is not copied; libthr sets the new thread's).
    pub fn created(&self) -> Self {
        Self {
            mask: self.mask,
            ..Self::new()
        }
    }

    /// After exec: the alternate stack and the `sigfastblock` word are
    /// forgotten; the mask and pending signals stay.
    pub fn exec(&mut self) {
        self.fastblock = 0;
        self.altstack = StackT {
            ss_flags: SS_DISABLE,
            ..StackT::default()
        };
    }
}

impl Default for ThreadSignals {
    fn default() -> Self {
        Self::new()
    }
}
