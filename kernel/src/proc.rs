// SPDX-License-Identifier: BSD-2-Clause
//! Processes: an address space and the threads that run in it, in a tree
//! of parents and children (FreeBSD's `struct proc`).
//!
//! A process has a pid from the process table, a process group and
//! session, its signal dispositions and the signals sent to it, resource
//! limits, a randomized base for `mmap` placement, its descriptor table,
//! its working directory, and its threads ([`UserThread`]), which keep
//! what is each one's own.
//!
//! Suspension stops threads at the user boundary, or in place in an
//! interruptible sleep (FreeBSD's `thread_suspend_check`): for a stop
//! signal (every thread parks until the process continues; the parent
//! hears once the last one has), and for single-threading
//! (`thread_single`), which exit and exec use to have the calling thread
//! alone. To exit, the other threads leave at the boundary, and sleeps
//! end with `EINTR`; for exec they park at the boundary (sleeps end with
//! `ERESTART`), and leave once the new image is in, or go on if it fails.
//!
//! A child made by `pdfork` has a process descriptor (a [`ProcDesc`] file)
//! while one is open: its exit sends its parent no `SIGCHLD`, and only a
//! wait naming its pid or group collects it. Closing the last descriptor
//! reaps it if it has exited, and otherwise hands it to init and, unless
//! it is a daemon (`PD_DAEMON`), kills it.
//!
//! The tree is one map under one lock (FreeBSD's `proctree_lock`): each
//! process's parent, and each parent's children, which it holds until it
//! reaps them. A process that exits becomes a zombie holding its status;
//! its children go to init (pid 1), and its parent's waiters wake. A
//! parent's `wait4` sleeps on a generation count its children's changes
//! bump, so it never takes the tree lock inside a wait-queue condition.
//!
//! Behavior reference: sys/kern/kern_fork.c, sys/kern/kern_exit.c,
//! sys/kern/kern_exec.c, sys/kern/sys_procdesc.c.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};

use abi::errno::Errno;
use abi::resource::{RLIM_INFINITY, Rlimit, WNOHANG, WNOWAIT, exit_status, rlimit};
use abi::resource::{WCONTINUED, WEXITED, WTRAPPED, WUNTRACED};
use sched::lock::{LockClass, Mutex};
use sched::{Sleepable, WaitQueue};
use sync::{PreemptLock, SpinLock};
use vfs::Vnode;

use crate::arch;
use crate::arch::trap::TrapFrame;
use crate::cred::{Priv, Ucred};
use crate::exec::Layout;
use crate::fs::fdtable::FdTable;
use crate::mm::space::{self, AddressSpace};
use crate::signal::{Signals, ThreadSignals};
use crate::uthread::{Name, UserThread};
use hal::frame::UserFrame;

/// The highest pid (`PID_MAX`); allocation wraps to 2 past it.
pub(crate) const PID_MAX: i32 = 99_999;
/// init's pid, which inherits orphans.
pub(crate) const INIT: i32 = 1;

/// A process's [`Layout`], without a lock: only the process's own thread
/// writes it (at exec) or reads it (`mmap`, signal delivery), and `mmap`
/// reads it on every call.
#[derive(Debug)]
struct SharedLayout {
    anon_loc: AtomicU64,
    stack_top: AtomicU64,
    shared_page: AtomicU64,
    osrel: AtomicI32,
    fctl0: AtomicU32,
    aslr: AtomicBool,
}

impl SharedLayout {
    fn new(l: Layout) -> Self {
        Self {
            anon_loc: AtomicU64::new(l.anon_loc),
            stack_top: AtomicU64::new(l.stack_top),
            shared_page: AtomicU64::new(l.shared_page),
            osrel: AtomicI32::new(l.osrel),
            fctl0: AtomicU32::new(l.fctl0),
            aslr: AtomicBool::new(l.aslr),
        }
    }

    fn get(&self) -> Layout {
        Layout {
            anon_loc: self.anon_loc.load(Ordering::Relaxed),
            stack_top: self.stack_top.load(Ordering::Relaxed),
            shared_page: self.shared_page.load(Ordering::Relaxed),
            osrel: self.osrel.load(Ordering::Relaxed),
            fctl0: self.fctl0.load(Ordering::Relaxed),
            aslr: self.aslr.load(Ordering::Relaxed),
        }
    }

    fn set(&self, l: Layout) {
        self.anon_loc.store(l.anon_loc, Ordering::Relaxed);
        self.stack_top.store(l.stack_top, Ordering::Relaxed);
        self.shared_page.store(l.shared_page, Ordering::Relaxed);
        self.osrel.store(l.osrel, Ordering::Relaxed);
        self.fctl0.store(l.fctl0, Ordering::Relaxed);
        self.aslr.store(l.aslr, Ordering::Relaxed);
    }
}

static FILEDESC_LOCK: LockClass = LockClass::new("filedesc", 200);

/// Whether process group `pgid` is orphaned: no member has a parent in
/// another group of the same session (POSIX; FreeBSD's `pg_jobc == 0`).
/// Stops from the terminal do not stop an orphaned group.
pub(crate) fn pgrp_orphaned(pgid: i32) -> bool {
    !all().iter().any(|m| {
        m.pgid() == pgid
            && !m.exited.load(Ordering::Acquire)
            && m.parent()
                .is_some_and(|parent| parent.pgid() != pgid && parent.sid() == m.sid())
    })
}

/// Every live process. The only way to look through the table: a process
/// whose last reference goes takes the table's lock to leave it, so no
/// reference may be dropped while it is held. Here none is (each moves
/// into the list); callers drop theirs after. One reaped is gone from here
/// at once, as `proc_reap` takes it off the lists, whoever still holds a
/// reference; its pid is free once the last of them goes.
pub(crate) fn all() -> Vec<Arc<Process>> {
    let mut procs: Vec<_> = PROCS.lock().values().filter_map(Weak::upgrade).collect();
    procs.retain(|p| !p.reaped.load(Ordering::Acquire));
    procs
}

/// Live processes by pid.
static PROCS: SpinLock<BTreeMap<i32, Weak<Process>>> = SpinLock::new(BTreeMap::new());
/// The pid handed out last.
static LAST_PID: AtomicI32 = AtomicI32::new(0);

/// Parents and children, and reapers (`procctl(PROC_REAP_*)`): each
/// process has a reaper, init unless a process above it acquired the
/// role, which inherits it when its parent goes.
struct Tree {
    parent: BTreeMap<i32, i32>,
    children: BTreeMap<i32, Vec<Arc<Process>>>,
    /// Each process's reaper, besides init's (`p_reaper`); init when
    /// absent.
    reaper: BTreeMap<i32, i32>,
    /// The pid of the reaper's direct child each process descends from
    /// (`p_reapsubtree`); 1 when absent.
    subtree: BTreeMap<i32, i32>,
    /// Each reaper's descendants, newest first (`p_reaplist`).
    reaplist: BTreeMap<i32, Vec<i32>>,
    /// The reapers besides init (`P_TREE_REAPER`).
    reapers: alloc::collections::BTreeSet<i32>,
    /// Each parent's children a debugger took (`p_orphans`): its `wait`
    /// waits for them.
    orphans: BTreeMap<i32, Vec<i32>>,
}

static TREE: SpinLock<Tree> = SpinLock::new(Tree {
    parent: BTreeMap::new(),
    children: BTreeMap::new(),
    reaper: BTreeMap::new(),
    subtree: BTreeMap::new(),
    reaplist: BTreeMap::new(),
    reapers: alloc::collections::BTreeSet::new(),
    orphans: BTreeMap::new(),
});

impl Tree {
    fn is_reaper(&self, pid: i32) -> bool {
        pid == INIT || self.reapers.contains(&pid)
    }

    fn reaper_of(&self, pid: i32) -> i32 {
        self.reaper.get(&pid).copied().unwrap_or(INIT)
    }

    fn subtree_of(&self, pid: i32) -> i32 {
        self.subtree.get(&pid).copied().unwrap_or(1)
    }

    /// Records `child`, just forked by `parent` (`fork1`): its reaper is
    /// the parent if that is one, else the parent's.
    fn forked(&mut self, parent: i32, child: i32) {
        let r = if self.is_reaper(parent) {
            parent
        } else {
            self.reaper_of(parent)
        };
        self.reaper.insert(child, r);
        let sub = if r == parent && parent != INIT {
            child
        } else {
            self.subtree_of(parent)
        };
        self.subtree.insert(child, sub);
        self.reaplist.entry(r).or_default().insert(0, child);
    }

    /// Takes `pid` off its real parent's orphans (`proc_clear_orphan`).
    fn clear_orphan(&mut self, pid: i32) {
        for list in self.orphans.values_mut() {
            list.retain(|&o| o != pid);
        }
        self.orphans.retain(|_, l| !l.is_empty());
    }

    /// Moves `child` to be `parent`'s child (`proc_reparent`); a traced
    /// one stays its old parent's orphan.
    fn reparent(&mut self, child: &Arc<Process>, parent: i32) {
        self.clear_orphan(child.pid);
        if child.is_traced()
            && let Some(&old) = self.parent.get(&child.pid)
        {
            self.orphans.entry(old).or_default().push(child.pid);
        }
        if let Some(old) = self.parent.insert(child.pid, parent)
            && let Some(kids) = self.children.get_mut(&old)
        {
            kids.retain(|c| c.pid != child.pid);
        }
        self.children
            .entry(parent)
            .or_default()
            .push(Arc::clone(child));
        // Its reaper, or a parent it goes back to, collects it with `wait`
        // (`proc_reparent`).
        let z = child.zref.load(Ordering::Acquire);
        if !child.is_traced()
            && z & zref::PARENT == 0
            && (z & zref::NEEDPARENT != 0 || self.reaper_of(child.pid) == parent)
        {
            child.zref.fetch_or(zref::PARENT, Ordering::AcqRel);
        }
    }

    /// `reaper_abandon_children`: reaper `p`'s descendants go to its own
    /// reaper, its direct children too if it is `exiting` (reaped).
    fn abandon(&mut self, p: i32, exiting: bool) {
        if !self.reapers.remove(&p) {
            return;
        }
        let r1 = self.reaper_of(p);
        let sub = self.subtree_of(p);
        for d in self.reaplist.remove(&p).unwrap_or_default() {
            self.reaper.insert(d, r1);
            self.subtree.insert(d, sub);
            self.reaplist.entry(r1).or_default().insert(0, d);
            if exiting
                && self.parent.get(&d) == Some(&p)
                && let Some(c) = find(d)
            {
                self.reparent(&c, r1);
            }
        }
    }

    /// A zombie is reaped (`proc_reap`): it leaves its reaper's list, and
    /// what it reaped for goes to its own reaper.
    fn reaped(&mut self, p: i32) {
        self.abandon(p, true);
        let r = self.reaper_of(p);
        if let Some(l) = self.reaplist.get_mut(&r) {
            l.retain(|&d| d != p);
        }
        self.reaper.remove(&p);
        self.subtree.remove(&p);
    }
}

/// `procctl(PROC_REAP_ACQUIRE)`: `p` becomes a reaper (`EBUSY` if it is
/// one).
pub(crate) fn reap_acquire(p: &Process) -> Result<(), Errno> {
    let mut tree = TREE.lock();
    if tree.is_reaper(p.pid) {
        return Err(Errno::EBUSY);
    }
    tree.reapers.insert(p.pid);
    Ok(())
}

/// `procctl(PROC_REAP_RELEASE)`: `p` stops being a reaper; init cannot.
pub(crate) fn reap_release(p: &Process) -> Result<(), Errno> {
    let mut tree = TREE.lock();
    if p.pid == INIT || !tree.reapers.contains(&p.pid) {
        return Err(Errno::EINVAL);
    }
    tree.abandon(p.pid, false);
    Ok(())
}

/// One of a reaper's descendants, as `PROC_REAP_GETPIDS` and
/// `PROC_REAP_KILL` see them.
#[derive(Clone)]
pub(crate) struct Descendant {
    pub(crate) process: Arc<Process>,
    pub(crate) subtree: i32,
    /// Its parent is the reaper.
    pub(crate) child: bool,
    /// It is a reaper itself.
    pub(crate) reaper: bool,
}

/// The reaper `p` answers to (itself if it is one), whether it is one,
/// and its descendants, newest first.
pub(crate) fn reaper_view(p: &Process) -> (i32, bool, Vec<Descendant>) {
    let tree = TREE.lock();
    let owned = tree.is_reaper(p.pid);
    let r = if owned { p.pid } else { tree.reaper_of(p.pid) };
    let list = tree
        .reaplist
        .get(&r)
        .map(|l| {
            l.iter()
                .filter_map(|&d| {
                    let process = PROCS.lock().get(&d).and_then(Weak::upgrade)?;
                    Some(Descendant {
                        process,
                        subtree: tree.subtree_of(d),
                        child: tree.parent.get(&d) == Some(&r),
                        reaper: tree.is_reaper(d),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (r, owned, list)
}

/// `pid`'s first child, newest first as FreeBSD lists `p_children`.
pub(crate) fn first_child(pid: i32) -> Option<i32> {
    TREE.lock()
        .children
        .get(&pid)
        .and_then(|k| k.last())
        .map(|c| c.pid)
}

/// `pid`'s descendants, each before its own (the walk of
/// `ktrsetchildren`); `pid` itself is not among them. Collected with the
/// tree locked, dropped after.
pub(crate) fn descendants(pid: i32) -> Vec<Arc<Process>> {
    let tree = TREE.lock();
    let mut out = Vec::new();
    let mut stack = alloc::vec![pid];
    while let Some(p) = stack.pop() {
        if let Some(kids) = tree.children.get(&p) {
            for c in kids.iter().rev() {
                out.push(Arc::clone(c));
                stack.push(c.pid);
            }
        }
    }
    drop(tree);
    out
}

/// The current thread's `vfork` child, if it left one to wait for
/// (`TDP_RFPPWAIT`): it waits until the child execs or exits.
pub(crate) fn vfork_wait(s: &Sleepable) {
    let Some(t) = UserThread::current() else {
        return;
    };
    let Some(child) = t.vfork_child.lock().take() else {
        return;
    };
    t.process()
        .child_wait
        .wait_until(s, || !child.vforked.load(Ordering::Acquire));
}

/// Traced `child` becomes debugger `debugger`'s child, its real parent's
/// orphan (`proc_reparent` for `PT_ATTACH` and a followed fork).
pub(crate) fn reparent_traced(child: &Arc<Process>, debugger: i32) {
    TREE.lock().reparent(child, debugger);
}

/// `debugger` attaches to `child` (`PT_ATTACH`): it is traced, its
/// debugger's child, and stopped for it, all at once, as FreeBSD's process
/// lock makes it. A thread that saw it traced and not yet stopped would
/// find no stop to report its own event in, park in the attach's, and
/// still have the event's `SIGTRAP` after a detach, to die of it.
pub(crate) fn attach(child: &Arc<Process>, debugger: i32) {
    {
        let mut tree = TREE.lock();
        let oppid = tree.parent.get(&child.pid).copied().unwrap_or(0);
        child.set_traced(oppid, crate::ptrace::Start::Stopped(abi::signal::SIGSTOP));
        tree.reparent(child, debugger);
    }
    child.tell_trace_stop(None);
}

/// `proc_realparent`: the real parent of traced `child` if it is still
/// there, else its reaper.
fn real_parent(tree: &Tree, child: &Process) -> i32 {
    let oppid = child.trace.lock().oppid;
    let alive = find(oppid).is_some_and(|p| !p.is_zombie());
    if alive {
        oppid
    } else {
        tree.reaper_of(child.pid)
    }
}

/// Whether `p` descends from `of`, by real parents (`inferior`).
fn inferior(tree: &Tree, p: &Arc<Process>, of: i32) -> bool {
    let mut p = Arc::clone(p);
    loop {
        let traced = p.trace.lock().oppid != 0;
        let up = if traced {
            real_parent(tree, &p)
        } else {
            tree.parent.get(&p.pid).copied().unwrap_or(0)
        };
        if up == of {
            return true;
        }
        // The kernel's and init's are nobody else's.
        if up <= INIT {
            return false;
        }
        let Some(next) = find(up) else {
            return false;
        };
        p = next;
    }
}

/// `child`, no longer traced, goes back to its real parent (or its
/// reaper) (`PT_DETACH`).
pub(crate) fn reparent_back(child: &Arc<Process>) {
    let mut tree = TREE.lock();
    let to = real_parent(&tree, child);
    child.trace.lock().oppid = 0;
    tree.reparent(child, to);
}

/// The reaper `pid` answers to, and its subtree (`ki_reaper`,
/// `ki_reapsubtree`).
pub(crate) fn reaper_of(pid: i32) -> (i32, i32) {
    let tree = TREE.lock();
    (tree.reaper_of(pid), tree.subtree_of(pid))
}

/// The pid given last (`kern.lastpid`).
pub(crate) fn last_pid() -> i32 {
    LAST_PID.load(Ordering::Relaxed)
}

/// The next free pid after the last one, recorded for `p`.
fn alloc_pid(p: &Weak<Process>) -> i32 {
    let mut procs = PROCS.lock();
    let mut pid = LAST_PID.load(Ordering::Relaxed);
    loop {
        pid = if pid >= PID_MAX { 2 } else { pid + 1 };
        if !procs.contains_key(&pid) {
            break;
        }
    }
    LAST_PID.store(pid, Ordering::Relaxed);
    procs.insert(pid, Weak::clone(p));
    pid
}

/// The process with pid `pid`, running or a zombie, but not one reaped.
pub(crate) fn find(pid: i32) -> Option<Arc<Process>> {
    let p = PROCS.lock().get(&pid)?.upgrade()?;
    (!p.reaped.load(Ordering::Acquire)).then_some(p)
}

/// The children a wait selects (`wait6`'s `idtype_t` and `id`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Among {
    /// `P_ALL`.
    All,
    /// `P_PID`.
    Pid(i32),
    /// `P_PGID`.
    Group(i32),
    /// `P_SID`.
    Session(i32),
    /// `P_UID`: by effective user.
    User(u32),
    /// `P_GID`: by effective group.
    EffectiveGroup(u32),
    /// `P_JAILID`.
    Jail(i32),
}

impl Among {
    fn selects(self, c: &Process) -> bool {
        match self {
            Self::All => true,
            Self::Pid(pid) => c.pid == pid,
            Self::Group(pgid) => c.pgid() == pgid,
            Self::Session(sid) => c.sid() == sid,
            Self::User(uid) => c.cred().euid() == uid,
            Self::EffectiveGroup(gid) => c.cred().egid() == gid,
            Self::Jail(id) => c.cred().jail_id() == id,
        }
    }
}

/// What `wait` found: a child's pid and its status, and whether that is
/// a stop for this debugger (`CLD_TRAPPED`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Waited {
    pub(crate) pid: i32,
    /// With an exit's whole code (`si_status`).
    pub(crate) status: i32,
    pub(crate) trapped: bool,
    /// An exited child's usage and its children's; none for a stop or a
    /// continue (`report_alive_proc` leaves the `rusage` zero).
    pub(crate) usage: Option<(crate::kinfo::Usage, crate::kinfo::Usage)>,
}

impl Waited {
    const fn new(pid: i32, status: i32) -> Self {
        Self {
            pid,
            status,
            trapped: false,
            usage: None,
        }
    }

    fn exited(c: &Process, status: i32) -> Self {
        Self {
            usage: Some(crate::kinfo::exit_usage(c)),
            ..Self::new(c.pid, status)
        }
    }
}

/// How a process ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exit {
    /// `_exit(code)`.
    Code(i32),
    /// Killed by a signal.
    Signal(u32),
    /// Killed by a signal, having dumped core (`WCOREFLAG`).
    Dumped(u32),
}

impl Exit {
    /// The status, with the whole of an exit's code.
    const fn status(self) -> i32 {
        match self {
            Self::Code(c) => exit_status(c),
            Self::Signal(sig) => (sig & 0x7f).cast_signed(),
            Self::Dumped(sig) => (sig & 0x7f).cast_signed() | 0x80,
        }
    }

    const fn from_status(st: i32) -> Self {
        if st & 0x7f == 0 {
            // The whole code, as `_exit` gave it (`WEXITSTATUS` would keep
            // 8 bits).
            Self::Code(st >> 8)
        } else if st & 0x80 != 0 {
            Self::Dumped((st & 0x7f).cast_unsigned())
        } else {
            Self::Signal((st & 0x7f).cast_unsigned())
        }
    }
}

/// Job control and suspension: whether the process is stopped, what its
/// parent's `wait4` has yet to hear, and which threads are parked.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Job {
    /// The signal that stopped the process, 0 while it runs (FreeBSD's
    /// `P_STOPPED_SIG` and `p_xsig`).
    pub(crate) stopped: u32,
    /// A stop `wait4(WUNTRACED)` has not reported (FreeBSD's `P_WAITED`
    /// clear).
    pub(crate) stop_report: bool,
    /// A continue `wait4(WCONTINUED)` has not reported (`P_CONTINUED`).
    pub(crate) cont_report: bool,
    /// The parent has heard of the stop in progress: every thread parked.
    stop_told: bool,
    /// The stop is for the debugger (`P_STOPPED_TRACE`).
    pub(crate) trace: bool,
    /// Single-threading in progress (`P_STOPPED_SINGLE`).
    single: Option<Single>,
    /// Threads parked at the boundary or in a sleep (`p_suspcount`).
    parked: usize,
}

/// Single-threading (FreeBSD's `thread_single` modes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The other threads leave (`SINGLE_EXIT`).
    Exit,
    /// The other threads park at the user boundary (`SINGLE_BOUNDARY`).
    Boundary,
}

#[derive(Clone, Copy, Debug)]
struct Single {
    /// The thread that wants to be alone.
    by: i32,
    mode: Mode,
}

/// What holds a thread back at the boundary or in a sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Suspension {
    /// Nothing.
    None,
    /// The process is stopped: park, in place in a sleep.
    Stop,
    /// Another thread is single-threading: at the boundary, leave (`Exit`)
    /// or park (`Boundary`); a sleep ends with `EINTR` or `ERESTART` to get
    /// there.
    Single(Mode),
}

/// `kern.maxfilesperproc`'s value at boot: the most `RLIMIT_NOFILE` may
/// be.
pub(crate) const MAXFILESPERPROC: u64 = 116_964;
/// `kern.maxprocperuid`'s value at boot: the most `RLIMIT_NPROC` may be.
pub(crate) const MAXPROCPERUID: u64 = 6_000;
/// `kern.maxfilesperproc` (`CTLFLAG_RW`) now.
pub(crate) static MAX_FILES_PER_PROC: AtomicU64 = AtomicU64::new(MAXFILESPERPROC);
/// `kern.maxprocperuid` (`CTLFLAG_RW`) now.
pub(crate) static MAX_PROC_PER_UID: AtomicU64 = AtomicU64::new(MAXPROCPERUID);

/// `maxfilesperproc`.
pub(crate) fn maxfilesperproc() -> u64 {
    MAX_FILES_PER_PROC.load(Ordering::Relaxed)
}

/// `maxprocperuid`.
pub(crate) fn maxprocperuid() -> u64 {
    MAX_PROC_PER_UID.load(Ordering::Relaxed)
}

/// The CPU time a process may use before the next `SIGXCPU`, in seconds
/// (`p_cpulimit`), checked once a second while one is finite.
static CPU_WATCH: sync::Once<core::pin::Pin<Box<crate::softclock::Callout>>> = sync::Once::new();

/// `RLIMIT_CPU`'s soft limit of `p` became `secs` (`p_cpulimit`): the
/// once-a-second check starts if it was not running.
pub(crate) fn cpu_limit_set(p: &Process, secs: u64) {
    p.cpulimit.store(secs, Ordering::Relaxed);
    if secs != RLIM_INFINITY {
        if CPU_WATCH.get().is_none() {
            let _ = CPU_WATCH.set(crate::softclock::Callout::new());
        }
        if !CPU_ARMED.swap(true, Ordering::AcqRel)
            && let Some(c) = CPU_WATCH.get()
        {
            c.as_ref().reset(1_000_000_000, cpu_watch, 0);
        }
    }
}

static CPU_ARMED: AtomicBool = AtomicBool::new(false);

/// `lim_cb` for every process with a finite CPU limit: past its hard
/// limit it is killed; past `p_cpulimit` it gets `SIGXCPU`, and five more
/// seconds before the next.
fn cpu_watch(_: &Sleepable, _: usize) {
    let mut any = false;
    for p in all() {
        let lim = p.cpulimit.load(Ordering::Relaxed);
        if lim == RLIM_INFINITY || p.exited.load(Ordering::Relaxed) {
            continue;
        }
        any = true;
        // To the nanosecond: whole seconds would let it run on for
        // another one.
        let used = crate::time::ticks_to_ns(p.runtime());
        let ns = |secs: u64| secs.saturating_mul(1_000_000_000);
        if used <= ns(lim) {
            continue;
        }
        let max = p.limits.lock()[rlimit::CPU as usize].rlim_max;
        let sig = if used >= ns(max) {
            kprintln!(
                "pid {} ({}), jid {}, uid {}: exceeded maximum CPU limit",
                p.pid,
                p.with_comm(|c| alloc::string::String::from_utf8_lossy(c).into_owned()),
                p.cred().jail_id(),
                p.cred().uid
            );
            abi::signal::SIGKILL
        } else {
            if lim < max {
                p.cpulimit.store(lim + 5, Ordering::Relaxed);
            }
            abi::signal::SIGXCPU
        };
        let _ = crate::signal::post(
            &p,
            crate::signal::user_info(sig, 0, abi::signal::code::SI_KERNEL),
        );
    }
    CPU_ARMED.store(any, Ordering::Release);
    if any && let Some(c) = CPU_WATCH.get() {
        c.as_ref().reset(1_000_000_000, cpu_watch, 0);
    }
}

/// FreeBSD's default limits, as `ulimit -a` shows them on a 15.1 system,
/// except the stack, which matches what exec maps.
pub(crate) fn default_limits() -> [Rlimit; rlimit::NLIMITS] {
    let inf = Rlimit {
        rlim_cur: RLIM_INFINITY,
        rlim_max: RLIM_INFINITY,
    };
    let mut l = [inf; rlimit::NLIMITS];
    l[rlimit::STACK as usize] = Rlimit {
        rlim_cur: crate::exec::DFLSSIZ,
        rlim_max: crate::exec::MAXSSIZ,
    };
    l[rlimit::DATA as usize] = Rlimit {
        rlim_cur: crate::exec::MAXDSIZ,
        rlim_max: crate::exec::MAXDSIZ,
    };
    l[rlimit::CORE as usize] = inf;
    l[rlimit::NOFILE as usize] = Rlimit {
        rlim_cur: maxfilesperproc(),
        rlim_max: maxfilesperproc(),
    };
    l[rlimit::NPROC as usize] = Rlimit {
        rlim_cur: maxprocperuid(),
        rlim_max: maxprocperuid(),
    };
    l
}

/// A process's root directory when it is not the system's (`pwd_rdir`
/// after `chroot` or in a jail), and whether it has one, readable with
/// no lock: most processes have none, and a lookup then borrows the
/// system's root at one load (FreeBSD reads `pwd_rdir` under SMR with no
/// lock either). A lookup racing a change in another thread of the
/// process starts at the old root or the new one, as FreeBSD's.
pub(crate) struct ProcRoot {
    root: PreemptLock<Option<vfs::VnodeUse>>,
    /// `root` is `Some`; changed only with it, under its lock.
    set: AtomicBool,
}

impl ProcRoot {
    pub(crate) fn new(root: Option<vfs::VnodeUse>) -> Self {
        Self {
            set: AtomicBool::new(root.is_some()),
            root: PreemptLock::new(root),
        }
    }

    /// Whether the process has a root of its own.
    pub(crate) fn is_set(&self) -> bool {
        self.set.load(Ordering::Acquire)
    }

    /// The root of its own, counted.
    pub(crate) fn get(&self) -> Option<vfs::VnodeUse> {
        if !self.is_set() {
            return None;
        }
        self.root.lock().clone()
    }

    /// Its root of its own, or `None` for the system's, as `f` sees it,
    /// under the lock unless it has none.
    pub(crate) fn with<R>(&self, f: impl FnOnce(Option<&vfs::VnodeUse>) -> R) -> R {
        if !self.is_set() {
            return f(None);
        }
        f(self.root.lock().as_ref())
    }

    /// Makes `new` its root (`None`: the system's); returns the old one.
    pub(crate) fn set(&self, new: Option<vfs::VnodeUse>) -> Option<vfs::VnodeUse> {
        let mut r = self.root.lock();
        self.set.store(new.is_some(), Ordering::Release);
        core::mem::replace(&mut *r, new)
    }
}

/// A process.
pub(crate) struct Process {
    pid: i32,
    space: SpinLock<Arc<AddressSpace>>,
    /// Which space that is, as a number that names it, readable with no
    /// lock or reference: a private umtx key is made of it on every
    /// contended lock and unlock (`p_vmspace`, as `umtx_key_get` reads it).
    space_id: AtomicUsize,
    /// Whether [`Process::suspension`] may have something to say: set
    /// when a stop or a single-threading begins, cleared once a look
    /// under `job` finds neither. A thread's check between its system
    /// call's steps reads only this (FreeBSD's `thread_check_susp` tests
    /// the thread's own pending-suspend flag first, as racily).
    suspending: AtomicBool,
    /// This process borrows its parent's address space (`vfork`) until it
    /// execs or exits; the parent sleeps meanwhile.
    vforked: AtomicBool,
    /// Where exec put the randomized parts of the image.
    layout: SharedLayout,
    pub(crate) signals: SpinLock<Signals>,
    pub(crate) limits: PreemptLock<[Rlimit; rlimit::NLIMITS]>,
    /// The real user's swap reservations, as of the last time it was asked (`cr_ruidinfo`).
    vmacct: SpinLock<Option<Arc<crate::uidinfo::UserInfo>>>,
    /// Each of `limits`' soft limits, stored with it locked, for the
    /// paths that test one on every call (FreeBSD's `lim_cur` reads the
    /// thread's own `td_limit` without a lock).
    limit_cur: [AtomicU64; rlimit::NLIMITS],
    /// The `exterrctl` buffer, 0 for none.
    pub(crate) exterr: AtomicU64,
    pgid: AtomicI32,
    sid: AtomicI32,
    /// Its session's shared state (`p_session`).
    session: SpinLock<Arc<Session>>,
    /// The exit status ([`Exit::status`]), valid once `exited` is set.
    status: AtomicI32,
    exited: AtomicBool,
    /// Set with the tree locked once exit has decided whom to tell (a
    /// zombie); a closing process descriptor decides by it.
    zombie: AtomicBool,
    /// Set once its parent has its `SIGCHLD`: `wait` may collect it, not
    /// before, as the signal goes with the zombie (`exit1` posts it before
    /// the state is `PRS_ZOMBIE`).
    collectable: AtomicBool,
    /// What holds its zombie until it is reaped ([`zref`] bits, 15.2's
    /// `p_zombieref`); changes with the tree locked.
    zref: AtomicU32,
    /// Knotes watching it: `EVFILT_PROC`, `EVFILT_SIGNAL` (`p_klist`).
    pub(crate) klist: event::Notify,
    /// Pollers and knotes of its process descriptor (`pd_selinfo`).
    pub(crate) pd_sel: event::Notify,
    /// It was reaped: it is found no more ([`find`], [`all`]), and no more
    /// events come for `klist`.
    pub(crate) reaped: AtomicBool,
    /// The pid of the child it forked last (`pd_last_child`).
    last_child: AtomicI32,
    /// How many files are process descriptors for it (`pd_fpcount`);
    /// changes with the tree locked.
    pd_files: AtomicU32,
    /// Its interval and POSIX timers, made on first use (`p_itimers`).
    timers: sync::Once<Box<crate::timers::Timers>>,
    /// Its asynchronous I/O requests, from its first (`p_aioinfo`).
    pub(crate) aio: SpinLock<Option<Arc<crate::aio::Kaio>>>,
    /// Block reads and writes and messages sent and received that
    /// `aio_return` and `aio_waitcomplete` charged it (`td_ru`'s
    /// `ru_inblock`, `ru_oublock`, `ru_msgsnd`, `ru_msgrcv`).
    pub(crate) io_counts: [AtomicU64; 4],
    /// Kernel code waiting for this process to exit (it may have no
    /// parent).
    waiters: WaitQueue,
    /// Bumped when a child exits, stops, continues, or stops borrowing
    /// the address space; `wait4` and `vfork` sleep on it.
    child_gen: AtomicU64,
    child_wait: WaitQueue,
    /// Bumped, and `pdwait` sleepers woken, when its process descriptor
    /// has news: a signal, a stop or continue, its exit (`wakeup(&p->
    /// p_procdesc)`).
    pd_gen: AtomicU64,
    pd_wait: WaitQueue,
    /// Its threads, in creation order (FreeBSD's `p_threads`). A thread
    /// joins before it runs and leaves as it exits.
    threads: SpinLock<Vec<Arc<UserThread>>>,
    /// How many `threads` holds (FreeBSD's `p_numthreads`), stored with
    /// the list locked, so that the one thread of a process can tell it
    /// is the only one without the lock.
    nthreads: AtomicU32,
    pub(crate) job: SpinLock<Job>,
    /// Where parked threads wait.
    pub(crate) stop_wait: WaitQueue,
    /// Where a single-threading thread waits for the others.
    single_wait: WaitQueue,
    /// It has had more than one thread (FreeBSD's `P_HADTHREADS`).
    had_threads: AtomicBool,
    /// CPU time of its threads that have left, in platform time units.
    dead_runtime: AtomicU64,
    /// Their voluntary and involuntary context switches (`p_ru`'s
    /// `ru_nvcsw` and `ru_nivcsw`, which `thread_exit` adds to).
    dead_switches: [AtomicU64; 2],
    /// Their page faults and signals, by [`sched::Tally`].
    dead_tallies: [AtomicU64; sched::Tally::COUNT],
    /// The user and system time its threads that have left had last been
    /// reported to use, in microseconds (FreeBSD keeps the split in
    /// `p_rux`): what the process reports for them stays at least that.
    dead_times: [AtomicU64; 2],
    /// The shortest timeout a umtx wait takes, in nanoseconds
    /// (`UMTX_OP_SET_MIN_TIMEOUT`, FreeBSD's `p_umtx_min_timeout`).
    pub(crate) umtx_min_timeout: AtomicU64,
    /// Its nice value, -20 to 20 (`p_nice`), which `setpriority` sets.
    pub(crate) nice: AtomicI32,
    /// Open descriptors. Shared by the process's threads (when there are
    /// several), so behind a sleepable lock (FreeBSD's `fd_sx`).
    /// Shared with other processes after `rfork` without `RFFDG`.
    pub(crate) files: Arc<Mutex<FdTable>>,
    /// The working directory.
    pub(crate) cwd: PreemptLock<vfs::VnodeUse>,
    /// The root directory, if not the system's (`chroot`, a jail's).
    pub(crate) root: ProcRoot,
    /// The file creation mask.
    pub(crate) umask: AtomicU16,
    /// The routing table its new sockets use (`p_fibnum`, `setfib(2)`).
    pub(crate) fib: AtomicU16,
    /// What `ps` shows of the program it runs.
    image: SpinLock<Image>,
    /// When it was created, in nanoseconds since boot.
    started: u64,
    /// It has called `execve` (FreeBSD's `P_EXEC`); a fork's child has not.
    execed: AtomicBool,
    /// Its credential; inherited.
    cred: PreemptLock<Arc<Ucred>>,
    /// Bumped as the credential is replaced (FreeBSD's `p_cowgen`), so a
    /// thread's own copy is renewed at its next system call.
    cred_gen: AtomicU64,
    /// The program it runs, while it runs it.
    /// The program and its interpreter.
    text: SpinLock<Vec<Text>>,
    /// Its credential changed since it last ran `execve` (FreeBSD's
    /// `P_SUGID`, which `issetugid` reports); inherited.
    sugid: AtomicBool,
    /// `P2_*` flags (`p_flag2`), most of which `procctl` sets.
    pub(crate) flag2: AtomicU32,
    /// The signal it gets when its parent exits (`p_pdeathsig`), 0 for
    /// none.
    pub(crate) pdeathsig: AtomicU32,
    /// The CPU seconds after which it next gets `SIGXCPU` (`p_cpulimit`).
    cpulimit: AtomicU64,
    /// Its credential is in capability mode: a copy of the credential's
    /// flag, read without its lock on every system call not allowed
    /// there. It never clears.
    capmode: AtomicBool,
    /// Its ktrace state (`p_traceflag`, `p_ktrioparms`, `p_ktr`).
    pub(crate) ktrace: crate::ktrace::Trace,
    /// The numbered CPU set it is in (`cpuset(2)`); inherited.
    cpuset: AtomicI32,
    /// Traced by a debugger (`P_TRACED`): a copy of what `trace` says,
    /// read without its lock on every system call.
    traced: AtomicBool,
    /// Its tracing (`p_oppid`, `p_ptevents`, `p_xthread`, ...).
    pub(crate) trace: SpinLock<crate::ptrace::Tracing>,
    /// Where `ptrace` requests wait for one another and for a stopped
    /// thread to serve one.
    trace_wait: WaitQueue,
    /// Keeps it from running another program, or changing its ids, while
    /// others look into it ([`ExecHold`]).
    exec_gate: ExecGate,
    /// What its reaped children used, theirs included (`p_cru`).
    pub(crate) child_usage: SpinLock<crate::kinfo::Usage>,
}

/// Whether a process is in `execve` or changing its credential
/// (`P_INEXEC`), and how many hold it from starting (`p_execblock`).
struct ExecGate {
    /// [`ExecGate::BUSY`], or the holds.
    state: AtomicU32,
    wait: WaitQueue,
}

impl ExecGate {
    const BUSY: u32 = 1 << 31;

    const fn new() -> Self {
        Self {
            state: AtomicU32::new(0),
            wait: WaitQueue::new(),
        }
    }

    /// Adds a hold, unless it is busy.
    fn hold(&self) -> bool {
        self.state
            .try_update(Ordering::Acquire, Ordering::Relaxed, |v| {
                (v != Self::BUSY).then(|| v + 1)
            })
            .is_ok()
    }

    fn unhold(&self) {
        if self.state.fetch_sub(1, Ordering::Release) == 1 {
            self.wait.wake_all();
        }
    }

    /// Makes it busy once nobody holds it, until the guard goes.
    fn enter(&self, s: &Sleepable) -> ExecBusy<'_> {
        self.wait.wait_until(s, || {
            self.state
                .compare_exchange(0, Self::BUSY, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        });
        ExecBusy(self)
    }
}

/// A process is in `execve`, or changing its credential.
struct ExecBusy<'a>(&'a ExecGate);

impl Drop for ExecBusy<'_> {
    fn drop(&mut self) {
        self.0.state.store(0, Ordering::Release);
        self.0.wait.wake_all();
    }
}

/// A process that neither runs another program nor changes its ids while
/// this is held (FreeBSD 15.2's `execve_block`): what its credential allows
/// is checked under it, and then holds for what is read of its memory. A
/// check without it could be of the ids before a set-id program, and the
/// read of that program's memory (SA-26:39).
///
/// The caller's own process needs none: its thread is in no `execve`, and
/// another's waits for this one to leave the kernel.
pub(crate) struct ExecHold {
    process: Arc<Process>,
    held: bool,
}

impl ExecHold {
    /// Holds `process`, once it is in no `execve` (`execve_block_wait`).
    pub(crate) fn wait(s: &Sleepable, process: Arc<Process>) -> Self {
        let held = !Self::own(&process);
        if held {
            let g = &process.exec_gate;
            g.wait.wait_until(s, || g.hold());
        }
        Self { process, held }
    }

    /// Holds `process`, or `EBUSY` while it is in `execve`, which is what
    /// `p_candebug` says of one.
    pub(crate) fn try_new(process: Arc<Process>) -> Result<Self, Errno> {
        let held = !Self::own(&process);
        if held && !process.exec_gate.hold() {
            return Err(Errno::EBUSY);
        }
        Ok(Self { process, held })
    }

    /// `process` as it is, with no hold.
    pub(crate) const fn none(process: Arc<Process>) -> Self {
        Self {
            process,
            held: false,
        }
    }

    fn own(p: &Arc<Process>) -> bool {
        Process::with_current(|me| core::ptr::eq(me, Arc::as_ptr(p))) == Some(true)
    }
}

impl core::ops::Deref for ExecHold {
    type Target = Arc<Process>;

    fn deref(&self) -> &Arc<Process> {
        &self.process
    }
}

impl Drop for ExecHold {
    fn drop(&mut self) {
        if self.held {
            self.process.exec_gate.unhold();
        }
    }
}

/// What holds a zombie until it is reaped (15.2's `p_zombieref`): it goes
/// once nothing does. A child's parent holds it, unless it was made by
/// `pdfork` with `PD_NOWAITPID`; a process descriptor holds it while open.
pub(crate) mod zref {
    /// Its parent, which collects it with `wait` (`PZOMBIEREF_PARENT`).
    pub(crate) const PARENT: u32 = 0x1;
    /// Its process descriptor (`PZOMBIEREF_PROCDESC`).
    pub(crate) const PROCDESC: u32 = 0x2;
    /// A parent it is handed back to may collect it again
    /// (`PZOMBIEREF_NEEDPARENT`): not one made with `PD_NOWAITPID`.
    pub(crate) const NEEDPARENT: u32 = 0x4;
}

/// `kern.pdfork_implicit_nowaitpid`: every `pdfork` as if with
/// `PD_NOWAITPID`.
pub(crate) static PDFORK_IMPLICIT_NOWAITPID: AtomicBool = AtomicBool::new(false);

/// Adds `kern.pdfork_implicit_nowaitpid`.
pub(crate) fn sysctl_init(s: &Sleepable) {
    use sysctl::{Number, Value};
    crate::sysctl::with(s, |t| {
        let kern = t.child(t.root(), "kern").expect("kern node");
        t.add_writable(
            kern,
            Number::Auto,
            "pdfork_implicit_nowaitpid",
            "PD_NOWAITPID is assumed to be always set",
            0,
            Value::U8(alloc::boxed::Box::new(|| {
                u8::from(PDFORK_IMPLICIT_NOWAITPID.load(Ordering::Relaxed))
            })),
            sysctl::u8_writer(|v| {
                PDFORK_IMPLICIT_NOWAITPID.store(v != 0, Ordering::Relaxed);
                Ok(())
            }),
        )
        .expect("kern.pdfork_implicit_nowaitpid");
    });
}

/// `p_flag2` bits (sys/sys/proc.h).
pub(crate) mod p2 {
    /// New children are protected too (`PPROT_INHERIT`).
    pub(crate) const INHERIT_PROTECTED: u32 = 0x0000_0001;
    /// `P_PROTECTED`, which FreeBSD keeps in `p_flag`: `protect(1)` marked
    /// the process as one not to kill when memory runs out. Kept in this
    /// word, in a bit `p_flag2` does not use; `kinfo_proc` reports it
    /// where FreeBSD has it.
    pub(crate) const PROTECTED: u32 = 0x8000_0000;
    pub(crate) const NOTRACE: u32 = 0x0000_0002;
    pub(crate) const NOTRACE_EXEC: u32 = 0x0000_0004;
    pub(crate) const TRAPCAP: u32 = 0x0000_0020;
    pub(crate) const ASLR_ENABLE: u32 = 0x0000_0040;
    pub(crate) const ASLR_DISABLE: u32 = 0x0000_0080;
    pub(crate) const ASLR_IGNSTART: u32 = 0x0000_0100;
    pub(crate) const PROTMAX_ENABLE: u32 = 0x0000_0200;
    pub(crate) const PROTMAX_DISABLE: u32 = 0x0000_0400;
    pub(crate) const STKGAP_DISABLE: u32 = 0x0000_0800;
    pub(crate) const STKGAP_DISABLE_EXEC: u32 = 0x0000_1000;
    pub(crate) const NO_NEW_PRIVS: u32 = 0x0000_8000;
    pub(crate) const WXORX_DISABLE: u32 = 0x0001_0000;
    pub(crate) const WXORX_ENABLE_EXEC: u32 = 0x0002_0000;
    /// `membarrier` registrations, which `execve` ends and children do
    /// not inherit.
    pub(crate) const MEMBAR_PRIVE: u32 = 0x0010_0000;
    pub(crate) const MEMBAR_PRIVE_SYNCORE: u32 = 0x0020_0000;
    pub(crate) const MEMBAR_GLOBE: u32 = 0x0040_0000;
    pub(crate) const LOGSIGEXIT_ENABLE: u32 = 0x0080_0000;
    pub(crate) const LOGSIGEXIT_CTL: u32 = 0x0100_0000;
    /// What a child inherits (`fork1`).
    pub(crate) const INHERITED: u32 = ASLR_DISABLE
        | ASLR_ENABLE
        | ASLR_IGNSTART
        | NOTRACE
        | NOTRACE_EXEC
        | PROTMAX_ENABLE
        | PROTMAX_DISABLE
        | TRAPCAP
        | STKGAP_DISABLE
        | STKGAP_DISABLE_EXEC
        | NO_NEW_PRIVS
        | WXORX_DISABLE
        | WXORX_ENABLE_EXEC
        | LOGSIGEXIT_CTL
        | LOGSIGEXIT_ENABLE;
}

/// What a session's processes share (FreeBSD's `struct session`, besides
/// its leader and terminal).
#[derive(Debug)]
pub(crate) struct Session {
    /// The login name `setlogin` set (`s_login`), without its NUL.
    login: SpinLock<Vec<u8>>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            login: SpinLock::new(Vec::new()),
        }
    }
}

/// `MAXLOGNAME`: a login name's room, with its NUL.
pub(crate) const MAXLOGNAME: usize = 33;

/// The program a process runs, as `kern.proc` reports it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Image {
    /// The command name (`ki_comm`): the name of the file it runs, not of
    /// a symbolic link that led there.
    pub(crate) comm: Vec<u8>,
    /// The arguments, each NUL-terminated (`kern.proc.args`).
    pub(crate) args: Arc<[u8]>,
    /// The executable's path (`kern.proc.pathname`).
    pub(crate) path: Arc<[u8]>,
    /// The auxiliary vector exec gave it (`kern.proc.auxv`).
    pub(crate) auxv: Arc<[u8]>,
}

impl Image {
    /// For the program at `path`, its whole path, run with `argv`.
    fn new(path: &[u8], argv: &[&[u8]]) -> Self {
        let name = path.rsplit(|&b| b == b'/').next().unwrap_or(path);
        let comm = name[..name.len().min(abi::kinfo::MAXCOMLEN)].to_vec();
        let mut args = Vec::new();
        for a in argv {
            args.extend_from_slice(a);
            args.push(0);
        }
        Self {
            comm,
            args: args.into(),
            path: path.into(),
            auxv: Arc::from([]),
        }
    }
}

/// A program a process runs, or its interpreter, counted on its vnode
/// while it runs, so the file cannot be opened for writing meanwhile
/// (FreeBSD's `VV_TEXT`, which exec's mappings of both set).
pub(crate) struct Text(Arc<Vnode>);

impl Text {
    /// `ETXTBSY` if a file has it open for writing.
    pub(crate) fn new(v: &Arc<Vnode>) -> Result<Self, Errno> {
        v.add_text()?;
        Ok(Self(Arc::clone(v)))
    }
}

impl Clone for Text {
    fn clone(&self) -> Self {
        // Running already, it has no writers to refuse it.
        let _ = self.0.add_text();
        Self(Arc::clone(&self.0))
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        self.0.drop_text();
    }
}

/// How a user thread enters user mode.
struct Start {
    thread: Arc<UserThread>,
    frame: TrapFrame,
    tls: [u64; 2],
    context: Option<crate::signal::Prepared>,
}

/// What `exec` runs: the program at a path (`execve`), or the file open
/// as a descriptor (`fexecve`).
pub(crate) enum Program<'a> {
    Path(&'a [u8]),
    File(Arc<Vnode>, i32),
}

/// An image `exec` loaded, and the program and arguments it runs with
/// (a script's interpreter's).
struct Loaded {
    /// The credential it runs with, if not the caller's.
    cred: Option<Ucred>,
    /// It runs set-id (`credential_setid`).
    setid: bool,
    text: Text,
    file: Arc<Vnode>,
    space: Arc<AddressSpace>,
    image: crate::exec::Image,
    /// The whole path of the file it runs, symbolic links followed.
    path: Vec<u8>,
    argv: Vec<Vec<u8>>,
}

/// A new thread's state, besides its registers.
pub(crate) struct NewThread {
    /// Its user thread registers (`hal::user::tls`, `tls2`).
    pub(crate) tls: [u64; 2],
    /// The TLS base `sysarch` records (amd64).
    pub(crate) tls_base: Option<u64>,
    pub(crate) sig: ThreadSignals,
    /// A copy of the caller's FP state (`fork`), rather than the initial
    /// one.
    pub(crate) fork_fpu: bool,
    /// The CPUs it may run on (its `cpuset`); bound if that is one.
    pub(crate) cpus: crate::uthread::Cpus,
    /// Its class and priority.
    pub(crate) rtprio: abi::thr::Rtprio,
    /// A context it loads first (`thr_create`): FP state, a thread pointer.
    pub(crate) context: Option<crate::signal::Prepared>,
}

impl NewThread {
    /// A process's first thread, made by the kernel: on `cpu` alone, if
    /// given. That is the kernel's placement, not a mask of the thread's
    /// own: a change to its set replaces it.
    fn first(cpu: Option<hal::CpuId>) -> Self {
        Self {
            tls: [0; 2],
            tls_base: None,
            sig: ThreadSignals::new(),
            fork_fpu: false,
            cpus: crate::uthread::Cpus {
                mask: cpu.map_or(u64::MAX, |c| 1 << c.0),
                own: false,
                domain: 0,
            },
            rtprio: crate::uthread::NORMAL,
            context: None,
        }
    }
}

impl Process {
    /// A process running in `space` with descriptors `files`, with no
    /// threads yet: a child of `parent` (inheriting its signal state,
    /// limits, layout, group, session, working directory, and umask), or a
    /// new session's leader laid out as `layout` says, in the root.
    fn create(
        space: Arc<AddressSpace>,
        layout: Layout,
        parent: Option<&Arc<Self>>,
        files: Arc<Mutex<FdTable>>,
    ) -> Arc<Self> {
        let (signals, limits) = match parent {
            Some(p) => (p.signals.lock().forked(), *p.limits.lock()),
            None => (Signals::new(), default_limits()),
        };
        let cwd = parent.map_or_else(|| crate::fs::root().use_ref(), |p| p.cwd.lock().clone());
        let umask = parent.map_or(0o022, |p| p.umask.load(Ordering::Relaxed));
        let image = parent.map(|p| p.image.lock().clone()).unwrap_or_default();
        let cred = parent.map_or_else(crate::cred::root_shared, |p| p.cred());
        let sugid = parent.is_some_and(|p| p.sugid.load(Ordering::Relaxed));
        let text = parent.map(|p| p.text.lock().clone()).unwrap_or_default();
        let p = Arc::new_cyclic(|me| {
            let pid = alloc_pid(me);
            Self {
                pid,
                space_id: AtomicUsize::new(Arc::as_ptr(&space) as usize),
                space: SpinLock::new(space),
                suspending: AtomicBool::new(false),
                vforked: AtomicBool::new(false),
                layout: SharedLayout::new(parent.map_or(layout, |p| p.layout())),
                signals: SpinLock::new(signals),
                limit_cur: core::array::from_fn(|i| AtomicU64::new(limits[i].rlim_cur)),
                limits: PreemptLock::new(limits),
                vmacct: SpinLock::new(None),
                exterr: AtomicU64::new(parent.map_or(0, |p| p.exterr.load(Ordering::Relaxed))),
                pgid: AtomicI32::new(parent.map_or(pid, |p| p.pgid())),
                sid: AtomicI32::new(parent.map_or(pid, |p| p.sid())),
                // A session the kernel starts is logged in as root, as
                // init's own is (it calls `setlogin("root")`).
                session: SpinLock::new(parent.map_or_else(
                    || {
                        Arc::new(Session {
                            login: SpinLock::new(b"root".to_vec()),
                        })
                    },
                    |p| p.session(),
                )),
                status: AtomicI32::new(0),
                exited: AtomicBool::new(false),
                collectable: AtomicBool::new(false),
                zombie: AtomicBool::new(false),
                zref: AtomicU32::new(zref::PARENT | zref::NEEDPARENT),
                klist: event::Notify::new(),
                pd_sel: event::Notify::new(),
                reaped: AtomicBool::new(false),
                last_child: AtomicI32::new(0),
                pd_files: AtomicU32::new(0),
                timers: sync::Once::new(),
                aio: SpinLock::new(None),
                io_counts: [const { AtomicU64::new(0) }; 4],
                waiters: WaitQueue::new(),
                child_gen: AtomicU64::new(0),
                child_wait: WaitQueue::new(),
                pd_gen: AtomicU64::new(0),
                pd_wait: WaitQueue::new(),
                threads: SpinLock::new(Vec::new()),
                nthreads: AtomicU32::new(0),
                job: SpinLock::new(Job::default()),
                stop_wait: WaitQueue::new(),
                single_wait: WaitQueue::new(),
                exec_gate: ExecGate::new(),
                had_threads: AtomicBool::new(false),
                dead_runtime: AtomicU64::new(0),
                dead_switches: [AtomicU64::new(0), AtomicU64::new(0)],
                dead_tallies: [const { AtomicU64::new(0) }; sched::Tally::COUNT],
                dead_times: [AtomicU64::new(0), AtomicU64::new(0)],
                nice: AtomicI32::new(parent.map_or(0, |p| p.nice.load(Ordering::Relaxed))),
                umtx_min_timeout: AtomicU64::new(
                    parent.map_or(0, |p| p.umtx_min_timeout.load(Ordering::Relaxed)),
                ),
                files,
                cwd: PreemptLock::new(cwd),
                root: ProcRoot::new(parent.and_then(|p| p.root.get())),
                umask: AtomicU16::new(umask),
                fib: AtomicU16::new(parent.map_or(0, |p| p.fib.load(Ordering::Relaxed))),
                image: SpinLock::new(image),
                started: crate::time::now_ns(),
                execed: AtomicBool::new(false),
                cred: PreemptLock::new(cred),
                cred_gen: AtomicU64::new(0),
                text: SpinLock::new(text),
                sugid: AtomicBool::new(sugid),
                flag2: AtomicU32::new(parent.map_or(0, |p| {
                    let f2 = p.flag2.load(Ordering::Relaxed);
                    // `fork1`: protection passes on only where it was
                    // set to (`P2_INHERIT_PROTECTED`).
                    let protect = if f2 & p2::INHERIT_PROTECTED != 0 {
                        p2::INHERIT_PROTECTED | p2::PROTECTED
                    } else {
                        0
                    };
                    f2 & p2::INHERITED | protect
                })),
                pdeathsig: AtomicU32::new(0),
                cpulimit: AtomicU64::new(
                    parent.map_or(RLIM_INFINITY, |p| p.cpulimit.load(Ordering::Relaxed)),
                ),
                capmode: AtomicBool::new(parent.is_some_and(|p| p.in_capability_mode())),
                ktrace: crate::ktrace::Trace::default(),
                cpuset: AtomicI32::new(
                    parent.map_or(crate::cpuset::DEFAULT, |p| p.cpuset.load(Ordering::Relaxed)),
                ),
                traced: AtomicBool::new(false),
                trace: SpinLock::new(crate::ptrace::Tracing::default()),
                trace_wait: WaitQueue::new(),
                child_usage: SpinLock::new(crate::kinfo::Usage::default()),
            }
        });
        crate::prison::proc_joined(&p.cred());
        if let Some(parent) = parent {
            let mut tree = TREE.lock();
            tree.parent.insert(p.pid, parent.pid);
            tree.children
                .entry(parent.pid)
                .or_default()
                .push(Arc::clone(&p));
            tree.forked(parent.pid, p.pid);
        }
        p
    }

    /// Whether this is a `vfork` child its parent waits for (FreeBSD's
    /// `P_PPWAIT`).
    pub(crate) fn vforked(&self) -> bool {
        self.vforked.load(Ordering::Acquire)
    }

    /// Its credential. The running thread's own is [`crate::fs::cred`].
    /// The account its mappings' swap is charged to: the real user's.
    pub(crate) fn vm_account(&self) -> Arc<crate::uidinfo::UserInfo> {
        let ruid = self.cred.lock().ruid;
        let mut a = self.vmacct.lock();
        match &*a {
            Some(u) if u.ruid() == ruid => Arc::clone(u),
            _ => {
                let u = crate::uidinfo::user_info(ruid);
                *a = Some(Arc::clone(&u));
                u
            }
        }
    }

    pub(crate) fn cred(&self) -> Arc<Ucred> {
        Arc::clone(&self.cred.lock())
    }

    /// Its credential, with the generation it is of.
    pub(crate) fn cred_with_gen(&self) -> (u64, Arc<Ucred>) {
        // Acquire: a credential set before the generation it bumped is seen.
        let g = self.cred_gen.load(Ordering::Acquire);
        (g, self.cred())
    }

    /// The credential's generation (`p_cowgen`).
    pub(crate) fn cred_gen(&self) -> u64 {
        self.cred_gen.load(Ordering::Acquire)
    }

    /// Replaces its credential (`proc_set_cred`). No thread's own copy
    /// changes here, the calling thread's included: each takes the new one
    /// when it next enters the kernel (`thread_cow_update`), so the caller
    /// finishes its system call on the credential it began with, as in
    /// FreeBSD. Code after this in the same call that wants the new one
    /// reads the process's ([`Self::cred`]).
    fn set_cred(&self, c: Ucred) {
        *self.cred.lock() = Arc::new(c);
        self.cred_gen.fetch_add(1, Ordering::Release);
    }

    /// Its credential's jail (`None` on the host), without taking the
    /// whole credential.
    pub(crate) fn jail(&self) -> Option<Arc<dyn security::Jail>> {
        self.cred.lock().jail.clone()
    }

    fn session(&self) -> Arc<Session> {
        Arc::clone(&self.session.lock())
    }

    /// Its session's login name (`getlogin`).
    pub(crate) fn login(&self) -> Vec<u8> {
        self.session().login.lock().clone()
    }

    /// Sets its session's login name (`setlogin`).
    pub(crate) fn set_login(&self, name: &[u8]) {
        *self.session().login.lock() = name.to_vec();
    }

    /// Whether its credential holds privilege `p` (`priv_check`): `EPERM`
    /// if not.
    pub(crate) fn priv_check(&self, p: Priv) -> Result<(), Errno> {
        self.cred.lock().priv_check(p)
    }

    /// `p_cansee`: whether it may see `p` (`ESRCH` if not).
    pub(crate) fn can_see(&self, p: &Self) -> Result<(), Errno> {
        if core::ptr::eq(self, p) {
            return Ok(());
        }
        self.cred().can_see(&p.cred())
    }

    /// `p_cansignal`: whether it may send `sig` to `p`. Any process may
    /// continue one in its session.
    pub(crate) fn can_signal(&self, p: &Self, sig: u32) -> Result<(), Errno> {
        if core::ptr::eq(self, p) || (sig == abi::signal::SIGCONT && self.sid() == p.sid()) {
            return Ok(());
        }
        self.cred().can_signal(&p.cred(), p.sugid(), sig)
    }

    /// `p_cansched`: whether it may change `p`'s scheduling.
    pub(crate) fn can_sched(&self, p: &Self) -> Result<(), Errno> {
        if core::ptr::eq(self, p) {
            return Ok(());
        }
        self.cred().can_sched(&p.cred())
    }

    /// `p_candebug`: whether it may debug `p`. init is out of reach above
    /// securelevel 0, and a process in `execve` until it is done (`EBUSY`):
    /// it may be about to run a set-id program. Only under an
    /// [`ExecHold`] does the answer stay true.
    pub(crate) fn can_debug(&self, p: &Self) -> Result<(), Errno> {
        if core::ptr::eq(self, p) {
            return Ok(());
        }
        let cred = self.cred();
        cred.can_debug(&p.cred(), p.sugid())?;
        if p.pid == 1 {
            cred.securelevel_gt(0)?;
        }
        if p.exec_gate.state.load(Ordering::Relaxed) == ExecGate::BUSY {
            return Err(Errno::EBUSY);
        }
        // Refused by `PROC_TRACE_CTL`, but to `PRIV_DEBUG_DENIED`.
        if p.flag2.load(Ordering::Relaxed) & p2::NOTRACE != 0 {
            cred.priv_check(Priv::DebugDenied)?;
        }
        Ok(())
    }

    /// Changes its credential as `change` says, from the current one; the
    /// process is then set-id tainted. Only its own thread changes it,
    /// once nobody looks into the process by what the old one allowed
    /// (`execve_block_pass`).
    pub(crate) fn change_cred(
        &self,
        s: &Sleepable,
        change: impl FnOnce(&Ucred) -> Result<Ucred, Errno>,
    ) -> Result<(), Errno> {
        let _busy = self.exec_gate.enter(s);
        let old = self.cred();
        let new = change(&old)?;
        if new != *old {
            self.set_cred(new);
            self.sugid.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Replaces its credential with `change`'s, leaving it untainted (what
    /// FreeBSD's `proc_set_cred` alone does: `setloginclass`, `cap_enter`,
    /// `jail_attach`). Only its own thread changes it.
    pub(crate) fn replace_cred(
        &self,
        change: impl FnOnce(&Ucred) -> Result<Ucred, Errno>,
    ) -> Result<(), Errno> {
        let new = change(&self.cred())?;
        self.set_cred(new);
        Ok(())
    }

    /// Whether it is in capability mode.
    pub(crate) fn in_capability_mode(&self) -> bool {
        self.capmode.load(Ordering::Relaxed)
    }

    /// `cap_enter`: its credential enters capability mode, for good.
    pub(crate) fn enter_capability_mode(&self) {
        if self.in_capability_mode() {
            return;
        }
        let _ = self.replace_cred(|c| {
            let mut c = c.clone();
            c.flags |= security::CRED_FLAG_CAPMODE;
            Ok(c)
        });
        self.capmode.store(true, Ordering::Relaxed);
    }

    /// How many processes, zombies too, have real uid `ruid` (FreeBSD's
    /// `ui_proccnt`).
    pub(crate) fn count_of(ruid: u32) -> usize {
        all().iter().filter(|p| p.cred().ruid == ruid).count()
    }

    /// Whether its credential changed since it last ran `execve`.
    pub(crate) fn sugid(&self) -> bool {
        self.sugid.load(Ordering::Relaxed)
    }

    /// The program it runs.
    pub(crate) fn image(&self) -> Image {
        self.image.lock().clone()
    }

    /// Replaces its arguments as `kern.proc.args` shows them
    /// (`setproctitle`).
    pub(crate) fn set_args(&self, args: &[u8]) {
        self.image.lock().args = args.into();
    }

    /// Calls `f` with its command name (`ki_comm`), without copying the
    /// rest of the image.
    pub(crate) fn with_comm<R>(&self, f: impl FnOnce(&[u8]) -> R) -> R {
        f(&self.image.lock().comm)
    }

    /// When it was created, in nanoseconds since boot.
    pub(crate) const fn started(&self) -> u64 {
        self.started
    }

    /// The program it runs (`p_textvp`).
    pub(crate) fn text_vnode(&self) -> Option<Arc<Vnode>> {
        self.text.lock().first().map(|t| Arc::clone(&t.0))
    }

    /// Whether it has called `execve`.
    pub(crate) fn execed(&self) -> bool {
        self.execed.load(Ordering::Relaxed)
    }

    /// The CPUs its threads may run on, one bit each: the union of theirs
    /// (FreeBSD's `CPU_WHICH_PID` answer).
    pub(crate) fn cpus(&self) -> u64 {
        let mut mask = 0;
        self.each_thread(|t| {
            mask |= t.cpus();
            true
        });
        mask
    }

    /// Gives every thread `mask` as CPUs of its own (`cpuset_setaffinity`
    /// for a process).
    pub(crate) fn set_own_cpus(&self, mask: u64) {
        for t in self.threads() {
            t.set_own_cpus(mask);
        }
    }

    /// Whether its parent may collect it with `wait` (its reference).
    fn waitable(&self) -> bool {
        self.zref.load(Ordering::Acquire) & zref::PARENT != 0
    }

    /// Whether a process descriptor for it is open.
    fn described(&self) -> bool {
        self.zref.load(Ordering::Acquire) & zref::PROCDESC != 0
    }

    /// Drops reference `r` (the tree locked); true if none is left, and
    /// the zombie is to go (`proc_reap`'s `p_zombieref` test).
    fn unref(&self, r: u32) -> bool {
        self.zref.fetch_and(!r, Ordering::AcqRel) & !r & (zref::PARENT | zref::PROCDESC) == 0
    }

    /// Whether it has exited (a zombie, until reaped).
    pub(crate) fn is_zombie(&self) -> bool {
        self.zombie.load(Ordering::Acquire)
    }

    /// Whether its exit status is set (`P_WEXIT` past `p_xexit`).
    pub(crate) fn has_exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    /// What `pdwait` reports of it once it is a zombie, reaped or not
    /// (the exit `procdesc_exit` keeps).
    pub(crate) fn exit_waited(&self) -> Waited {
        Waited::exited(self, self.status.load(Ordering::Relaxed))
    }

    /// The status `wait` reports, once it has exited (`KW_EXITCODE`).
    pub(crate) fn wait_status(&self) -> i32 {
        abi::resource::wait_status(self.status.load(Ordering::Relaxed))
    }

    /// How it ended, once it has exited.
    pub(crate) fn how_ended(&self) -> Exit {
        Exit::from_status(self.status.load(Ordering::Relaxed))
    }

    /// The pid of the child it forked last.
    pub(crate) fn last_child(&self) -> i32 {
        self.last_child.load(Ordering::Relaxed)
    }

    /// Its timers (`itimers_alloc` on first use).
    pub(crate) fn timers(self: &Arc<Self>) -> &crate::timers::Timers {
        loop {
            if let Some(t) = self.timers.get() {
                return t;
            }
            let _ = self.timers.set(crate::timers::Timers::new(self));
        }
    }

    /// The address space the process runs in now.
    pub(crate) fn space(&self) -> Arc<AddressSpace> {
        Arc::clone(&self.space.lock())
    }

    /// A number naming the address space the process runs in now (its
    /// address), for keys that only tell spaces apart.
    pub(crate) fn space_id(&self) -> usize {
        self.space_id.load(Ordering::Relaxed)
    }

    /// Puts `new` in place of the process's address space; returns the
    /// old one.
    fn replace_space(&self, new: Arc<AddressSpace>) -> Arc<AddressSpace> {
        let mut space = self.space.lock();
        self.space_id
            .store(Arc::as_ptr(&new) as usize, Ordering::Relaxed);
        core::mem::replace(&mut *space, new)
    }

    pub(crate) const fn pid(&self) -> i32 {
        self.pid
    }

    pub(crate) fn pgid(&self) -> i32 {
        self.pgid.load(Ordering::Relaxed)
    }

    pub(crate) fn sid(&self) -> i32 {
        self.sid.load(Ordering::Relaxed)
    }

    /// The parent's pid as the process sees it (`p_oppid`): while it is
    /// traced, its real parent's, not its debugger's.
    pub(crate) fn ppid(&self) -> i32 {
        if self.is_traced() {
            return self.trace.lock().oppid;
        }
        self.ppid_tree()
    }

    /// Its children, then the children a debugger took from it (`p_orphans`),
    /// with whether each is one of those.
    pub(crate) fn children_and_orphans(&self) -> Vec<(Arc<Self>, bool)> {
        let tree = TREE.lock();
        let mut out: Vec<(Arc<Self>, bool)> = tree
            .children
            .get(&self.pid)
            .map(|k| k.iter().map(|c| (Arc::clone(c), false)).collect())
            .unwrap_or_default();
        let orphans: Vec<i32> = tree.orphans.get(&self.pid).cloned().unwrap_or_default();
        drop(tree);
        out.extend(orphans.into_iter().filter_map(find).map(|c| (c, true)));
        out
    }

    /// The parent's pid in the tree (`p_pptr`: the debugger while
    /// traced; 1 for an orphan, 0 for a process the kernel started).
    pub(crate) fn ppid_tree(&self) -> i32 {
        TREE.lock().parent.get(&self.pid).copied().unwrap_or(0)
    }

    /// The numbered CPU set it is in.
    pub(crate) fn cpuset(&self) -> i32 {
        self.cpuset.load(Ordering::Relaxed)
    }

    pub(crate) fn set_cpuset(&self, id: i32) {
        self.cpuset.store(id, Ordering::Relaxed);
    }

    /// Whether a debugger traces it (`P_TRACED`).
    pub(crate) fn is_traced(&self) -> bool {
        self.traced.load(Ordering::Acquire)
    }

    /// Starts its tracing (`proc_set_traced`): `oppid` its real parent,
    /// the default events, and `start`. If that is stopped,
    /// [`Self::tell_trace_stop`] is next.
    pub(crate) fn set_traced(&self, oppid: i32, start: crate::ptrace::Start) {
        use crate::ptrace::Start;
        let mut tr = self.trace.lock();
        tr.oppid = oppid;
        tr.events = abi::ptrace::PTRACE_DEFAULT;
        tr.first_stop = start == Start::StopToCome;
        tr.killed = false;
        if let Start::Stopped(sig) = start {
            tr.xthread = None;
            self.set_trace_stop(sig);
        }
        self.traced.store(true, Ordering::Release);
    }

    /// Ends its tracing (`P_TRACED` cleared); the reporting thread
    /// stays for the resuming request to hand its signal.
    pub(crate) fn clear_traced(&self) {
        // Under the lock: a thread about to stop for the debugger has, or
        // finds it gone.
        let mut tr = self.trace.lock();
        self.traced.store(false, Ordering::Release);
        tr.pptrace = false;
    }

    /// Where `ptrace` requests on it wait.
    pub(crate) fn trace_wait(&self) -> &WaitQueue {
        &self.trace_wait
    }

    /// Its thread `tid`.
    pub(crate) fn thread_by_tid(&self, tid: i32) -> Option<Arc<UserThread>> {
        self.threads.lock().iter().find(|t| t.tid() == tid).cloned()
    }

    /// Single-threading to exit is under way (`P_SINGLE_EXIT`).
    pub(crate) fn exiting_single(&self) -> bool {
        self.job.lock().single.is_some_and(|x| x.mode == Mode::Exit)
    }

    /// It is stopped for its debugger, every thread, and the debugger
    /// has waited for the stop (`proc_can_ptrace`'s test).
    pub(crate) fn trace_stopped_and_waited(&self) -> bool {
        let job = self.job.lock();
        job.trace && job.stopped != 0 && job.stop_told && !job.stop_report
    }

    /// Where `mmap` without an address starts looking.
    pub(crate) fn mmap_base(&self) -> u64 {
        self.layout.anon_loc.load(Ordering::Relaxed)
    }

    /// The process the current thread runs for.
    pub(crate) fn current() -> Option<Arc<Self>> {
        UserThread::with_current(|t| Arc::clone(t.process()))
    }

    /// Whether the calling thread is the process's only one, so that only
    /// it can change what the process's threads share (its descriptor
    /// table).
    /// Resource `which`'s soft limit (`lim_cur`), without the lock.
    pub(crate) fn limit_cur(&self, which: u32) -> u64 {
        self.limit_cur[which as usize].load(Ordering::Relaxed)
    }

    /// Sets limit `i` (`kern_proc_setrlimit`).
    pub(crate) fn set_limit(&self, i: usize, l: Rlimit) {
        let mut limits = self.limits.lock();
        limits[i] = l;
        self.limit_cur[i].store(l.rlim_cur, Ordering::Relaxed);
    }

    pub(crate) fn sole_thread(&self) -> bool {
        // Only a process's own threads add to it, so its one thread
        // reads a count nothing else raises.
        self.nthreads.load(Ordering::Relaxed) <= 1
    }

    /// Stores the length of `threads`, which the caller holds.
    fn count_threads(&self, threads: &[Arc<UserThread>]) {
        let n = u32::try_from(threads.len()).unwrap_or(u32::MAX);
        self.nthreads.store(n, Ordering::Relaxed);
    }

    /// Whether its one thread is all that reaches its descriptor table
    /// (not shared by `rfork`), which may then be read without the lock.
    pub(crate) fn sole_user_of_files(&self) -> bool {
        self.sole_thread() && Arc::strong_count(&self.files) == 1
    }

    /// `rfork(RFPROC)`: a child sharing the descriptor table.
    pub(crate) fn fork_shared_files(
        self: &Arc<Self>,
        s: &Sleepable,
        frame: &TrapFrame,
    ) -> Result<i32, Errno> {
        self.fork_with(s, frame, false, None, false, true)
            .map(|(pid, _)| pid)
    }

    /// Runs `f` on the current process, borrowed (no reference taken):
    /// `None` on a kernel thread.
    pub(crate) fn with_current<R>(f: impl FnOnce(&Self) -> R) -> Option<R> {
        UserThread::with_current(|t| f(t.process()))
    }

    /// Its threads, in creation order.
    pub(crate) fn threads(&self) -> Vec<Arc<UserThread>> {
        self.threads.lock().clone()
    }

    /// Calls `f` on each thread, in creation order, with the list locked:
    /// `f` must not take the process's own locks but a thread's.
    pub(crate) fn each_thread(&self, mut f: impl FnMut(&Arc<UserThread>) -> bool) {
        for t in self.threads.lock().iter() {
            if !f(t) {
                break;
            }
        }
    }

    /// Its first thread (FreeBSD's `FIRST_THREAD_IN_PROC`).
    pub(crate) fn first_thread(&self) -> Option<Arc<UserThread>> {
        self.threads.lock().first().cloned()
    }

    /// How many threads it has.
    pub(crate) fn thread_count(&self) -> usize {
        self.threads.lock().len()
    }

    /// Whether it has had more than one thread.
    pub(crate) fn had_threads(&self) -> bool {
        self.had_threads.load(Ordering::Relaxed)
    }

    /// The CPU time its threads used, those gone included, in platform
    /// time units.
    pub(crate) fn runtime(&self) -> u64 {
        let mut ticks = self.dead_runtime.load(Ordering::Relaxed);
        self.each_thread(|t| {
            ticks += t.sched().map_or(0, |s| s.runtime());
            true
        });
        ticks
    }

    /// The page faults and signals of its threads that have left, by
    /// [`sched::Tally`].
    pub(crate) fn dead_tallies(&self) -> [u64; sched::Tally::COUNT] {
        core::array::from_fn(|i| self.dead_tallies[i].load(Ordering::Relaxed))
    }

    /// The context switches of its threads that have left: voluntary,
    /// involuntary.
    pub(crate) fn dead_switches(&self) -> (u64, u64) {
        (
            self.dead_switches[0].load(Ordering::Relaxed),
            self.dead_switches[1].load(Ordering::Relaxed),
        )
    }

    /// The current thread, leaving, leaves its time and its counts with
    /// the process (`thread_exit`'s `ruxagg` and `rucollect`). The switch
    /// away it is about to make counts as voluntary, as there.
    fn bank_current_usage(&self) {
        self.dead_runtime
            .fetch_add(sched::current_runtime(), Ordering::Relaxed);
        let (user, sys) = crate::kinfo::thread_times(&sched::current());
        self.dead_times[0].fetch_add(user, Ordering::Relaxed);
        self.dead_times[1].fetch_add(sys, Ordering::Relaxed);
        let (v, i) = sched::current().context_switches();
        self.dead_switches[0].fetch_add(v + 1, Ordering::Relaxed);
        self.dead_switches[1].fetch_add(i, Ordering::Relaxed);
        for (total, n) in self.dead_tallies.iter().zip(sched::current().tallies()) {
            total.fetch_add(n, Ordering::Relaxed);
        }
    }

    /// The user and system time of its threads that have left, in
    /// microseconds.
    pub(crate) fn dead_times(&self) -> (u64, u64) {
        (
            self.dead_times[0].load(Ordering::Relaxed),
            self.dead_times[1].load(Ordering::Relaxed),
        )
    }

    /// Its thread `tid`.
    pub(crate) fn find_thread(&self, tid: i32) -> Option<Arc<UserThread>> {
        crate::uthread::find(tid).filter(|t| core::ptr::eq(t.process().as_ref(), self))
    }

    /// A new process running the program at `path` (from the root), with
    /// arguments `argv` and environment `envp`, started by the kernel (no
    /// parent: a session leader, as init is) with the console open on
    /// descriptors 0 to 2; its thread is bound to `cpu` if given.
    pub(crate) fn spawn(
        s: &Sleepable,
        path: &[u8],
        argv: &[&[u8]],
        envp: &[&[u8]],
        cpu: Option<hal::CpuId>,
    ) -> Result<Arc<Self>, Errno> {
        Self::spawn_session(s, path, argv, envp, cpu, None)
    }

    /// As [`Process::spawn`], with `ctty` as the new session's controlling
    /// terminal from the start, as init gives a shell its terminal.
    pub(crate) fn spawn_session(
        s: &Sleepable,
        path: &[u8],
        argv: &[&[u8]],
        envp: &[&[u8]],
        cpu: Option<hal::CpuId>,
        ctty: Option<&crate::tty::Tty>,
    ) -> Result<Arc<Self>, Errno> {
        let root = crate::fs::root();
        let file = crate::fs::namespace().lookup(
            s,
            &vfs::namei::Lookup {
                start: &root,
                root: &root,
                follow: true,
                beneath: false,
                create: false,
                cred: crate::fs::cred(s),
            },
            path,
        )?;
        let space = AddressSpace::new().map_err(|_| Errno::ENOMEM)?;
        let lookup = |p: &[u8]| {
            crate::fs::namespace().lookup(
                s,
                &vfs::namei::Lookup {
                    start: &root,
                    root: &root,
                    follow: true,
                    beneath: false,
                    create: false,
                    cred: crate::fs::cred(s),
                },
                p,
            )
        };
        let _open = crate::exec::check_exec(s, &file)?;
        let image = crate::exec::load(
            s,
            &space,
            &file,
            path,
            argv,
            envp,
            &default_limits(),
            0,
            &lookup,
        )?;
        let p = Self::create(space, image.layout, None, own(crate::fs::console_table()));
        // As `start_init` gets it from `kern_execve`.
        p.execed.store(true, Ordering::Relaxed);
        *p.image.lock() = Image {
            auxv: image.auxv.into(),
            ..Image::new(path, argv)
        };
        *p.text.lock() = core::iter::once(Text::new(&file)?)
            .chain(image.interp)
            .collect();
        if let Some(t) = ctty {
            crate::tty::make_controlling(t, &p);
        }
        let frame = TrapFrame::user(image.entry, image.sp, image.arg);
        p.start(frame, NewThread::first(cpu))?;
        Ok(p)
    }

    /// A process running `space` from machine code the kernel placed there
    /// (tests), started at `entry` with stack `sp`.
    #[cfg_attr(not(feature = "ktest"), allow(dead_code))]
    pub(crate) fn spawn_code(
        space: Arc<AddressSpace>,
        entry: u64,
        sp: u64,
        cpu: Option<hal::CpuId>,
    ) -> Arc<Self> {
        let layout = Layout {
            anon_loc: 64 << 30,
            stack_top: sp,
            ..Layout::default()
        };
        let p = Self::create(space, layout, None, own(crate::fs::console_table()));
        let frame = TrapFrame::user(entry, sp, 0);
        p.start(frame, NewThread::first(cpu))
            .expect("a thread for the test process");
        p
    }

    /// Starts a thread of the process with `frame`'s registers and the
    /// rest as `new` says; it is named after the program. `EAGAIN` when
    /// no tid or kernel thread is to be had.
    pub(crate) fn start(
        self: &Arc<Self>,
        frame: TrapFrame,
        new: NewThread,
    ) -> Result<Arc<UserThread>, Errno> {
        self.start_with(frame, new, |_, _| Ok(()))
    }

    /// [`Process::start`], with `init` given the thread (its tid known)
    /// and its registers first: an error from it is the call's, and the
    /// thread never runs (FreeBSD's `thread_create` initializer).
    pub(crate) fn start_with(
        self: &Arc<Self>,
        mut frame: TrapFrame,
        new: NewThread,
        init: impl FnOnce(&UserThread, &mut TrapFrame) -> Result<(), Errno>,
    ) -> Result<Arc<UserThread>, Errno> {
        let name = self.with_comm(Name::new);
        let t = UserThread::new(self, new.sig, name, new.tls_base, new.rtprio, new.cpus)?;
        // The call that made it returns in it too (`fork_return`), as a
        // copy of the creating thread's `td_sa`.
        UserThread::with_current(|me| {
            t.set_syscall_code(me.syscall_code());
            t.dbg.inherit_call(&me.dbg);
        });
        init(&t, &mut frame)?;
        {
            let mut threads = self.threads.lock();
            threads.push(Arc::clone(&t));
            self.count_threads(&threads);
            if threads.len() > 1 {
                self.had_threads.store(true, Ordering::Relaxed);
            }
        }
        let start = alloc::boxed::Box::new(Start {
            thread: Arc::clone(&t),
            frame,
            tls: new.tls,
            context: new.context,
        });
        let arg = alloc::boxed::Box::into_raw(start) as usize;
        let mut b = sched::Builder::new("user").priority(crate::uthread::priority(new.rtprio));
        b = if new.fork_fpu {
            b.fpu_inherit()
        } else {
            b.fpu()
        };
        if let Some(cpu) = crate::uthread::bound(new.cpus.mask) {
            b = b.bind(cpu);
        }
        match b.spawn_raw(enter, arg) {
            Ok(_) => Ok(t),
            Err(_) => {
                // SAFETY: the thread never started, so `arg` is still ours.
                drop(unsafe { alloc::boxed::Box::from_raw(arg as *mut Start) });
                let mut threads = self.threads.lock();
                threads.retain(|o| !Arc::ptr_eq(o, &t));
                self.count_threads(&threads);
                Err(Errno::EAGAIN)
            }
        }
    }

    /// `fork` (or `vfork`, sharing the address space until the child execs
    /// or exits, the parent sleeping meanwhile): a child running a copy of
    /// this process from `frame`, the caller's system-call frame. Returns
    /// the child's pid.
    pub(crate) fn fork(
        self: &Arc<Self>,
        s: &Sleepable,
        frame: &TrapFrame,
        vfork: bool,
    ) -> Result<i32, Errno> {
        self.fork_with(s, frame, vfork, None, false, false)
            .map(|(pid, _)| pid)
    }

    /// `rfork(RFSPAWN)`, which `posix_spawn` uses: `vfork`, with the
    /// child's caught signals back to their defaults.
    pub(crate) fn spawn_fork(
        self: &Arc<Self>,
        s: &Sleepable,
        frame: &TrapFrame,
    ) -> Result<i32, Errno> {
        self.fork_with(s, frame, true, None, true, false)
            .map(|(pid, _)| pid)
    }

    /// `pdfork`: `fork`, with a process descriptor for the child installed
    /// in this process's table (not the child's). Returns the child's pid
    /// and the descriptor.
    pub(crate) fn pdfork(
        self: &Arc<Self>,
        s: &Sleepable,
        frame: &TrapFrame,
        pdflags: u32,
        limit: usize,
    ) -> Result<(i32, i32), Errno> {
        let (pid, fd) = self.fork_with(s, frame, false, Some((pdflags, limit)), false, false)?;
        Ok((pid, fd.unwrap_or(-1)))
    }

    /// `pdrfork`: [`pdfork`](Self::pdfork) in `rfork`'s forms, `how`
    /// being (`vfork`, caught signals to their defaults, the descriptor
    /// table shared) and `pd` (the `PD_*` flags, the table's limit).
    /// Returns the child's pid and the descriptor.
    pub(crate) fn pdrfork(
        self: &Arc<Self>,
        s: &Sleepable,
        frame: &TrapFrame,
        how: (bool, bool, bool),
        pd: (u32, usize),
    ) -> Result<(i32, i32), Errno> {
        let (vfork, drop_caught, share_files) = how;
        let (pid, fd) = self.fork_with(s, frame, vfork, Some(pd), drop_caught, share_files)?;
        Ok((pid, fd.unwrap_or(-1)))
    }

    fn fork_with(
        self: &Arc<Self>,
        s: &Sleepable,
        frame: &TrapFrame,
        vfork: bool,
        pd: Option<(u32, usize)>,
        drop_caught: bool,
        share_files: bool,
    ) -> Result<(i32, Option<i32>), Errno> {
        // A user's processes, zombies too, are held to `RLIMIT_NPROC`,
        // counted by real user, but not with `PRIV_PROC_LIMIT` (`fork1`).
        // A limit of 0 is none (`chglimit`).
        let max = self.limits.lock()[rlimit::NPROC as usize].rlim_cur;
        if max != RLIM_INFINITY
            && max != 0
            && Self::count_of(self.cred().ruid) as u64 >= max
            && self.priv_check(crate::cred::Priv::ProcLimit).is_err()
        {
            return Err(Errno::EAGAIN);
        }
        let space = if vfork {
            self.space()
        } else {
            self.space().fork(s).map_err(|_| Errno::ENOMEM)?
        };
        let (files, kqueues) = if share_files {
            (Arc::clone(&self.files), Vec::new())
        } else {
            let (t, k) = self.files.lock(s).fork()?;
            (own(t), k)
        };
        let child = Self::create(space, Layout::default(), Some(self), files);
        // `KQUEUE_CPONFORK` kqueues' knotes, for the descriptors the child
        // has (`kqueue_fork_copy`).
        if !kqueues.is_empty() {
            let table = child.files.lock(s);
            for (from, to) in &kqueues {
                from.fork_into(to, &|fd| {
                    i32::try_from(fd).is_ok_and(|fd| table.get(fd).is_ok())
                });
            }
        }
        child.vforked.store(vfork, Ordering::Relaxed);
        // `rfork(RFSPAWN)`: the child catches nothing (`FR2_DROPSIG_CAUGHT`).
        if drop_caught {
            child.signals.lock().exec();
        }
        // The descriptor exists before the child runs, so its exit is a
        // descriptor's from the start.
        let fd = match pd {
            Some((pdflags, limit)) => {
                let cloexec = pdflags & abi::procdesc::PD_CLOEXEC != 0;
                // The parent holds it too, unless told not to (`fork1`).
                let nowaitpid = pdflags & abi::procdesc::PD_NOWAITPID != 0
                    || PDFORK_IMPLICIT_NOWAITPID.load(Ordering::Relaxed);
                child.zref.store(
                    if nowaitpid {
                        zref::PROCDESC
                    } else {
                        zref::PROCDESC | zref::PARENT | zref::NEEDPARENT
                    },
                    Ordering::Release,
                );
                child.pd_files.store(1, Ordering::Relaxed);
                let file = ProcDesc::file(&child, pdflags, true);
                let flags = crate::fs::fdtable::FdFlags {
                    cloexec,
                    clofork: false,
                    resolve_beneath: false,
                };
                let installed = file.and_then(|file| {
                    self.files.lock(s).alloc_with(
                        file,
                        flags,
                        Some(ProcDesc::caps(pdflags)),
                        0,
                        limit,
                    )
                });
                match installed {
                    Ok(fd) => Some(fd),
                    Err(e) => {
                        // The descriptor's file is gone; the child never ran.
                        child.detach();
                        return Err(e);
                    }
                }
            }
            None => None,
        };
        let mut cf = *frame;
        cf.fork_child();
        let (sig, rtprio, cpus) =
            UserThread::with_current(|t| (t.sig.lock().forked(), t.rtprio(), t.affinity()))
                .unwrap_or((
                    ThreadSignals::new(),
                    crate::uthread::NORMAL,
                    crate::uthread::Cpus {
                        mask: u64::MAX,
                        own: false,
                        domain: 0,
                    },
                ));
        let new = NewThread {
            tls: [hal::user::tls(), hal::user::tls2()],
            // The child's FS base is the parent's, but no TLS base is
            // recorded for `AMD64_GET_TLSBASE` (`cpu_fork` clears
            // `PCB_TLSBASE`).
            tls_base: None,
            sig,
            fork_fpu: true,
            cpus,
            rtprio,
            context: None,
        };
        // The child's thread keeps the caller's robust-mutex lists (they
        // are in the copied part of FreeBSD's `struct thread`).
        let robust = UserThread::with_current(|t| *t.umtx().robust.lock()).unwrap_or_default();
        crate::ktrace::fork(self, &child);
        let parent = Arc::clone(self);
        let started = child.start_with(cf, new, |t, _| {
            *t.umtx().robust.lock() = robust;
            crate::ktrace::proc_ctor_of(t);
            crate::ptrace::forked(&parent, &child, t, vfork);
            Ok(())
        });
        if started.is_err() {
            if let Some(fd) = fd {
                let closed = self.files.lock(s).close(fd);
                drop(closed);
            }
            child.detach();
            return Err(Errno::EAGAIN);
        }
        self.last_child.store(child.pid, Ordering::Relaxed);
        crate::event::proc_forked(self, child.pid);
        if vfork {
            // A traced parent waits after its debugger has seen the fork
            // ([`vfork_wait`]).
            match UserThread::current().filter(|_| self.is_traced()) {
                Some(t) => *t.vfork_child.lock() = Some(Arc::clone(&child)),
                None => self
                    .child_wait
                    .wait_until(s, || !child.vforked.load(Ordering::Acquire)),
            }
        }
        Ok((child.pid, fd))
    }

    /// Takes a child that could not start out of the tree.
    fn detach(&self) {
        let mut tree = TREE.lock();
        if let Some(ppid) = tree.parent.remove(&self.pid)
            && let Some(kids) = tree.children.get_mut(&ppid)
        {
            kids.retain(|c| c.pid != self.pid);
        }
        tree.reaped(self.pid);
        self.reaped.store(true, Ordering::Release);
    }

    /// Ends a `vfork` borrow: the parent may run again.
    fn release_parent(&self) {
        if self.vforked.swap(false, Ordering::AcqRel)
            && let Some(parent) = find(self.ppid())
        {
            parent.child_gen.fetch_add(1, Ordering::AcqRel);
            parent.child_wait.wake_all();
        }
    }

    /// Replaces the image with `program` (the current thread
    /// is this process's): a new address space, caught signals reset,
    /// close-on-exec descriptors closed, and `frame` set to start the new
    /// program.
    pub(crate) fn exec(
        &self,
        s: &Sleepable,
        frame: &mut TrapFrame,
        program: Program<'_>,
        argv: &[&[u8]],
        envp: &[&[u8]],
    ) -> Result<(), Errno> {
        let me = UserThread::current().ok_or(Errno::EINVAL)?;
        if self.ktrace.flags() != 0 {
            crate::ktrace::exec_args(s, argv, envp);
        }
        // The other threads wait at the boundary meanwhile (FreeBSD's
        // `pre_execve`); they leave once the new image is in.
        self.single(s, &me, Mode::Boundary)?;
        // From before the credential is worked out until the new one is
        // in, nobody looks into the process or starts to trace it.
        let busy = self.exec_gate.enter(s);
        let image = self.load_image(s, program, argv, envp).and_then(|l| {
            // A set-id program starts with descriptors 0 to 2 open
            // (`fdcheckstd`).
            if l.setid {
                crate::fs::check_std(s, self)?;
            }
            Ok(l)
        });
        let Loaded {
            cred: new_cred,
            setid,
            text,
            file,
            space,
            image,
            path,
            argv,
        } = match image {
            Ok(i) => i,
            Err(e) => {
                drop(busy);
                self.end_single(&me);
                return Err(e);
            }
        };
        let argv: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
        let (path, argv) = (&path[..], &argv[..]);
        let _ = self.single(s, &me, Mode::Exit);
        // Its asynchronous I/O is cancelled or waited for, in the old
        // image's memory (`aio_proc_rundown_exec`).
        crate::aio::rundown(s, self);
        // The old image's robust mutexes go before its memory does.
        crate::umtx::exec(s, &me);
        // No way back from here.
        let old = self.replace_space(Arc::clone(&space));
        // SAFETY: `exec` works on the new space by its `Arc` and holds
        // the old one in `old`; it is in no borrow of the current space.
        unsafe { crate::mm::space::install(Some(space)) };
        if self.vforked.load(Ordering::Acquire) {
            // The old space is the parent's. A child that asked to be
            // traced takes its signals to the debugger from now on
            // (`P_PPTRACE` goes with `P_PPWAIT`).
            self.trace.lock().pptrace = false;
            self.release_parent();
        } else if Arc::strong_count(&old) > 1 {
            // Another CPU still has it loaded: empty it now, so its memory
            // does not wait for that CPU to load another.
            old.clear(s);
        }
        // Dropping the last reference frees the tables and the pages.
        drop(old);
        AddressSpace::reap(s);
        self.signals.lock().exec();
        me.sig.lock().exec();
        let closed = self.files.lock(s).exec();
        crate::fs::closed(s, self.pid, &closed);
        drop(closed);
        *self.image.lock() = Image {
            auxv: image.auxv.into(),
            ..Image::new(path, argv)
        };
        self.execed.store(true, Ordering::Relaxed);
        *self.text.lock() = core::iter::once(text).chain(image.interp).collect();
        // A set-id program taints the process, and is not traced unless
        // its tracer may (`ktrprocexec`); otherwise the taint goes once
        // the effective ids are the real ones again.
        if setid {
            self.sugid.store(true, Ordering::Relaxed);
            crate::ktrace::exec_set_id(self);
        } else {
            let c = self.cred();
            if c.uid == c.ruid && c.gid == c.rgid {
                self.sugid.store(false, Ordering::Relaxed);
            }
        }
        if let Some(c) = new_cred {
            self.set_cred(c);
        }
        let f2 = self.flag2.load(Ordering::Relaxed);
        let mut clear = 0;
        if f2 & p2::NOTRACE_EXEC == 0 {
            clear |= p2::NOTRACE;
        }
        if f2 & p2::STKGAP_DISABLE_EXEC == 0 {
            clear |= p2::STKGAP_DISABLE;
        }
        clear |= p2::MEMBAR_PRIVE | p2::MEMBAR_PRIVE_SYNCORE | p2::MEMBAR_GLOBE;
        self.flag2.fetch_and(!clear, Ordering::Relaxed);
        drop(busy);
        self.exterr.store(0, Ordering::Relaxed);
        crate::event::proc_execed(self);
        if let Some(t) = self.timers.get() {
            t.exec();
        }
        me.set_tls_base(None);
        me.set_name(self.with_comm(Name::new));
        // SAFETY: this thread runs in the new image; the kernel does not
        // use the thread registers.
        unsafe {
            hal::user::set_tls(0);
            hal::user::set_tls2(0);
        }
        // The old image's hardware breakpoints and watchpoints mean nothing in the new one.
        crate::ptrace::clear_dbregs();
        // The new image starts with the initial FP state, as FreeBSD's
        // `exec_setregs` (`fpstate_drop`, `vfp_reset_state`).
        sched::fpu_drop();
        self.layout.set(image.layout);
        *frame = TrapFrame::user(image.entry, image.sp, image.arg);
        drop(file);
        if self.ktrace.flags() & abi::ktrace::KTRFAC_MASK != 0 {
            crate::ktrace::proc_ctor_of(&me);
        }
        crate::ptrace::exec_done(self, &me);
        Ok(())
    }

    /// The program at `path`, loaded into a new address space for `exec`.
    /// A script runs its `#!` interpreter instead (FreeBSD's
    /// `exec_shell_imgact`), with arguments the interpreter, the line's
    /// argument if any, `path`, and `argv` past its first; the
    /// interpreter is then the program (its text, its name), and it may
    /// not be a script itself.
    fn load_image(
        &self,
        s: &Sleepable,
        program: Program<'_>,
        argv: &[&[u8]],
        envp: &[&[u8]],
    ) -> Result<Loaded, Errno> {
        let lookup =
            |p: &[u8]| crate::fs::lookup(s, self, crate::fs::At::Cwd, p, crate::fs::Walk::FOLLOW);
        // A program run from a descriptor goes by its path if it has one
        // to find, and a script's interpreter is handed `/dev/fd/N`
        // (`imgact_shell`).
        let (mut file, mut path, script_name, mut resolved) = match program {
            Program::Path(p) => {
                if crate::ktrace::cap_tracing() {
                    crate::ktrace::capfail(crate::ktrace::CapFail::Namei(p));
                }
                let v = lookup(p)?;
                let full = self.program_path(s, &v, p);
                (v, p.to_vec(), p.to_vec(), full)
            }
            Program::File(v, fd) => {
                let dev_fd = alloc::format!("/dev/fd/{fd}").into_bytes();
                let path = crate::fs::namespace()
                    .path_of(s, &v, &crate::fs::root_of(self))
                    .unwrap_or_else(|_| dev_fd.clone());
                (v, path.clone(), dev_fd, path)
            }
        };
        let mut argv: Vec<Vec<u8>> = argv.iter().map(|a| a.to_vec()).collect();
        let mut opening = crate::exec::check_exec(s, &file)?;
        if let Some(sc) = crate::exec::script(s, &file)? {
            // No interpreter in capability mode (`kern_execve`).
            if self.in_capability_mode() {
                return Err(Errno::ECAPMODE);
            }
            let mut new = alloc::vec![sc.interp.clone()];
            new.extend(sc.arg);
            new.push(script_name);
            new.extend(argv.into_iter().skip(1));
            argv = new;
            if crate::ktrace::cap_tracing() {
                crate::ktrace::capfail(crate::ktrace::CapFail::Namei(&sc.interp));
            }
            drop(opening.take());
            file = lookup(&sc.interp)?;
            opening = crate::exec::check_exec(s, &file)?;
            resolved = self.program_path(s, &file, &sc.interp);
            path = sc.interp;
        }
        // What `AT_EXECPATH` says: an absolute path as given.
        if path.first() != Some(&b'/') {
            path.clone_from(&resolved);
        }
        let (cred, setid) = self.exec_cred(s, &file)?;
        let text = Text::new(&file)?;
        let space = AddressSpace::new().map_err(|_| Errno::ENOMEM)?;
        let limits = *self.limits.lock();
        let args: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
        // A set-id program takes no preferences its caller set (`imgact`).
        if setid {
            self.flag2.fetch_and(
                !(p2::ASLR_ENABLE | p2::ASLR_DISABLE | p2::WXORX_DISABLE | p2::WXORX_ENABLE_EXEC),
                Ordering::Relaxed,
            );
        }
        let flag2 = self.flag2.load(Ordering::Relaxed);
        let image = crate::exec::load(
            s, &space, &file, &path, &args, envp, &limits, flag2, &lookup,
        )?;
        drop(opening);
        Ok(Loaded {
            cred,
            setid,
            text,
            file,
            space,
            image,
            path: resolved,
            argv,
        })
    }

    /// The whole path, from this process's root, of the program `file` that
    /// `path` leads to, for its name and its path (`do_execve` with
    /// `vn_fullpath_hardlink`); `path` itself if it cannot be told.
    fn program_path(&self, s: &Sleepable, file: &Arc<Vnode>, path: &[u8]) -> Vec<u8> {
        // Walking it again would ask whoever serves a remote file system again: there the
        // file's own name does.
        if file.mount().fs().is_remote() {
            return crate::fs::namespace()
                .path_of(s, file, &crate::fs::root_of(self))
                .unwrap_or_else(|_| path.to_vec());
        }
        let found = crate::fs::found_under(s, self, crate::fs::At::Cwd, path);
        let Ok(Some((dir, name))) = found else {
            return path.to_vec();
        };
        let Ok(mut full) = crate::fs::namespace().path_of(s, &dir, &crate::fs::root_of(self))
        else {
            return path.to_vec();
        };
        if full.last() != Some(&b'/') {
            full.push(b'/');
        }
        full.extend_from_slice(&name);
        full
    }

    /// The credential the program `file` runs with (`do_execve`): its
    /// set-uid and set-gid bits make the effective ids its owner's, unless
    /// its mount is `nosuid`, the caller is in capability mode, traced
    /// (whoever by), or it set `PROC_NO_NEW_PRIVS`; the saved ids become the effective ones
    /// either way. `None` if that changes nothing; the flag is whether the
    /// program runs set-id.
    fn exec_cred(&self, s: &Sleepable, file: &Vnode) -> Result<(Option<Ucred>, bool), Errno> {
        use abi::stat::{S_ISGID, S_ISUID};
        let a = file.attr(s)?;
        let old = self.cred();
        let suid = a.mode & S_ISUID != 0;
        let sgid = a.mode & S_ISGID != 0;
        let changing = (suid && old.uid != a.uid) || (sgid && old.gid != a.gid);
        if changing {
            self.pdeathsig.store(0, Ordering::Relaxed);
        }
        let setid = changing
            && !old.in_capability_mode()
            && !self.is_traced()
            && file.mount().flags() & abi::mount::MNT_NOSUID == 0
            && self.flag2.load(Ordering::Relaxed) & p2::NO_NEW_PRIVS == 0;
        let mut c = Ucred::clone(&old);
        if setid {
            if suid {
                c.uid = a.uid;
            }
            if sgid {
                c.gid = a.gid;
            }
        } else if old.svuid == old.uid && old.svgid == old.gid {
            return Ok((None, false));
        }
        c.svuid = c.uid;
        c.svgid = c.gid;
        Ok((Some(c), setid))
    }

    /// What thread `t` must do about suspension now.
    pub(crate) fn suspension(&self, t: &UserThread) -> Suspension {
        if !self.suspending.load(Ordering::Relaxed) && !t.dbg.has(crate::ptrace::tdb::SUSPEND) {
            return Suspension::None;
        }
        let job = self.job.lock();
        if job.single.is_none() && job.stopped == 0 {
            self.suspending.store(false, Ordering::Relaxed);
        }
        match job.single {
            // A thread reporting its exit to its debugger waits for it
            // (`TDB_EXIT` stops even then).
            Some(x)
                if x.by != t.tid()
                    && x.mode == Mode::Exit
                    && job.trace
                    && job.stopped != 0
                    && t.dbg.has(crate::ptrace::tdb::EXIT) =>
            {
                Suspension::Stop
            }
            Some(x) if x.by != t.tid() => Suspension::Single(x.mode),
            _ if job.stopped != 0 => Suspension::Stop,
            // Held by its debugger (`PT_SUSPEND`).
            _ if self.is_traced() && t.dbg.has(crate::ptrace::tdb::SUSPEND) => Suspension::Stop,
            _ => Suspension::None,
        }
    }

    /// Parks the current thread `t` until the stop or single-threading
    /// that asked for it is over, or turns into one it must leave for.
    pub(crate) fn park(&self, s: &Sleepable, t: &UserThread) {
        self.park_until(s, t, || false);
    }

    /// [`park`](Self::park), or until `early` holds (a stopped thread's
    /// debugger has a request for it).
    pub(crate) fn park_until(&self, s: &Sleepable, t: &UserThread, early: impl Fn() -> bool) {
        self.job.lock().parked += 1;
        self.suspension_changed();
        self.stop_wait.wait_until(s, || {
            early()
                || matches!(
                    self.suspension(t),
                    Suspension::None | Suspension::Single(Mode::Exit)
                )
        });
        self.job.lock().parked -= 1;
    }

    /// After a thread parked or left: a stop every thread has reached is
    /// reported to the parent (once; FreeBSD's `thread_stopped`), and a
    /// single-threading thread looks again.
    fn suspension_changed(&self) {
        let (told, single) = {
            let mut job = self.job.lock();
            let n = self.threads.lock().len();
            let tell = job.stopped != 0 && !job.stop_told && job.parked >= n;
            if tell {
                job.stop_told = true;
            }
            (
                tell.then_some((job.stopped, job.trace)),
                job.single.is_some(),
            )
        };
        if let Some((sig, trace)) = told {
            // A traced process's stops are its debugger's (`CLD_TRAPPED`).
            let code = if trace || self.is_traced() {
                abi::signal::code::CLD_TRAPPED
            } else {
                abi::signal::code::CLD_STOPPED
            };
            crate::signal::notify_parent(self, code, sig.cast_signed());
        }
        if single {
            self.single_wait.wake_all();
        }
    }

    /// Marks a stop for the debugger with `sig` (`P_STOPPED_TRACE`), its
    /// tracing locked; [`Self::tell_trace_stop`] follows, with nothing
    /// locked.
    pub(crate) fn set_trace_stop(&self, sig: u32) {
        let mut job = self.job.lock();
        self.suspending.store(true, Ordering::Relaxed);
        job.stopped = sig;
        job.trace = true;
        job.stop_report = true;
        job.cont_report = false;
        job.stop_told = false;
    }

    /// Tells every thread but `t` (the reporting one, which parks itself)
    /// to park for a debugger's stop. With no thread reporting (an
    /// attach), every thread parks; asleep, in place.
    pub(crate) fn tell_trace_stop(&self, t: Option<&UserThread>) {
        self.each_thread(|o| {
            if t.is_none_or(|t| o.tid() != t.tid()) {
                o.interrupt(crate::signal::AST_SUSPEND);
            }
            true
        });
        // Every thread may be parked already (asleep, then stopped).
        self.suspension_changed();
    }

    /// A stopped thread ran for its debugger and stops again: the stop is
    /// reported again once every thread is stopped (`thread_stopped`).
    pub(crate) fn rearm_stop(&self) {
        let mut job = self.job.lock();
        if job.stopped != 0 {
            job.stop_told = false;
            job.stop_report = true;
        }
    }

    /// Tells the parent the process goes on (`childproc_continued`).
    pub(crate) fn report_continued(&self) {
        self.job.lock().cont_report = true;
        crate::signal::notify_parent(
            self,
            abi::signal::code::CLD_CONTINUED,
            abi::signal::SIGCONT.cast_signed(),
        );
    }

    /// Ends any stop (`ptrace_unsuspend`): every thread goes on, those
    /// its debugger holds excepted.
    pub(crate) fn end_stop(&self) {
        {
            let mut job = self.job.lock();
            job.stopped = 0;
            job.trace = false;
            job.stop_report = false;
            job.stop_told = false;
        }
        self.stop_wait.wake_all();
    }

    /// Starts a stop for `sig` (the caller then parks): every other thread
    /// is told to park too.
    pub(crate) fn begin_stop(&self, t: &UserThread, sig: u32) {
        {
            let mut job = self.job.lock();
            self.suspending.store(true, Ordering::Relaxed);
            job.stopped = sig;
            job.stop_report = true;
            job.cont_report = false;
            job.stop_told = false;
        }
        self.each_thread(|o| {
            if o.tid() != t.tid() {
                o.interrupt(crate::signal::AST_SUSPEND);
            }
            true
        });
    }

    /// Makes the current thread `t` the process's only running one
    /// (FreeBSD's `thread_single`): the others leave (`Exit`), or park at
    /// the boundary (`Boundary`) until [`Process::end_single`]. A thread
    /// already alone in `Boundary` may move to `Exit`. `ERESTART` if
    /// another thread is single-threading: the caller goes back to the
    /// boundary, where it parks or leaves.
    pub(crate) fn single(&self, s: &Sleepable, t: &UserThread, mode: Mode) -> Result<(), Errno> {
        {
            let mut job = self.job.lock();
            if self.threads.lock().len() == 1 && job.single.is_none() {
                return Ok(());
            }
            match &mut job.single {
                Some(x) if x.by != t.tid() => return Err(Errno::ERESTART),
                Some(x) => x.mode = mode,
                None => {
                    self.suspending.store(true, Ordering::Relaxed);
                    job.single = Some(Single { by: t.tid(), mode });
                }
            }
        }
        // Parked threads look again (to leave, for `Exit`); the others
        // come to the boundary.
        self.stop_wait.wake_all();
        self.each_thread(|o| {
            if o.tid() != t.tid() {
                o.interrupt(crate::signal::AST_SUSPEND);
            }
            true
        });
        // Waiting, it counts as stopped, as FreeBSD's suspends itself in
        // `thread_single`: a debugger's stop of the others is complete.
        self.job.lock().parked += 1;
        self.suspension_changed();
        self.single_wait.wait_until(s, || {
            let parked = self.job.lock().parked;
            let n = self.threads.lock().len();
            match mode {
                Mode::Exit => n == 1,
                Mode::Boundary => parked >= n,
            }
        });
        self.job.lock().parked -= 1;
        if mode == Mode::Exit {
            // Alone for good: nothing is left to hold back.
            self.job.lock().single = None;
        }
        Ok(())
    }

    /// Ends `t`'s single-threading: parked threads go on.
    pub(crate) fn end_single(&self, t: &UserThread) {
        {
            let mut job = self.job.lock();
            if job.single.is_some_and(|x| x.by == t.tid()) {
                job.single = None;
            }
        }
        self.stop_wait.wake_all();
    }

    /// Takes thread `t` out of the process unless it is the last one
    /// (`thr_exit`'s test, made with the list locked so two threads
    /// leaving at once cannot both pass it). Returns whether it was taken.
    pub(crate) fn remove_thread(&self, t: &UserThread, unless_last: bool) -> bool {
        let mut threads = self.threads.lock();
        if unless_last && threads.len() <= 1 {
            return false;
        }
        threads.retain(|o| o.tid() != t.tid());
        self.count_threads(&threads);
        true
    }

    /// Ends the current thread `t`, already out of the process's list
    /// ([`Process::remove_thread`]): its signals go, and whoever waits on
    /// the thread count looks again. Takes the caller's references:
    /// nothing on a stack that never unwinds may keep them.
    pub(crate) fn thread_exit(t: Arc<UserThread>) -> ! {
        let p = Arc::clone(t.process());
        p.bank_current_usage();
        crate::signal::thread_gone(&t);
        t.set_sched(None);
        drop(t);
        p.suspension_changed();
        drop(p);
        // SAFETY: no value is set, and no borrow of the old one is live
        // here.
        drop(unsafe { sched::set_owner(None) });
        sched::exit()
    }

    /// Ends the process as `how` says (the caller's thread then exits):
    /// the memory goes now, the children go to init, and the parent gets
    /// `SIGCHLD` (or, if it keeps no zombies, this process's reaper gets
    /// the zombie and the signal).
    pub(crate) fn exit(&self, s: &Sleepable, how: Exit) {
        // A vfork parent waits on until this is a zombie (below): the real
        // one, whoever traces this.
        let vforked = self.vforked.load(Ordering::Acquire);
        let vfork_parent = if vforked { find(self.ppid()) } else { None };
        // No debugger stops it any more (`P_TRACED` cleared); one that
        // took it still reaps it first (`p_oppid` stays).
        if self.is_traced() {
            self.traced.store(false, Ordering::Release);
        }
        // Its asynchronous I/O is cancelled or waited for while its
        // memory is still there (`aio_proc_rundown`).
        crate::aio::rundown(s, self);
        // Its semaphore adjustments are undone (`semexit`).
        crate::sysv::sem_exited(self.pid);
        // This CPU lets go of the space too (others it ran on hold it
        // until they load another).
        // SAFETY: the exiting thread's last steps, in no borrow of the
        // space (the process holds its own reference until it is reaped
        // or replaced).
        unsafe { crate::mm::space::install(None) };
        space::unload();
        // The process keeps an empty space; the old one goes now. Dropping
        // its last reference frees the tables and pages at once; if some
        // other CPU still has it loaded, it is emptied first so the memory
        // does not wait for that CPU. (The parent's, after a vfork, stays.)
        match AddressSpace::new() {
            Ok(empty) => {
                let old = self.replace_space(empty);
                if !vforked && Arc::strong_count(&old) > 1 {
                    old.clear(s);
                }
                drop(old);
            }
            Err(_) if !vforked => self.space().clear(s),
            Err(_) => {}
        }
        AddressSpace::reap(s);
        // The program may be written again.
        drop(core::mem::take(&mut *self.text.lock()));
        // Descriptors close before the parent hears: a pipe's reader sees
        // the end first.
        // A table another process shares stays theirs (`fdescfree`).
        let closed = if Arc::strong_count(&self.files) == 1 {
            self.files.lock(s).take_all()
        } else {
            Vec::new()
        };
        crate::fs::closed(s, self.pid, &closed);
        drop(closed);
        // Its working and root directories go too, before the parent can
        // wait (`pdescfree` in `exit1`): a zombie, or a process whose
        // last thread is still being torn down, keeps no mount busy. The
        // system's root stands in for the working directory.
        let root = self.root.set(None);
        drop(root);
        let cwd = core::mem::replace(&mut *self.cwd.lock(), crate::fs::root().use_ref());
        drop(cwd);
        crate::ktrace::exit(s);
        if self.pid == self.sid() {
            crate::tty::session_ended(s, self.pid);
        }
        // Its last thread holds the process (through its owner) and the
        // process holds it; this breaks the cycle.
        if let Some(t) = UserThread::current().filter(|t| core::ptr::eq(t.process().as_ref(), self))
        {
            // Its time so far counts, as any thread's that leaves does
            // (`thread_exit`), for `wait`'s usage and the parent's.
            self.bank_current_usage();
            t.set_sched(None);
        }
        let gone = {
            let mut threads = self.threads.lock();
            let gone = core::mem::take(&mut *threads);
            self.count_threads(&threads);
            gone
        };
        drop(gone);
        // The groups this exit may orphan (its own, its children's):
        // those not orphaned yet.
        let groups: Vec<i32> = {
            let tree = TREE.lock();
            let mut g: Vec<i32> = tree
                .children
                .get(&self.pid)
                .map(|kids| kids.iter().map(|c| c.pgid()).collect())
                .unwrap_or_default();
            g.push(self.pgid());
            g.sort_unstable();
            g.dedup();
            g
        };
        let groups: Vec<i32> = groups.into_iter().filter(|&g| !pgrp_orphaned(g)).collect();
        // Its timers go (`itimers_exit`, and the real one's callout).
        if let Some(t) = self.timers.get() {
            t.exit();
        }
        self.status.store(how.status(), Ordering::Relaxed);
        // Release: the status is visible to whoever sees `exited`.
        self.exited.store(true, Ordering::Release);
        // Its jail may end with it (`prison_proc_free`).
        crate::prison::proc_left(&self.cred());
        crate::event::proc_exited(self);
        // Reapers told of zombies they inherit, and children told their
        // parent died (`p_pdeathsig`), once the tree is unlocked.
        let mut reaper_told: Vec<(Arc<Self>, Arc<Self>)> = Vec::new();
        let mut death_signals: Vec<(Arc<Self>, u32)> = Vec::new();
        // Processes this one traced, to let go once the tree is unlocked.
        let mut untraced: Vec<Arc<Self>> = Vec::new();
        // Whether init has a child it did not have before.
        let mut init_news = false;
        // The parent that does not want this zombie, if so.
        let mut spurned: Option<Arc<Self>> = None;
        let told = {
            // Whether its parent keeps zombies is asked without the tree
            // locked; one that has gone meanwhile, its children with a new
            // parent, is not the one to ask.
            let (parent, reaps_nothing, mut tree) = loop {
                let ppid = TREE.lock().parent.get(&self.pid).copied();
                let parent = ppid.and_then(find);
                let reaps_nothing = parent
                    .as_ref()
                    .is_some_and(|p| crate::signal::parent_reaps_nothing(p));
                let tree = TREE.lock();
                if tree.parent.get(&self.pid).copied() == ppid {
                    break (parent, reaps_nothing, tree);
                }
            };
            self.zombie.store(true, Ordering::Release);
            // Its parent is told, unless only a process descriptor holds
            // it (`PD_NOWAITPID`: no SIGCHLD, and no reaper takes it;
            // `procdesc_exit`).
            let told = !self.described() || self.waitable();
            let reaps_nothing = reaps_nothing && told;
            let init = (self.pid != INIT).then(|| find(INIT)).flatten();
            // Each child goes to its reaper (init unless one took the
            // role); those this process reaps for stay until it is
            // reaped itself.
            // Children this process traced go back to their real parents
            // (or their reapers), untraced; those a debugger took from it
            // now answer to their reapers (`exit1`).
            if let Some(taken) = tree.orphans.remove(&self.pid) {
                for pid in taken {
                    if let Some(q) = find(pid) {
                        q.trace.lock().oppid = tree.reaper_of(pid);
                        let pdeathsig = q.pdeathsig.load(Ordering::Relaxed);
                        if pdeathsig != 0 {
                            death_signals.push((q, pdeathsig));
                        }
                    }
                }
            }
            if let Some(orphans) = tree.children.remove(&self.pid) {
                init_news = !orphans.is_empty();
                for o in orphans {
                    if o.is_traced() {
                        let to = real_parent(&tree, &o);
                        let to = if to == self.pid {
                            tree.reaper_of(o.pid)
                        } else {
                            to
                        };
                        o.clear_traced();
                        {
                            let mut tr = o.trace.lock();
                            tr.oppid = 0;
                            tr.events = 0;
                            tr.first_stop = false;
                        }
                        tree.reparent(&o, to);
                        untraced.push(o);
                        continue;
                    }
                    let r = tree.reaper_of(o.pid);
                    let pdeathsig = o.pdeathsig.load(Ordering::Relaxed);
                    let zombie = o.zombie.load(Ordering::Acquire);
                    if r == self.pid {
                        tree.children
                            .entry(self.pid)
                            .or_default()
                            .push(Arc::clone(&o));
                    } else if let Some(rp) = find(r).filter(|_| r != INIT || init.is_some()) {
                        tree.reparent(&o, rp.pid);
                        if zombie {
                            reaper_told.push((rp, Arc::clone(&o)));
                        }
                    } else {
                        tree.parent.remove(&o.pid);
                    }
                    if !zombie && pdeathsig != 0 {
                        death_signals.push((o, pdeathsig));
                    }
                }
            }
            if reaps_nothing && let Some(parent) = parent {
                // `PS_NOCLDWAIT`: its reaper collects this one.
                match (find(tree.reaper_of(self.pid)), find(self.pid)) {
                    (Some(r), Some(me)) => {
                        if r.pid != parent.pid {
                            // Its real parent too, if it was traced
                            // (`proc_reparent`'s `set_oppid`).
                            let mut tr = me.trace.lock();
                            if tr.oppid != 0 {
                                tr.oppid = r.pid;
                            }
                            drop(tr);
                            tree.reparent(&me, r.pid);
                        }
                    }
                    // No init (the kernel's tests).
                    _ => {
                        if let Some(kids) = tree.children.get_mut(&parent.pid) {
                            kids.retain(|c| c.pid != self.pid);
                        }
                        tree.parent.remove(&self.pid);
                    }
                }
                spurned = Some(parent);
            }
            told
        };
        crate::event::procdesc_exited(self);
        // Only with news: init's own child would otherwise end its wait
        // before its `SIGCHLD` does.
        if init_news && let Some(init) = find(INIT) {
            init.child_changed();
        }
        // A process it traced forgets its debugger, and is killed
        // (`kern.kill_on_debugger_exit`), or else goes on if stopped,
        // the stop's `SIGTRAP` gone.
        for q in untraced {
            crate::ptrace::forget(&q);
            if crate::ptrace::KILL_ON_DEBUGGER_EXIT.load(Ordering::Relaxed) {
                q.job.lock().trace = false;
                let _ = crate::signal::post(
                    &q,
                    crate::signal::user_info(abi::signal::SIGKILL, 0, abi::signal::code::SI_KERNEL),
                );
            } else if q.job.lock().stopped != 0 {
                crate::signal::discard_process(&q, abi::signal::SIGTRAP);
                q.end_stop();
            }
        }
        // Each with the zombie's own exit, as its parent would have been
        // (`childproc_exited` as `proc_reparent` hands it over).
        for (r, z) in reaper_told {
            crate::signal::notify_exit(&r, &z);
        }
        for (c, sig) in death_signals {
            let _ = crate::signal::post(
                &c,
                crate::signal::user_info(sig, 0, abi::signal::code::SI_KERNEL),
            );
        }
        // A group this exit orphaned, with stopped members, is told to
        // hang up and continue: nothing could ever continue it otherwise
        // (FreeBSD's `orphanpg`).
        for g in groups {
            let stopped = all()
                .iter()
                .any(|p| p.pgid() == g && p.job.lock().stopped != 0);
            if stopped && pgrp_orphaned(g) {
                crate::signal::post_group(g, abi::signal::SIGHUP);
                crate::signal::post_group(g, abi::signal::SIGCONT);
            }
        }
        // Whoever is its parent by now: `SIGCHLD` first, then `wait` finds
        // it. The parent is looked up again for the wakeup: one it was
        // handed to before `collectable` was set looked too early.
        if told && let Some(parent) = self.parent() {
            crate::signal::post_exit(&parent, self);
        }
        self.collectable.store(true, Ordering::Release);
        // The vfork parent goes on once this can be collected, as FreeBSD's
        // wakes it under its lock with the state set: a `waitpid` with
        // `WNOHANG` right after finds it (`posix_spawn` reaps a child that
        // failed so).
        if vforked
            && self.vforked.swap(false, Ordering::AcqRel)
            && let Some(p) = vfork_parent
        {
            p.child_changed();
        }
        if let Some(parent) = self.parent() {
            parent.child_changed();
        }
        if let Some(parent) = spurned {
            parent.child_changed();
        }
        self.waiters.wake_all();
    }

    /// Ends the current thread's process as `how` says, and the thread with
    /// it; first every other thread leaves (FreeBSD's `exit1`). Callers
    /// hold no references: nothing on a stack that never unwinds may keep
    /// them.
    pub(crate) fn exit_current(s: &Sleepable, how: Exit) -> ! {
        // An exit its debugger made before this one came is the outcome.
        let how = crate::ptrace::exit_asked().map_or(how, Exit::Code);
        UserThread::with_current(crate::ptrace::request_over);
        loop {
            let alone = UserThread::with_current(|t| t.process().single(s, t, Mode::Exit));
            match alone {
                Some(Err(_)) => crate::signal::suspend_check(s),
                _ => break,
            }
        }
        // Alone now: its robust mutexes go as at any thread's exit
        // (`exit_onexit`).
        UserThread::with_current(|t| crate::umtx::thread_exit(s, t));
        if let Some(p) = Self::current() {
            p.exit(s, how);
        }
        // SAFETY: no value is set, and no borrow of the old one is live
        // here.
        drop(unsafe { sched::set_owner(None) });
        sched::exit()
    }

    /// Waits for the process to exit (kernel code); returns how it ended.
    pub(crate) fn wait(&self, s: &Sleepable) -> Exit {
        self.waiters
            .wait_until(s, || self.exited.load(Ordering::Acquire));
        self.how_ended()
    }

    /// The parent, if it is still around.
    pub(crate) fn parent(&self) -> Option<Arc<Self>> {
        let ppid = TREE.lock().parent.get(&self.pid).copied()?;
        find(ppid)
    }

    /// A child exited, stopped, or continued: wakes `wait4`.
    pub(crate) fn child_changed(&self) {
        self.child_gen.fetch_add(1, Ordering::AcqRel);
        self.child_wait.wake_all();
    }

    /// Whether it is stopped, by a signal or for its debugger
    /// (`P_STOPPED_SIG | P_STOPPED_TRACE`).
    pub(crate) fn is_stopped(&self) -> bool {
        let job = self.job.lock();
        job.stopped != 0 || job.trace
    }

    /// Wakes `pdwait` sleepers on its process descriptor.
    pub(crate) fn pd_changed(&self) {
        self.pd_gen.fetch_add(1, Ordering::AcqRel);
        self.pd_wait.wake_all();
    }

    /// `pdwait` (`kern_pdwait`) by this process for `target`, which it
    /// holds a descriptor for: the exit kept for it, else a stop or
    /// continue to report, else (but with `WNOHANG`) a sleep on the
    /// target's descriptor. It reaps nothing.
    pub(crate) fn pdwait(
        &self,
        s: &Sleepable,
        target: &Arc<Self>,
        options: u32,
    ) -> Result<Option<Waited>, Errno> {
        loop {
            let generation = target.pd_gen.load(Ordering::Acquire);
            if target.is_zombie() {
                return if options & WEXITED == 0 {
                    Err(Errno::ESRCH)
                } else {
                    Ok(Some(target.exit_waited()))
                };
            }
            // `p_canwait`.
            self.cred().prison_check(&target.cred())?;
            let w = {
                let _tree = TREE.lock();
                target.alive_report(options)
            };
            if let Some(w) = w {
                if options & WNOWAIT == 0
                    && crate::signal::WAIT_DEQUEUE_SIGCHLD.load(Ordering::Relaxed)
                    && let Some(parent) = target.parent()
                {
                    crate::signal::dequeue_child(&parent, w.pid);
                }
                return Ok(Some(w));
            }
            if options & WNOHANG != 0 {
                return Ok(None);
            }
            let _w = sched::wait_message("pdwait");
            crate::signal::sleep(
                s,
                &target.pd_wait,
                || target.pd_gen.load(Ordering::Acquire) != generation,
                None,
            )?;
        }
    }

    /// A stop or continue of this live process to report to a wait with
    /// `options` (`wait6_check_alive`), cleared unless `WNOWAIT`; the
    /// tree is locked.
    fn alive_report(&self, options: u32) -> Option<Waited> {
        let mut job = self.job.lock();
        // A traced process's stop, once every thread is stopped
        // (`WTRAPPED`).
        if options & WTRAPPED != 0
            && self.is_traced()
            && job.stopped != 0
            && job.stop_told
            && job.stop_report
        {
            if options & WNOWAIT == 0 {
                job.stop_report = false;
            }
            return Some(Waited {
                trapped: true,
                ..Waited::new(self.pid, (job.stopped.cast_signed() << 8) | 0o177)
            });
        }
        if options & WUNTRACED != 0 && job.stopped != 0 && job.stop_report {
            if options & WNOWAIT == 0 {
                job.stop_report = false;
            }
            // WIFSTOPPED: the signal, then 0177.
            return Some(Waited::new(
                self.pid,
                (job.stopped.cast_signed() << 8) | 0o177,
            ));
        }
        if options & WCONTINUED != 0 && job.cont_report {
            if options & WNOWAIT == 0 {
                job.cont_report = false;
            }
            // WIFCONTINUED: SIGCONT's number.
            return Some(Waited::new(self.pid, abi::signal::SIGCONT.cast_signed()));
        }
        None
    }

    /// Where exec put the randomized parts of the image.
    pub(crate) fn layout(&self) -> Layout {
        self.layout.get()
    }

    /// Ends a stop (for `SIGCONT`, reported to `wait4(WCONTINUED)` if
    /// `report`). Returns whether the process was stopped.
    pub(crate) fn resume(&self, report: bool) -> bool {
        {
            let mut job = self.job.lock();
            if job.stopped == 0 {
                return false;
            }
            job.stopped = 0;
            job.stop_report = false;
            job.cont_report = report;
        }
        self.stop_wait.wake_all();
        true
    }

    /// `wait4`'s search: a child that exited (or, as `options` asks,
    /// stopped or continued), among those `among` selects, with its status.
    /// Without `WEXITED`, one that exited is not a child to wait for.
    /// `Ok(None)` with `WNOHANG` when none has. Interrupted by a signal:
    /// `EINTR` or `ERESTART`. With `WTRAPPED`, a traced child's stop for
    /// this debugger too ([`Waited::trapped`]).
    pub(crate) fn wait_child(
        &self,
        s: &Sleepable,
        among: Among,
        options: u32,
    ) -> Result<Option<Waited>, Errno> {
        // `p_canwait` (`proc_to_reap`): a child in a jail the waiter's
        // does not hold is not among its children here (it attached to
        // another jail than its parent did: the wait is `ECHILD`).
        let me = self.cred();
        let selects = |c: &Process| {
            among.selects(c)
                // Only a child its parent holds (not one a process
                // descriptor alone does), unless this is its debugger
                // (`proc_to_reap`).
                && (c.waitable() || c.is_traced())
                && me.prison_check(&c.cred()).is_ok()
                && (options & WEXITED != 0 || !c.collectable.load(Ordering::Acquire))
        };
        loop {
            let generation = self.child_gen.load(Ordering::Acquire);
            {
                let mut tree = TREE.lock();
                let kids = tree.children.entry(self.pid).or_default();
                if !kids.iter().any(|c| selects(c)) {
                    // Its children a debugger took are still waited for
                    // (`p_orphans`).
                    let orphaned = tree.orphans.get(&self.pid).is_some_and(|o| {
                        o.iter().any(|&pid| find(pid).is_some_and(|c| selects(&c)))
                    });
                    if !orphaned {
                        return Err(Errno::ECHILD);
                    }
                } else if let Some(i) = kids
                    .iter()
                    .position(|c| selects(c) && c.collectable.load(Ordering::Acquire))
                {
                    let c = Arc::clone(&kids[i]);
                    let status = c.status.load(Ordering::Relaxed);
                    if options & WNOWAIT == 0 {
                        // A process descriptor still holds it: only the
                        // status, and it stays here (`proc_reap`).
                        if !c.unref(zref::PARENT) {
                            return Ok(Some(Waited::exited(&c, status)));
                        }
                        // A child the debugger took goes back to its real
                        // parent, which waits for it in turn unless it
                        // gave it up (`PD_NOWAITPID`: no `NEEDPARENT`).
                        let oppid = c.trace.lock().oppid;
                        if oppid != 0 && oppid != self.pid {
                            let to = real_parent(&tree, &c);
                            c.trace.lock().oppid = 0;
                            tree.reparent(&c, to);
                            drop(tree);
                            // Its `SIGCHLD` goes with it (`sigqueue_take`).
                            crate::signal::dequeue_child(self, c.pid);
                            if let Some(rp) = find(to) {
                                crate::signal::notify_exit(&rp, &c);
                            }
                            return Ok(Some(Waited::exited(&c, status)));
                        }
                        kids.remove(i);
                        tree.parent.remove(&c.pid);
                        tree.clear_orphan(c.pid);
                        tree.reaped(c.pid);
                        drop(tree);
                        crate::signal::dequeue_child(self, c.pid);
                        let w = Waited::exited(&c, status);
                        crate::kinfo::reaped(self, &c);
                        crate::event::proc_reaped(&c);
                        return Ok(Some(w));
                    }
                    return Ok(Some(Waited::exited(&c, status)));
                }
                let kids = tree.children.entry(self.pid).or_default();
                let alive = kids
                    .iter()
                    .filter(|c| selects(c))
                    .find_map(|c| c.alive_report(options));
                if let Some(w) = alive {
                    drop(tree);
                    // The child's `SIGCHLD` for what was just reported goes
                    // too (`report_alive_proc`, `kern.wait_dequeue_sigchld`).
                    if options & WNOWAIT == 0
                        && crate::signal::WAIT_DEQUEUE_SIGCHLD.load(Ordering::Relaxed)
                    {
                        crate::signal::dequeue_child(self, w.pid);
                    }
                    return Ok(Some(w));
                }
            }
            if options & WNOHANG != 0 {
                return Ok(None);
            }
            let _w = sched::wait_message("wait");
            crate::signal::sleep(
                s,
                &self.child_wait,
                || self.child_gen.load(Ordering::Acquire) != generation,
                None,
            )?;
        }
    }

    /// Makes this process the leader of a new session and group
    /// (`setsid`); fails for a group leader.
    pub(crate) fn setsid(&self) -> Result<i32, Errno> {
        let leads = self.pgid() == self.pid || all().iter().any(|p| p.pgid() == self.pid);
        if leads {
            return Err(Errno::EPERM);
        }
        self.pgid.store(self.pid, Ordering::Relaxed);
        self.sid.store(self.pid, Ordering::Relaxed);
        // A new session starts with its leader's login name (FreeBSD's
        // `enterpgrp` copies `s_login`).
        let login = self.login();
        *self.session.lock() = Arc::new(Session {
            login: SpinLock::new(login),
        });
        Ok(self.pid)
    }

    /// Moves `pid` (this process, or one that descends from it and has not
    /// called `execve`) to group `pgid` in this session (`setpgid`).
    pub(crate) fn setpgid(&self, pid: i32, pgid: i32) -> Result<(), Errno> {
        if pgid < 0 {
            return Err(Errno::EINVAL);
        }
        let target = if pid == 0 || pid == self.pid {
            find(self.pid).ok_or(Errno::ESRCH)?
        } else {
            let target = find(pid).ok_or(Errno::ESRCH)?;
            let below = inferior(&TREE.lock(), &target, self.pid);
            if !below {
                return Err(Errno::ESRCH);
            }
            self.can_see(&target)?;
            if target.sid() != self.sid() {
                return Err(Errno::EPERM);
            }
            if target.execed() {
                return Err(Errno::EACCES);
            }
            target
        };
        if target.pid == target.sid() {
            return Err(Errno::EPERM);
        }
        let pgid = if pgid == 0 { target.pid } else { pgid };
        if pgid != target.pid {
            // Joining a group: it must exist in this session.
            let exists = all()
                .iter()
                .any(|p| p.pgid() == pgid && p.sid() == self.sid());
            if !exists {
                return Err(Errno::EPERM);
            }
        }
        target.pgid.store(pgid, Ordering::Relaxed);
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // See `all`: nothing holds the table's lock while a reference
        // drops.
        PROCS.lock().remove(&self.pid);
    }
}

/// A process descriptor (`pdfork`, `pdopenpid`): the file behind the
/// descriptor. Dropping it is closing the last descriptor of this file;
/// the process may have others.
pub(crate) struct ProcDesc {
    process: Arc<Process>,
    /// Its closing sends no `SIGKILL`: opened with `PD_DAEMON`, or never
    /// handed out (`F_PD_NOKILL`).
    nokill: AtomicBool,
    /// It was never handed out (`F_PD_NOFINSTALL`): its closing leaves the
    /// process where it is.
    uninstalled: AtomicBool,
    /// It is one of the process's descriptors (`pd_fpcount`); one made but
    /// refused before it was counted does nothing as it goes.
    counted: AtomicBool,
}

impl ProcDesc {
    pub(crate) fn process(&self) -> &Arc<Process> {
        &self.process
    }

    /// A file for `p`, opened with `PD_*` flags `pdflags` (`procdesc_finit`).
    fn file(
        p: &Arc<Process>,
        pdflags: u32,
        counted: bool,
    ) -> Result<Arc<crate::fs::file::File>, Errno> {
        crate::fs::file::File::new(
            crate::fs::file::FileKind::Process(ProcDesc {
                process: Arc::clone(p),
                nokill: AtomicBool::new(pdflags & abi::procdesc::PD_DAEMON != 0),
                uninstalled: AtomicBool::new(false),
                counted: AtomicBool::new(counted),
            }),
            abi::fcntl::FREAD | abi::fcntl::FWRITE,
        )
    }

    /// Its descriptor's rights: all, but `CAP_PTRACE` only with
    /// `PD_PTRACE_CAP` (`fork1`, `kern_pdopenpid`).
    fn caps(pdflags: u32) -> crate::fs::fdtable::FileCaps {
        let mut caps = crate::fs::fdtable::FileCaps::all();
        if pdflags & abi::procdesc::PD_PTRACE_CAP == 0 {
            caps.rights = caps.rights.without(abi::capsicum::CAP_PTRACE);
        }
        caps
    }

    /// `pdopenpid(pid, flags)`: a descriptor for process `pid` in `me`'s
    /// table, for whoever may debug it. One that is exiting is `EBUSY`. In
    /// capability mode only a parent or debugger may, and any refusal
    /// there is `ECAPMODE` (`kern_pdopenpid`, `p_canopen`).
    pub(crate) fn open(
        me: &Arc<Process>,
        s: &Sleepable,
        pid: i32,
        pdflags: u32,
        limit: usize,
    ) -> Result<i32, Errno> {
        let capmode = me.in_capability_mode();
        let file = Self::opened(me, pid, pdflags, capmode)
            .map_err(|e| if capmode { Errno::ECAPMODE } else { e })?;
        let flags = crate::fs::fdtable::FdFlags {
            cloexec: pdflags & abi::procdesc::PD_CLOEXEC != 0,
            clofork: false,
            resolve_beneath: false,
        };
        let kept = Arc::clone(&file);
        let installed =
            me.files
                .lock(s)
                .alloc_with(file, flags, Some(Self::caps(pdflags)), 0, limit);
        if installed.is_err()
            && let crate::fs::file::FileKind::Process(pd) = kept.kind()
        {
            // Not handed out: its closing neither kills the process nor
            // moves it.
            pd.nokill.store(true, Ordering::Relaxed);
            pd.uninstalled.store(true, Ordering::Relaxed);
        }
        installed
    }

    /// The file `pdopenpid` installs (`pdopenpid1`).
    fn opened(
        me: &Arc<Process>,
        pid: i32,
        pdflags: u32,
        capmode: bool,
    ) -> Result<Arc<crate::fs::file::File>, Errno> {
        // `pget(PGET_NOTID | PGET_CANDEBUG)`.
        if pid > PID_MAX {
            return Err(Errno::ESRCH);
        }
        let p = if pid == me.pid {
            Arc::clone(me)
        } else {
            find(pid).ok_or(Errno::ESRCH)?
        };
        me.can_debug(&p)?;
        // Made before the tree is locked, which its going takes; it counts
        // once the checks pass.
        let file = Self::file(&p, pdflags, false)?;
        let tree = TREE.lock();
        if p.has_exited() || p.is_zombie() || p.reaped.load(Ordering::Acquire) {
            return Err(Errno::EBUSY);
        }
        // `p_canopen`: in capability mode, its parent or its debugger.
        if capmode
            && !(security::knobs::ALLOW_PTRACE_IN_CAP_MODE.load(Ordering::Relaxed)
                && (tree.parent.get(&p.pid) == Some(&me.pid) || p.trace.lock().oppid == me.pid))
        {
            return Err(Errno::ECAPMODE);
        }
        if p.pd_files.fetch_add(1, Ordering::Relaxed) == 0 {
            p.zref.fetch_or(zref::PROCDESC, Ordering::AcqRel);
        }
        if let crate::fs::file::FileKind::Process(pd) = file.kind() {
            pd.counted.store(true, Ordering::Relaxed);
        }
        drop(tree);
        Ok(file)
    }

    /// `fstat`: a regular file, owner-accessible while the process lives;
    /// its times are when it started (unrecorded yet: zero).
    pub(crate) fn stat(&self) -> abi::stat::Stat {
        let alive = !self.process.zombie.load(Ordering::Acquire);
        abi::stat::Stat {
            st_mode: abi::stat::S_IFREG | if alive { 0o700 } else { 0 },
            ..abi::stat::Stat::default()
        }
    }
}

impl Drop for ProcDesc {
    fn drop(&mut self) {
        if !self.counted.load(Ordering::Relaxed) {
            return;
        }
        let p = &self.process;
        let mut reaped = false;
        let nokill = self.nokill.load(Ordering::Relaxed);
        let mut last_file = false;
        let kill = {
            let mut tree = TREE.lock();
            if p.pd_files.fetch_sub(1, Ordering::Relaxed) > 1 {
                // Another descriptor stays; this one's own kind still
                // decides the signal (`procdesc_close_tail`).
                !nokill && !p.zombie.load(Ordering::Acquire)
            } else {
                last_file = true;
                let last = p.unref(zref::PROCDESC);
                if p.zombie.load(Ordering::Acquire) {
                    // Reaped now, unless its parent still holds it for `wait`
                    // (`proc_reap` for the descriptor's reference).
                    if last {
                        if let Some(ppid) = tree.parent.remove(&p.pid)
                            && let Some(kids) = tree.children.get_mut(&ppid)
                        {
                            kids.retain(|c| c.pid != p.pid);
                        }
                        tree.clear_orphan(p.pid);
                        tree.reaped(p.pid);
                        reaped = true;
                    }
                    false
                } else if p.waitable() || self.uninstalled.load(Ordering::Relaxed) {
                    // Its parent collects it: it stays that parent's child. A
                    // descriptor never handed out leaves it be too.
                    !nokill
                } else if p.is_traced() {
                    // Its debugger keeps it; its reaper is its real parent from
                    // now on, the one it goes back to (`procdesc_close`).
                    let r = tree.reaper_of(p.pid);
                    tree.clear_orphan(p.pid);
                    p.trace.lock().oppid = r;
                    tree.orphans.entry(r).or_default().push(p.pid);
                    !nokill
                } else {
                    // To its reaper (init unless one took the role), which
                    // reaps it when it goes (`procdesc_close`); holding it
                    // even if it was the parent already, which
                    // `proc_reparent` leaves without the reference.
                    let r = tree.reaper_of(p.pid);
                    p.zref.fetch_or(zref::PARENT, Ordering::AcqRel);
                    if tree.parent.get(&p.pid) != Some(&r)
                        && let Some(rp) = find(r)
                    {
                        tree.reparent(p, r);
                        drop(tree);
                        rp.child_changed();
                    }
                    !nokill
                }
            }
        };
        if reaped {
            // Its use goes to whoever closed the descriptor, as FreeBSD's
            // `proc_reap` adds it to the reaping thread's process.
            if let Some(me) = Process::current() {
                crate::kinfo::reaped(&me, p);
            }
            crate::event::proc_reaped(p);
        }
        if kill {
            let _ = crate::signal::post(
                p,
                crate::signal::user_info(abi::signal::SIGKILL, 0, abi::signal::code::SI_KERNEL),
            );
        }
        // Whoever polls a descriptor of it finds it closed once the last
        // goes (`procdesc_free`'s `seldrain`); another's pollers and knotes
        // stay.
        if last_file {
            p.pd_sel.drain();
        }
    }
}

/// A new user thread's first code: joins its process and leaves for user
/// mode. Nothing on this stack outlives the jump.
fn enter(s: &Sleepable, arg: usize) -> ! {
    // The box is freed at the end of this block: this function never
    // returns, so a box still in scope here would never be.
    let Start {
        thread,
        frame,
        tls,
        context,
    } = {
        // SAFETY: `start` made `arg` with `Box::into_raw` and handed it over.
        let start = unsafe { alloc::boxed::Box::from_raw(arg as *mut Start) };
        *start
    };
    // SAFETY: a new thread's first step: it has borrowed nothing yet.
    unsafe { crate::mm::space::install(Some(thread.process().space())) };
    // Signals posted from here on interrupt the thread; ones posted before,
    // and a stop or single-threading under way, are looked at below.
    thread.set_sched(Some(sched::current_thread()));
    // Its process's nice value (read after `set_sched`, so a `setpriority` that missed the thread
    // before it had a scheduler thread has stored its value already).
    sched::set_thread_nice(
        &sched::current_thread(),
        thread.process().nice.load(Ordering::Relaxed),
    );
    // SAFETY: a `UserThread`, the one type the kernel's readers of
    // `sched::owner_at` cast to (this is the only call with a value); no
    // borrow of an older value is live, the thread having had none.
    unsafe { sched::set_owner(Some(thread)) };
    sched::current().request_ast(crate::signal::AST_SUSPEND);
    UserThread::with_current(crate::signal::recheck);
    let mut frame = frame;
    // SAFETY: this thread runs in its process's space; the kernel does not
    // use the thread registers.
    unsafe {
        hal::user::set_tls(tls[0]);
        hal::user::set_tls2(tls[1]);
    }
    // A new thread's first return to user mode is a debugger's event
    // (`fork_return`), its registers where the debugger finds them.
    UserThread::with_current(|t| t.dbg.entered(&mut frame));
    crate::ptrace::thread_start(s);
    // A new thread's creating call returns in it too (`fork_return`).
    if crate::ktrace::point(abi::ktrace::KTR_SYSRET) {
        let code = UserThread::with_current(UserThread::syscall_code).unwrap_or(0);
        crate::ktrace::sysret(s, code, 0, 0);
    }
    crate::ktrace::user_return(s);
    let _ = hal::irq::disable();
    if let Some(c) = context {
        c.load();
    }
    crate::signal::user_return(&mut frame);
    // SAFETY: the thread now runs in the process's space, its kernel stack
    // is set (`set_address_space` loads it), interrupts are masked, and
    // everything this function owned was moved or dropped.
    unsafe { arch::user::enter_user(&frame) }
}

/// Where a test process's stack ends (just below the top of the user
/// half, as FreeBSD's `USRSTACK` is).
#[cfg_attr(not(feature = "ktest"), allow(dead_code))]
pub(crate) const STACK_TOP: u64 = space::USER_END - (1 << 21);

/// A descriptor table of its own.
fn own(t: FdTable) -> Arc<Mutex<FdTable>> {
    Arc::new(Mutex::new(&FILEDESC_LOCK, t))
}
