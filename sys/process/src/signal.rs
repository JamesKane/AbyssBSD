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

/// The signals `sigs`.
pub fn set_of(sigs: &[u32]) -> Sigset {
    let mut s = Sigset::default();
    for &sig in sigs {
        s.add(sig);
    }
    s
}

/// `sig` alone.
fn only(sig: u32) -> Sigset {
    set_of(&[sig])
}

/// What no mask blocks.
pub fn cant_mask() -> Sigset {
    set_of(&[SIGKILL, SIGSTOP])
}

/// What stops a process by default (`SIG_STOPSIGMASK`).
pub fn stops() -> Sigset {
    set_of(&[SIGSTOP, SIGTSTP, SIGTTIN, SIGTTOU])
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
    /// Queued signals a process and its threads may have:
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

/// How a signal comes onto a queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// Sent to the process or the thread.
    Sent,
    /// Sent by a debugger in place of another (`KSI_PTRACE`): it goes to
    /// its action without stopping for the debugger.
    FromDebugger,
    /// Taken off, seen by the debugger, and put back at the head
    /// (`KSI_HEAD`): to go to its action now if `handed_on`
    /// (`KSI_PTRACE`), or as if it had just been sent.
    PutBack { handed_on: bool },
}

/// Signals waiting for delivery, and each one's information (FreeBSD's
/// `sigqueue_t`): a process has one for signals sent to it, and each
/// thread one for signals sent to that thread.
///
/// As FreeBSD's, every signal sent with information queues, standard
/// ones too, until the process and its threads have
/// `kern.sigqueue.max_pending_per_proc`; past that, and for `SIGKILL` and
/// `SIGSTOP`, a signal is pending without information (`sq_kill`), and one
/// a debugger handed on is still marked so (`sq_ptrace`). What has a place
/// of its own ([`has_own_place`]) does not count.
#[derive(Clone, Debug, Default)]
struct Queue {
    pending: Sigset,
    /// Oldest first.
    info: VecDeque<Queued>,
    /// Pending without information (`sq_kill`).
    bare: Sigset,
    /// Handed on by a debugger, without information (`sq_ptrace`).
    ptrace: Sigset,
}

/// One queued signal's information.
#[derive(Clone, Copy, Debug)]
struct Queued {
    info: Siginfo,
    /// A debugger handed it on (`KSI_PTRACE`): it goes to its action
    /// without stopping again.
    ptrace: bool,
    /// In its sender's own place (`KSI_EXT`), rather than one of the
    /// process's.
    own: bool,
}

/// Whether whoever sends `info` keeps the place it waits in (`KSI_EXT`,
/// `KSI_INS`): a child for its state (`p_ksi`), a timer, an AIO request, a
/// message queue.
fn has_own_place(info: &Siginfo) -> bool {
    match info.si_code {
        code::SI_TIMER | code::SI_ASYNCIO | code::SI_MESGQ => true,
        code::CLD_EXITED..=code::CLD_CONTINUED => info.si_signo == SIGCHLD.cast_signed(),
        _ => false,
    }
}

impl Queue {
    /// Queues `info` (FreeBSD's `sigqueue_add`); `queued` counts the
    /// process's places taken.
    fn add(
        &mut self,
        info: Siginfo,
        how: How,
        queued: &mut usize,
        limits: &Limits,
    ) -> Result<(), Errno> {
        let sig = info.si_signo.cast_unsigned();
        let ptrace = matches!(how, How::FromDebugger | How::PutBack { handed_on: true });
        if sig == SIGKILL || sig == SIGSTOP {
            // One a debugger sends in place of another is seen by it
            // again; one it saw is not.
            if how == (How::PutBack { handed_on: true }) {
                self.ptrace.add(sig);
            } else {
                self.bare.add(sig);
            }
            self.pending.add(sig);
            return Ok(());
        }
        // What goes by the debugger is a copy, which has a place of the
        // process's.
        let own = how == How::Sent && has_own_place(&info);
        // A child's state change: its one `SIGCHLD`, brought up to date
        // (`sigparent`).
        if own
            && sig == SIGCHLD
            && let Some(q) = self.childs(info.si_pid)
        {
            self.info[q].info = info;
            return Ok(());
        }
        if !own && *queued >= limits.max.load(Relaxed) {
            limits.overflows.fetch_add(1, Relaxed);
            // Only `sigqueue` hears of it; the rest wait without
            // information.
            if ptrace {
                self.ptrace.add(sig);
            } else if info.si_code == code::SI_QUEUE {
                return Err(Errno::EAGAIN);
            } else {
                self.bare.add(sig);
            }
            self.pending.add(sig);
            return Ok(());
        }
        let q = Queued { info, ptrace, own };
        if matches!(how, How::PutBack { .. }) {
            self.info.push_front(q);
        } else {
            self.info.push_back(q);
        }
        *queued += usize::from(!own);
        self.pending.add(sig);
        Ok(())
    }

    /// Where `child`'s state-change `SIGCHLD` waits.
    fn childs(&self, child: i32) -> Option<usize> {
        self.info.iter().position(|q| {
            q.own
                && q.info.si_signo == SIGCHLD.cast_signed()
                && q.info.si_pid == child
                && (code::CLD_EXITED..=code::CLD_CONTINUED).contains(&q.info.si_code)
        })
    }

    /// Drops `child`'s state-change `SIGCHLD` (`sigqueue_take`);
    /// `SIGCHLD` stays pending while another does.
    fn take_child(&mut self, child: i32) {
        let Some(at) = self.childs(child) else {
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
    fn take(&mut self, sig: u32, queued: &mut usize) -> Option<(Siginfo, bool)> {
        if !self.pending.has(sig) {
            return None;
        }
        let signo = sig.cast_signed();
        let bare = Siginfo {
            si_signo: signo,
            ..Siginfo::default()
        };
        let of_sig = |q: &Queued| q.info.si_signo == signo;
        let got = if self.ptrace.has(sig) {
            self.ptrace.remove(sig);
            (bare, true)
        } else if self.bare.has(sig) {
            self.bare.remove(sig);
            (bare, false)
        } else {
            let at = self.info.iter().position(of_sig);
            match at.and_then(|i| self.info.remove(i)) {
                Some(q) => {
                    *queued -= usize::from(!q.own);
                    (q.info, q.ptrace)
                }
                None => (bare, false),
            }
        };
        if !self.bare.has(sig) && !self.info.iter().any(of_sig) {
            self.pending.remove(sig);
        }
        Some(got)
    }

    /// Whether the `sig` [`take`](Self::take) would give next is one a
    /// debugger handed on.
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

    /// Drops every pending signal of `set` (`sigqueue_delete_set`).
    fn discard(&mut self, set: Sigset, queued: &mut usize) {
        if self.pending.intersect(set).is_empty() {
            return;
        }
        self.info.retain(|q| {
            let goes = set.has(q.info.si_signo.cast_unsigned());
            *queued -= usize::from(goes && !q.own);
            !goes
        });
        self.pending = self.pending.minus(set);
        self.bare = self.bare.minus(set);
        self.ptrace = self.ptrace.minus(set);
    }

    /// Whether timer `id`'s signal waits in its own place (`KSI_ONQ`).
    fn has_timer(&self, id: i32) -> bool {
        self.info
            .iter()
            .any(|q| q.own && q.info.si_code == code::SI_TIMER && q.info.si_trapno == id)
    }
}

/// A process's signal state: the dispositions (FreeBSD's `sigacts`), the
/// signals sent to the process as a whole, and how many it and its threads
/// have queued. Whatever changes a thread's queue goes through here, with
/// the process's state locked (`PROC_LOCK`).
#[derive(Debug)]
pub struct Signals {
    /// Indexed by signal number minus one. On the heap: 4 KiB that would
    /// otherwise make every `Process` built on a kernel stack that much
    /// bigger.
    actions: Box<[Sigaction]>,
    queue: Queue,
    /// Places taken on this queue and the threads' (`p_pendingcnt`).
    queued: usize,
}

/// The action of a signal nobody has set: calls restart, as it is not in
/// `ps_sigintr`.
const UNSET: Sigaction = Sigaction {
    sa_handler: SIG_DFL,
    sa_flags: SA_RESTART,
    sa_mask: Sigset {
        bits: [0; SIG_WORDS],
    },
    _pad: 0,
};

impl Signals {
    /// The state of a process with nothing set.
    pub fn new() -> Self {
        Self::with(alloc::vec![UNSET; SIG_MAXSIG as usize].into_boxed_slice())
    }

    fn with(actions: Box<[Sigaction]>) -> Self {
        Self {
            actions,
            queue: Queue::default(),
            queued: 0,
        }
    }

    /// A forked child's: the dispositions; nothing pending.
    pub fn forked(&self) -> Self {
        Self::with(self.actions.clone())
    }

    /// Puts caught signals back to their defaults (`sig_drop_caught`), for
    /// a process with thread `ts` alone, if any: those now ignored are no
    /// longer pending.
    pub fn drop_caught(&mut self, ts: Option<&mut ThreadSignals>) {
        let mut gone = Sigset::default();
        for sig in 1..=SIG_MAXSIG {
            if self.caught(sig) {
                self.reset(sig);
                if prop(sig) & IGNORE != 0 {
                    gone.add(sig);
                }
            }
        }
        self.queue.discard(gone, &mut self.queued);
        if let Some(ts) = ts {
            ts.queue.discard(gone, &mut self.queued);
        }
    }

    /// After exec, for the process's one thread `ts` (`execsigs`): caught
    /// signals go back to their defaults, an ignored `SIGCHLD` too, and
    /// zombies are kept again; the alternate stack and the `sigfastblock`
    /// word are forgotten. The mask and other pending signals stay.
    pub fn exec(&mut self, ts: &mut ThreadSignals) {
        self.drop_caught(Some(ts));
        let chld = &mut self.actions[(SIGCHLD - 1) as usize];
        chld.sa_handler = SIG_DFL;
        chld.sa_flags &= !SA_NOCLDWAIT;
        ts.fastblock = 0;
        ts.altstack = NO_STACK;
    }

    pub fn action(&self, sig: u32) -> Sigaction {
        self.actions[(sig - 1) as usize]
    }

    /// Sets `sig`'s action (`kern_sigaction`), less the flags that mean
    /// nothing for it. The caller drops pending signals it now
    /// [discards](Self::discards), its threads' too. `EINVAL` for a
    /// handler with unknown flags, and for `SIGKILL` and `SIGSTOP`.
    pub fn set_action(&mut self, sig: u32, a: &Sigaction) -> Result<(), Errno> {
        const KNOWN: i32 = SA_ONSTACK
            | SA_RESTART
            | SA_RESETHAND
            | SA_NOCLDSTOP
            | SA_NODEFER
            | SA_NOCLDWAIT
            | SA_SIGINFO;
        let handler = a.sa_handler != SIG_DFL && a.sa_handler != SIG_IGN;
        if (handler && a.sa_flags & !KNOWN != 0)
            || ((sig == SIGKILL || sig == SIGSTOP) && a.sa_handler != SIG_DFL)
        {
            return Err(Errno::EINVAL);
        }
        let mut flags = a.sa_flags & KNOWN;
        if !handler {
            flags &= !SA_SIGINFO;
        }
        if sig != SIGCHLD {
            flags &= !(SA_NOCLDSTOP | SA_NOCLDWAIT);
        }
        self.actions[(sig - 1) as usize] = Sigaction {
            sa_handler: a.sa_handler,
            sa_flags: flags,
            sa_mask: a.sa_mask.minus(cant_mask()),
            _pad: 0,
        };
        Ok(())
    }

    /// Puts `sig` back to its default action (`sigdflt`); its flags and
    /// mask stay.
    pub fn reset(&mut self, sig: u32) {
        let a = &mut self.actions[(sig - 1) as usize];
        a.sa_handler = SIG_DFL;
        a.sa_flags &= !SA_SIGINFO;
    }

    /// Whether delivering `sig` does nothing: it is ignored, or is by
    /// default.
    pub fn discards(&self, sig: u32) -> bool {
        let h = self.action(sig).sa_handler;
        h == SIG_IGN || (h == SIG_DFL && prop(sig) & IGNORE != 0)
    }

    /// Whether posting `sig` drops it (FreeBSD's `ps_sigignore`): as
    /// [`discards`](Self::discards), but never `SIGCONT`, which continues
    /// the process.
    pub fn ignored(&self, sig: u32) -> bool {
        sig != SIGCONT && self.discards(sig)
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
            if self.ignored(sig) {
                ignored.add(sig);
            } else if self.caught(sig) {
                caught.add(sig);
            }
        }
        (ignored, caught)
    }

    /// The signals sent to the process that wait.
    pub fn pending(&self) -> Sigset {
        self.queue.pending
    }

    /// What waits for thread `ts` of the process and is not blocked: sent
    /// to it, or to the process.
    pub fn ready(&self, ts: &ThreadSignals) -> Sigset {
        self.pending().union(ts.queue.pending).minus(ts.mask)
    }

    /// Queues `info` for thread `to`, or for the process. `EAGAIN` for one
    /// from `sigqueue` past the limit.
    pub fn add(
        &mut self,
        to: Option<&mut ThreadSignals>,
        info: Siginfo,
        how: How,
        limits: &Limits,
    ) -> Result<(), Errno> {
        let queue = match to {
            Some(ts) => &mut ts.queue,
            None => &mut self.queue,
        };
        queue.add(info, how, &mut self.queued, limits)
    }

    /// Takes one pending `sig` for thread `ts`, one sent to it first; with
    /// whether a debugger handed it on.
    pub fn take(&mut self, ts: &mut ThreadSignals, sig: u32) -> Option<(Siginfo, bool)> {
        ts.queue
            .take(sig, &mut self.queued)
            .or_else(|| self.queue.take(sig, &mut self.queued))
    }

    /// Takes the lowest signal of `set` that waits for thread `ts`,
    /// blocked or not (`sigtimedwait`). With `drop` those whose delivery
    /// does nothing go instead, as when no `TDF_SIGWAIT` keeps them.
    pub fn take_in(&mut self, ts: &mut ThreadSignals, set: Sigset, drop: bool) -> Option<Siginfo> {
        loop {
            let sig = self
                .pending()
                .union(ts.queue.pending)
                .intersect(set)
                .first()?;
            if !(drop && self.discards(sig)) {
                return self.take(ts, sig).map(|(info, _)| info);
            }
            self.discard(Some(ts), only(sig));
            self.discard(None, only(sig));
        }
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

    /// Drops the pending signals of `set` sent to thread `from`, or to the
    /// process.
    pub fn discard(&mut self, from: Option<&mut ThreadSignals>, set: Sigset) {
        let queue = match from {
            Some(ts) => &mut ts.queue,
            None => &mut self.queue,
        };
        queue.discard(set, &mut self.queued);
    }

    /// Takes `child`'s state-change `SIGCHLD`, if it waits
    /// (`sigqueue_take(p->p_ksi)`).
    pub fn take_child(&mut self, child: i32) {
        self.queue.take_child(child);
    }

    /// Whether timer `id`'s signal waits for the process.
    pub fn has_timer(&self, id: i32) -> bool {
        self.queue.has_timer(id)
    }
}

impl Default for Signals {
    fn default() -> Self {
        Self::new()
    }
}

/// A thread's signal state, under its own lock, taken after the
/// process's [`Signals`] lock when both are held.
#[derive(Debug)]
pub struct ThreadSignals {
    /// Blocked signals.
    pub mask: Sigset,
    /// The `sigfastblock` word's address, 0 for none.
    pub fastblock: u64,
    /// Signals sent to this thread.
    queue: Queue,
    /// The alternate signal stack (`ss_flags` `SS_DISABLE` when none).
    pub altstack: StackT,
    /// The mask to restore once a handler's frame is built (FreeBSD's
    /// `td_oldsigmask`, set by `sigsuspend` and `sigtimedwait`).
    pub saved_mask: Option<Sigset>,
}

/// No alternate stack.
const NO_STACK: StackT = StackT {
    ss_sp: 0,
    ss_size: 0,
    ss_flags: SS_DISABLE,
    _pad: 0,
};

impl ThreadSignals {
    /// A thread with nothing blocked and no alternate stack.
    pub fn new() -> Self {
        Self {
            mask: Sigset::default(),
            fastblock: 0,
            queue: Queue::default(),
            altstack: NO_STACK,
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

    /// The signals sent to this thread that wait.
    pub fn pending(&self) -> Sigset {
        self.queue.pending
    }

    /// Whether timer `id`'s signal waits for this thread.
    pub fn has_timer(&self, id: i32) -> bool {
        self.queue.has_timer(id)
    }
}

impl Default for ThreadSignals {
    fn default() -> Self {
        Self::new()
    }
}
