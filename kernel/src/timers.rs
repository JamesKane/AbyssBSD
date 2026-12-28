// SPDX-License-Identifier: BSD-2-Clause
//! User timers (docs/kernel/processes.md §7.5): kqueue's `EVFILT_TIMER`,
//! `timerfd`, the interval timers (`setitimer`), and POSIX timers
//! (`ktimer_*`). Each runs on a [`Callout`], so its expiry is handled on
//! the softclock thread.
//!
//! Deadlines are kept in nanoseconds of uptime ([`crate::time::now_ns`]);
//! a deadline on another clock is converted by that clock's offset from
//! uptime when it is set, as FreeBSD converts `CLOCK_REALTIME` deadlines
//! by the boot time.
//!
//! Behavior reference: sys/kern/kern_event.c (`filt_timer*`),
//! sys/kern/sys_timerfd.c, sys/kern/kern_time.c.

use alloc::boxed::Box;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::pin::Pin;
use core::sync::atomic::{AtomicU64, Ordering};

use abi::errno::Errno;
use abi::event::{
    EV_CLEAR, EV_ERROR, EV_ONESHOT, EVFILT_READ, ITIMER_PROF, ITIMER_VIRTUAL, Itimerspec, Kevent,
    NOTE_ABSTIME, NOTE_MSECONDS, NOTE_NSECONDS, NOTE_SECONDS, NOTE_USECONDS, POLLIN, POLLRDNORM,
    SIGEV_NONE, SIGEV_SIGNAL, SIGEV_THREAD_ID, TFD_TIMER_ABSTIME, TFD_TIMER_CANCEL_ON_SET,
};
use abi::stat::Stat;
use abi::time::{Timespec, clock};
use event::{Filter, Knote, Note, Notify, Wake};
use sched::{Sleepable, WaitQueue};
use sync::SpinLock;
use vfs::Uio;

use crate::proc::Process;
use crate::softclock::Callout;

pub(crate) const NANOS: u64 = 1_000_000_000;

/// Nanoseconds of uptime, as `clock_gettime(CLOCK_MONOTONIC)` reads it
/// (the shared page's, which `ntp_adjtime` and `adjtime` steer): FreeBSD's
/// timers count on `sbinuptime`, the same clock its `CLOCK_MONOTONIC`
/// reads, so an absolute time a program took from one is due on the other
/// (`timerfd__absolute_timer_in_the_past` counted a period short once the
/// two drifted apart).
pub(crate) fn now() -> u64 {
    crate::shared_page::to_ns(crate::shared_page::uptime())
}

/// Nanoseconds from now until `at`, on [`now`]'s clock: a callout's delay.
/// A callout that runs early, the counter having run ahead of the steered
/// clock, finds its time not yet come and is armed again for what is left.
fn until(at: u64) -> u64 {
    at.saturating_sub(now())
}

/// `ts` in nanoseconds, if it is a valid interval (`timespecvalid_interval`).
pub(crate) fn ts_ns(ts: &Timespec) -> Result<u64, Errno> {
    if !ts.is_valid() {
        return Err(Errno::EINVAL);
    }
    Ok(ts
        .tv_sec
        .cast_unsigned()
        .saturating_mul(NANOS)
        .saturating_add(ts.tv_nsec.cast_unsigned()))
}

pub(crate) fn ns_ts(ns: u64) -> Timespec {
    Timespec {
        tv_sec: i64::try_from(ns / NANOS).unwrap_or(i64::MAX),
        tv_nsec: (ns % NANOS).cast_signed(),
    }
}

/// How far clock `id` reads ahead of uptime, in nanoseconds (the boot
/// time, for the real-time clocks).
pub(crate) fn clock_offset(id: u32) -> Result<i128, Errno> {
    let c = i128::from(crate::syscall::clock_ns(id)?);
    Ok(c - i128::from(now()))
}

/// The uptime at which clock `id` reads `at`.
fn uptime_of(id: u32, at: u64) -> Result<u64, Errno> {
    let up = i128::from(at) - clock_offset(id)?;
    Ok(u64::try_from(up.max(0)).unwrap_or(u64::MAX))
}

/// The boot time, in nanoseconds of the real-time clock.
fn boottime() -> u64 {
    u64::try_from(clock_offset(clock::REALTIME).unwrap_or(0).max(0)).unwrap_or(0)
}

// --- EVFILT_TIMER ---

/// `NOTE_TIMER_PRECMASK`.
const PRECMASK: u32 = NOTE_SECONDS | NOTE_MSECONDS | NOTE_USECONDS | NOTE_NSECONDS;

/// `timer2sbintime`, in nanoseconds: `data` in the unit `fflags` names
/// (milliseconds by default), saturating.
fn timer_ns(data: i64, fflags: u32) -> Option<u64> {
    let per = match fflags & PRECMASK {
        NOTE_SECONDS => NANOS,
        NOTE_MSECONDS | 0 => 1_000_000,
        NOTE_USECONDS => 1_000,
        NOTE_NSECONDS => 1,
        _ => return None,
    };
    Some(data.cast_unsigned().saturating_mul(per))
}

struct KqTimerState {
    /// Armed: `next` is when it fires.
    armed: bool,
    /// Bumped by each start, so an expiry of an earlier arming is not
    /// counted.
    arming: u64,
    next: u64,
    /// The period, 0 for an absolute timer.
    to: u64,
    /// Due and its process stopped: not armed.
    held: bool,
    /// In its process's [`Held`], once at most (`KQ_TIMER_CB_ENQUEUED`). Only [`KqTimer::go_on`]
    /// clears it.
    listed: bool,
}

/// `EVFILT_TIMER`: `data` counts expiries since last reported; periodic
/// unless `EV_ONESHOT` or `NOTE_ABSTIME`.
pub(crate) struct KqTimer {
    callout: Pin<Box<Callout>>,
    kn: SpinLock<Weak<Knote>>,
    /// Who made it: while that process is stopped, it rests.
    p: Weak<Process>,
    st: SpinLock<KqTimerState>,
    /// A forked copy's `next` and period, which it resumes with.
    copied: Option<(u64, u64)>,
    me: Weak<Self>,
}

/// The filter for a new `EVFILT_TIMER` knote.
pub(crate) fn kevent_timer(_kev: &Kevent) -> Result<Box<dyn Filter>, Errno> {
    let p = Process::current().map_or_else(Weak::new, |p| Arc::downgrade(&p));
    Ok(Box::new(KqTimerFilter(KqTimer::new(p, None))))
}

/// The knote's hold on its timer; a process that continues has another for a moment.
struct KqTimerFilter(Arc<KqTimer>);

/// A process's kqueue timers that rest while it is stopped (`p_kqtim_stop`).
pub(crate) type Held = SpinLock<Vec<Weak<KqTimer>>>;

impl KqTimer {
    fn new(p: Weak<Process>, copied: Option<(u64, u64)>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: Weak::clone(me),
            callout: Callout::new(),
            kn: SpinLock::new(Weak::new()),
            p,
            st: SpinLock::new(KqTimerState {
                armed: false,
                arming: 0,
                next: 0,
                to: 0,
                held: false,
                listed: false,
            }),
            copied,
        })
    }

    /// `filt_timervalidate`: the period, or the absolute deadline in
    /// uptime with `NOTE_ABSTIME`.
    fn validate(note: &mut Note) -> Result<u64, Errno> {
        if note.sdata < 0 {
            return Err(Errno::EINVAL);
        }
        if note.sdata == 0 && note.kev.flags & EV_ONESHOT == 0 {
            note.sdata = 1;
        }
        if note.sfflags & !(PRECMASK | NOTE_ABSTIME) != 0 {
            return Err(Errno::EINVAL);
        }
        let to = timer_ns(note.sdata, note.sfflags).ok_or(Errno::EINVAL)?;
        if note.sfflags & NOTE_ABSTIME != 0 {
            return Ok(to.saturating_sub(boottime()));
        }
        Ok(to)
    }

    /// `filt_timerstart`.
    fn start(&self, note: &Note, to: u64) {
        let mut st = self.st.lock();
        if note.sfflags & NOTE_ABSTIME != 0 {
            st.next = to;
            st.to = 0;
        } else {
            st.next = to.saturating_add(now());
            st.to = to;
        }
        st.armed = true;
        st.held = false;
        st.arming += 1;
        self.arm(st.next);
    }

    fn arm(&self, at: u64) {
        let me = core::ptr::from_ref(self).expose_provenance();
        self.callout.as_ref().reset(until(at), Self::expire, me);
    }

    /// `filt_timerexpire`, on the softclock thread.
    fn expire(_s: &Sleepable, arg: usize) {
        // SAFETY: the timer's callout is drained before it goes, or it goes with `expired`'s last
        // step.
        let me = unsafe { &*core::ptr::with_exposed_provenance::<Self>(arg) };
        me.expired();
    }

    /// `filt_timerexpire_l`.
    fn expired(&self) {
        let me = self;
        // Declared first, so let go of last: the knote may go with it, and the timer with that.
        let Some(kn) = me.kn.lock().upgrade() else {
            return;
        };
        // Let go of after the lock.
        let p = me.p.upgrade();
        let oneshot = kn.note().kev.flags & EV_ONESHOT != 0;
        let (delta, arming) = {
            let mut st = me.st.lock();
            if !st.armed {
                return;
            }
            let t = now();
            if t < st.next {
                // An arming that a change replaced.
                me.arm(st.next);
                return;
            }
            if oneshot || st.to == 0 {
                st.armed = false;
                (1, st.arming)
            } else {
                let delta = ((t - st.next) / st.to).max(1);
                st.next = st.next.saturating_add(delta.saturating_mul(st.to));
                if t >= st.next {
                    st.next = t + st.to;
                }
                me.arm_or_hold(p.as_deref(), &mut st);
                (delta, st.arming)
            }
        };
        // Under the note's lock (as a re-add holds it), the arming is
        // still this one.
        kn.trigger(|n| {
            if me.st.lock().arming != arming {
                return false;
            }
            n.kev.data = n
                .kev
                .data
                .saturating_add(i64::try_from(delta).unwrap_or(i64::MAX));
            true
        });
    }

    /// Arms it for its next time, or leaves that to [`go_on`] while its process is stopped.
    fn arm_or_hold(&self, p: Option<&Process>, st: &mut KqTimerState) {
        st.held = false;
        if let Some(p) = p {
            // The stop ends before `go_on` takes the list, so one seen here still finds the
            // timer in it.
            let mut held = p.held_timers().lock();
            if p.is_stopped() {
                st.held = true;
                if !core::mem::replace(&mut st.listed, true) {
                    held.push(Weak::clone(&self.me));
                }
                return;
            }
        }
        self.arm(st.next);
    }

    /// Its process continues, and has taken it off its list: what came due is counted, and the
    /// timer armed.
    fn go_on(&self) {
        {
            let mut st = self.st.lock();
            st.listed = false;
            if !(st.armed && core::mem::take(&mut st.held)) {
                return;
            }
            if now() < st.next {
                self.arm(st.next);
                return;
            }
        }
        self.expired();
    }

    fn stop(&self) {
        self.st.lock().armed = false;
        self.callout.stop();
    }
}

impl Filter for KqTimerFilter {
    fn attach(&self, kn: &Arc<Knote>) -> Result<(), Errno> {
        *self.0.kn.lock() = Arc::downgrade(kn);
        if let Some((next, to)) = self.0.copied {
            let mut st = self.0.st.lock();
            st.next = next;
            st.to = to;
            st.armed = true;
            self.0.arm(next);
            return Ok(());
        }
        let mut r = Ok(());
        kn.trigger(|n| {
            match KqTimer::validate(n) {
                Ok(to) => {
                    if n.sfflags & NOTE_ABSTIME == 0 {
                        n.kev.flags |= EV_CLEAR;
                    }
                    self.0.start(n, to);
                }
                Err(e) => r = Err(e),
            }
            false
        });
        r
    }

    fn detach(&self, _kn: &Knote) {
        self.0.st.lock().armed = false;
        self.0.callout.drain();
    }

    fn event(&self, _kn: &Knote, note: &mut Note, _hint: u64) -> bool {
        note.kev.data != 0
    }

    fn touches(&self) -> bool {
        true
    }

    /// A re-add with new parameters (`filt_timertouch`): what was
    /// pending is forgotten, and the timer starts over.
    fn register(&self, _kn: &Knote, note: &mut Note, kev: &Kevent) -> bool {
        if kev.flags & abi::event::EV_ADD == 0 {
            return false;
        }
        self.0.stop();
        note.kev.data = 0;
        note.sfflags = kev.fflags;
        note.sdata = kev.data;
        match KqTimer::validate(note) {
            Ok(to) => self.0.start(note, to),
            Err(e) => {
                note.kev.flags |= EV_ERROR;
                note.kev.data = i64::from(e.get());
            }
        }
        // Off the queue and inactive: what was pending is forgotten.
        true
    }

    fn process(&self, _kn: &Knote, note: &mut Note) -> Kevent {
        let kev = note.kev;
        if note.kev.flags & EV_CLEAR != 0 {
            note.kev.data = 0;
            note.kev.fflags = 0;
        }
        kev
    }

    fn fork_for(&self, _kn: &Knote, child: &dyn Any) -> Option<Box<dyn Filter>> {
        let st = self.0.st.lock();
        let copied = st.armed.then_some((st.next, st.to))?;
        drop(st);
        let p = (child.downcast_ref::<Arc<Process>>()).map_or_else(Weak::new, Arc::downgrade);
        Some(Box::new(Self(KqTimer::new(p, Some(copied)))))
    }
}

/// `itimer_proc_continue` and `kqtimer_proc_continue`: `p`'s stop has ended. What came due
/// meanwhile is told now, before its threads are woken, so that they find all of it at once.
pub(crate) fn go_on(p: &Process) {
    let held = core::mem::take(&mut *p.held_timers().lock());
    for t in held.iter().filter_map(Weak::upgrade) {
        t.go_on();
    }
    if let Some(t) = p.timers_if_any() {
        t.go_on();
    }
}

// --- timerfd ---

/// `tfd_jumped`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Jump {
    /// `TFD_NOJUMP`.
    None,
    /// `TFD_READ`: jumped, and read since.
    Read,
    /// `TFD_ZREAD`: jumped backwards; the next read gets 0.
    ZeroRead,
    /// `TFD_CANCELED`: jumped with `TFD_TIMER_CANCEL_ON_SET`.
    Canceled,
}

struct TfdState {
    /// When it fires next, in uptime (which a real-time deadline before
    /// boot is before: negative, as FreeBSD's `sbintime_t`), if armed;
    /// and its period.
    value: Option<i64>,
    interval: u64,
    timflags: u32,
    count: u64,
    expired: bool,
    /// The boot time it last saw (`tfd_boottim`).
    boottime: u64,
    jumped: Jump,
    atime: Timespec,
    mtime: Timespec,
}

/// A `timerfd`.
pub(crate) struct Timerfd {
    callout: Pin<Box<Callout>>,
    st: SpinLock<TfdState>,
    clock: u32,
    wait: WaitQueue,
    notify: Notify,
    ino: u64,
    birth: Timespec,
    uid: u32,
    gid: u32,
}

/// Every `timerfd`, for clock jumps (`timerfd_list`).
static TIMERFDS: SpinLock<Vec<Weak<Timerfd>>> = SpinLock::new(Vec::new());
static TFD_INO: AtomicU64 = AtomicU64::new(1);

impl Timerfd {
    /// Its clock, for process information (`timerfd_fill_kinfo`).
    pub(crate) fn clock(&self) -> u32 {
        self.clock
    }

    /// `kern_timerfd_create`'s object.
    pub(crate) fn new(id: u32, uid: u32, gid: u32) -> Result<Arc<Self>, Errno> {
        if !matches!(id, clock::REALTIME | clock::MONOTONIC | clock::UPTIME) {
            return Err(Errno::EINVAL);
        }
        let birth = crate::fs::now();
        let t = Arc::new(Self {
            callout: Callout::new(),
            st: SpinLock::new(TfdState {
                value: None,
                interval: 0,
                timflags: 0,
                count: 0,
                expired: false,
                boottime: boottime(),
                jumped: Jump::None,
                atime: Timespec::default(),
                mtime: Timespec::default(),
            }),
            clock: id,
            wait: WaitQueue::new(),
            notify: Notify::new(),
            ino: TFD_INO.fetch_add(1, Ordering::Relaxed),
            birth,
            uid,
            gid,
        });
        let mut all = TIMERFDS.lock();
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(&t));
        Ok(t)
    }

    fn wakeup(&self) {
        self.wait.wake_all();
        self.notify.notify(0);
    }

    fn arm(&self, at: u64) {
        let me = core::ptr::from_ref(self).expose_provenance();
        self.callout.as_ref().reset(until(at), Self::expire, me);
    }

    /// `timerfd_expire`.
    fn expire(_s: &Sleepable, arg: usize) {
        // SAFETY: the callout is drained before the timerfd goes.
        let me = unsafe { &*core::ptr::with_exposed_provenance::<Self>(arg) };
        {
            let mut st = me.st.lock();
            let Some(value) = st.value else {
                return;
            };
            let t = now();
            let ti = i64::try_from(t).unwrap_or(i64::MAX);
            if ti < value {
                me.arm(value.cast_unsigned());
                return;
            }
            st.count += 1;
            st.expired = true;
            if st.interval != 0 {
                let mut next = t.saturating_add(st.interval);
                // Missed periods count too.
                let diff = (ti - value).cast_unsigned();
                st.count += diff / st.interval;
                next -= diff % st.interval;
                st.value = Some(i64::try_from(next).unwrap_or(i64::MAX));
                me.arm(next);
            } else {
                st.value = None;
            }
        }
        me.wakeup();
    }

    /// `timerfd_curval`.
    fn curval(st: &TfdState) -> Itimerspec {
        let value = st.value.map_or(0, |v| {
            u64::try_from(v.saturating_sub(i64::try_from(now()).unwrap_or(i64::MAX)))
                .unwrap_or(0)
                .max(1)
        });
        Itimerspec {
            it_interval: ns_ts(st.interval),
            it_value: ns_ts(value),
        }
    }

    pub(crate) fn gettime(&self) -> Itimerspec {
        Self::curval(&self.st.lock())
    }

    /// `kern_timerfd_settime`: the old value, or `ECANCELED` for an
    /// absolute real-time timer with an unread jump.
    pub(crate) fn settime(&self, flags: u32, new: &Itimerspec) -> Result<Itimerspec, Errno> {
        if flags & !(TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET) != 0 {
            return Err(Errno::EINVAL);
        }
        let value = ts_ns(&new.it_value)?;
        let interval = ts_ns(&new.it_interval)?;
        let mut err = Ok(());
        let mut st = self.st.lock();
        st.mtime = crate::fs::now();
        st.timflags = flags;
        let old = Self::curval(&st);
        st.interval = interval;
        if value != 0 {
            let at = if flags & TFD_TIMER_ABSTIME == 0 {
                i128::from(value) + i128::from(now())
            } else {
                if self.clock == clock::REALTIME && st.jumped == Jump::Canceled {
                    err = Err(Errno::ECANCELED);
                }
                if self.clock == clock::REALTIME {
                    i128::from(value) - i128::from(st.boottime)
                } else {
                    i128::from(value)
                }
            };
            let at = i64::try_from(at).unwrap_or(i64::MAX);
            st.value = Some(at);
            self.arm(u64::try_from(at).unwrap_or(0));
        } else {
            st.value = None;
            self.callout.stop();
        }
        st.count = 0;
        st.expired = false;
        st.jumped = Jump::None;
        drop(st);
        err.map(|()| old)
    }

    /// `timerfd_read`.
    pub(crate) fn read(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        if uio.resid() < 8 {
            return Err(Errno::EINVAL);
        }
        let n = loop {
            {
                let mut st = self.st.lock();
                st.atime = crate::fs::now();
                if matches!(st.jumped, Jump::ZeroRead | Jump::Canceled) {
                    let canceled = st.jumped == Jump::Canceled;
                    st.jumped = Jump::Read;
                    st.count = 0;
                    return if canceled {
                        Err(Errno::ECANCELED)
                    } else {
                        Ok(0)
                    };
                }
                st.jumped = Jump::None;
                if st.count > 0 {
                    break core::mem::take(&mut st.count);
                }
            }
            if nonblock {
                return Err(Errno::EAGAIN);
            }
            let _w = sched::wait_message("tfdrd");
            crate::signal::sleep(
                s,
                &self.wait,
                || {
                    let st = self.st.lock();
                    st.count > 0 || matches!(st.jumped, Jump::ZeroRead | Jump::Canceled)
                },
                None,
            )?;
        };
        uio.copy_out(&n.to_ne_bytes())
    }

    fn readable(&self) -> Option<u64> {
        let st = self.st.lock();
        (st.count > 0 && st.jumped != Jump::Read).then_some(st.count)
    }

    /// `timerfd_poll`.
    pub(crate) fn poll(&self, events: i16, w: Option<&Arc<dyn Wake>>) -> i16 {
        if let Some(w) = w {
            self.notify.record(w);
        }
        if events & (POLLIN | POLLRDNORM) != 0 && self.readable().is_some() {
            events & (POLLIN | POLLRDNORM)
        } else {
            0
        }
    }

    /// `timerfd_kqfilter`.
    pub(crate) fn kqfilter(self: &Arc<Self>, kev: &Kevent) -> Result<Box<dyn Filter>, Errno> {
        if kev.filter != EVFILT_READ {
            return Err(Errno::EINVAL);
        }
        Ok(Box::new(TimerfdFilter(Arc::clone(self))))
    }

    /// `timerfd_stat`.
    pub(crate) fn stat(&self) -> Stat {
        let st = self.st.lock();
        Stat {
            st_nlink: 1,
            st_uid: self.uid,
            st_gid: self.gid,
            st_blksize: i32::try_from(vm::PAGE_SIZE).unwrap_or(4096),
            st_atim: st.atime,
            st_mtim: st.mtime,
            st_ctim: st.mtime,
            st_ino: self.ino,
            st_birthtim: self.birth,
            ..Stat::default()
        }
    }

    /// The real-time clock was set (`timerfd_jumped`).
    fn jumped(&self, bt: u64) {
        let mut st = self.st.lock();
        if self.clock != clock::REALTIME
            || st.timflags & TFD_TIMER_ABSTIME == 0
            || st.boottime == bt
        {
            return;
        }
        if let Some(value) = st.value {
            if st.timflags & TFD_TIMER_CANCEL_ON_SET != 0 {
                st.jumped = Jump::Canceled;
            } else if bt < st.boottime {
                st.jumped = Jump::ZeroRead;
            }
            // Not inside the interval loop: the deadline moves with the
            // clock.
            if !st.expired {
                let v = i128::from(value) - (i128::from(bt) - i128::from(st.boottime));
                let v = i64::try_from(v).unwrap_or(i64::MAX);
                st.value = Some(v);
                if self.callout.stop() {
                    self.arm(u64::try_from(v).unwrap_or(0));
                }
            }
        }
        st.boottime = bt;
        let wake = matches!(st.jumped, Jump::ZeroRead | Jump::Canceled);
        drop(st);
        if wake {
            self.wakeup();
        }
    }
}

/// The real-time clock was set: absolute real-time timers move.
pub(crate) fn clock_jumped() {
    let bt = boottime();
    let all: Vec<Arc<Timerfd>> = TIMERFDS.lock().iter().filter_map(Weak::upgrade).collect();
    for t in all {
        t.jumped(bt);
    }
}

/// `timerfd_rfiltops`.
struct TimerfdFilter(Arc<Timerfd>);

impl Filter for TimerfdFilter {
    fn attach(&self, kn: &Arc<Knote>) -> Result<(), Errno> {
        self.0.notify.add(kn);
        Ok(())
    }

    fn detach(&self, kn: &Knote) {
        self.0.notify.remove(kn);
    }

    fn event(&self, _kn: &Knote, note: &mut Note, _hint: u64) -> bool {
        let st = self.0.st.lock();
        note.kev.data = st.count.cast_signed();
        st.count > 0 && st.jumped != Jump::Read
    }
}

// --- Interval and POSIX timers ---

/// Timer ids a process may have (`TIMER_MAX`); 0 to 2 are the interval
/// timers.
pub(crate) const TIMER_MAX: usize = 32;

/// How a POSIX timer tells of its expiry.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sigev {
    pub(crate) notify: i32,
    pub(crate) signo: u32,
    pub(crate) value: u64,
    pub(crate) tid: i32,
}

struct PosixState {
    /// When it fires next on its clock (0: disarmed), and its period.
    value: u64,
    interval: u64,
    overrun: i32,
    overrun_last: i32,
    /// Due and its process stopped (`ITF_PSTOPPED`).
    held: bool,
    /// Its signal is being sent; it is armed after that (`it_usecount`).
    firing: bool,
}

/// A POSIX timer (`struct itimer`).
struct PosixTimer {
    callout: Pin<Box<Callout>>,
    me: Weak<Self>,
    p: Weak<Process>,
    id: i32,
    clock: u32,
    sigev: Sigev,
    st: SpinLock<PosixState>,
}

impl PosixTimer {
    fn arm(&self, value: u64) {
        let Ok(at) = uptime_of(self.clock, value) else {
            return;
        };
        let me = core::ptr::from_ref(self).expose_provenance();
        self.callout.as_ref().reset(until(at), Self::expire, me);
    }

    /// `realtimer_expire_l`.
    fn expire(_s: &Sleepable, arg: usize) {
        // SAFETY: the callout is drained before the timer goes.
        let me = unsafe { &*core::ptr::with_exposed_provenance::<Self>(arg) };
        // `fire` may let the process go on and delete the timer. (Without a hold on it left,
        // its drop waits for this to return.)
        let Some(me) = me.me.upgrade() else {
            return;
        };
        me.expired();
    }

    fn expired(&self) {
        let me = self;
        let Some(p) = me.p.upgrade() else {
            return;
        };
        let Ok(cts) = crate::syscall::clock_ns(me.clock) else {
            return;
        };
        {
            let mut st = me.st.lock();
            // One that is sending the signal arms it afterwards.
            if st.value == 0 || st.firing {
                return;
            }
            if cts < st.value {
                me.arm_or_hold(&p, &mut st);
                return;
            }
            st.firing = true;
            if st.interval != 0 {
                st.value = st.value.saturating_add(st.interval);
                if cts >= st.value {
                    let missed = (cts - st.value + 1).div_ceil(st.interval);
                    st.overrun = st
                        .overrun
                        .saturating_add(i32::try_from(missed).unwrap_or(i32::MAX));
                    st.value = cts.saturating_add(st.interval) - (cts - st.value) % st.interval;
                }
            } else {
                st.value = 0;
            }
        }
        // One at a time (`firing`) looks whether its signal still waits, and sends it.
        me.fire(&p);
        let mut st = me.st.lock();
        st.firing = false;
        if st.value != 0 {
            me.arm_or_hold(&p, &mut st);
        }
    }

    /// Arms it for its next time, or leaves that to [`Self::go_on`] while its process is
    /// stopped. (The stop ends before `go_on` takes the lock held here.)
    fn arm_or_hold(&self, p: &Process, st: &mut PosixState) {
        st.held = p.is_stopped();
        if !st.held {
            self.arm(st.value);
        }
    }

    /// As [`KqTimer::go_on`].
    fn go_on(&self) {
        if core::mem::take(&mut self.st.lock().held) {
            self.expired();
        }
    }

    /// It is out of its process's table: disarmed for good, its handler waited for. Only a
    /// [`Self::go_on`] under way on another CPU may still send its signal after this.
    fn remove(&self) {
        self.st.lock().value = 0;
        self.callout.drain();
    }

    /// `itimer_fire`: the signal, unless one from this timer still waits,
    /// which counts an overrun instead.
    fn fire(&self, p: &Arc<Process>) {
        if self.sigev.notify == SIGEV_NONE {
            return;
        }
        let target = if self.sigev.notify == SIGEV_THREAD_ID {
            match crate::uthread::find(self.sigev.tid) {
                Some(t) if Arc::ptr_eq(t.process(), p) => Some(t),
                _ => {
                    let mut st = self.st.lock();
                    st.value = 0;
                    st.interval = 0;
                    drop(st);
                    self.callout.stop();
                    return;
                }
            }
        } else {
            None
        };
        if crate::signal::timer_queued(p, self.id) {
            let mut st = self.st.lock();
            st.overrun = st.overrun.saturating_add(1);
            return;
        }
        let mut info = crate::signal::user_info(self.sigev.signo, 0, abi::signal::code::SI_TIMER);
        info.si_pid = 0;
        info.si_value = self.sigev.value;
        info.si_trapno = self.id;
        let _ = match &target {
            Some(t) => crate::signal::post_thread(t, info),
            None => crate::signal::post(p, info),
        };
    }
}

/// One interval timer (`ITIMER_REAL`, `VIRTUAL`, `PROF`).
#[derive(Clone, Copy, Debug, Default)]
struct Itimer {
    /// When it fires next (0: disarmed): uptime for `ITIMER_REAL`, the
    /// process's CPU time for the others.
    value: u64,
    interval: u64,
}

struct TimersState {
    itimers: [Itimer; 3],
    /// The real one was due, or the others looked at, with the process stopped
    /// (`P2_ITSTOPPED`).
    real_held: bool,
    cpu_held: bool,
}

/// A process's timers, made on first use.
pub(crate) struct Timers {
    /// `p_itcallout`, and the CPU-time timers' poll.
    real: Pin<Box<Callout>>,
    cpu: Pin<Box<Callout>>,
    p: Weak<Process>,
    st: SpinLock<TimersState>,
    posix: SpinLock<[Option<Arc<PosixTimer>>; TIMER_MAX]>,
}

/// When an interval timer that was due at `value` is due again, `used` having
/// been used (or being the time): a whole number of intervals on, so that seeing it late does not
/// make the period longer (`itimerdecr`); 0 if it does not repeat.
fn next_due(value: u64, interval: u64, used: u64) -> u64 {
    if interval == 0 {
        return 0;
    }
    let passed = used.saturating_sub(value) / interval;
    value.saturating_add((passed + 1).saturating_mul(interval))
}

/// How often the CPU-time timers look at the time used, at most.
const CPU_POLL: u64 = 10_000_000;

/// FreeBSD's `tick`, in nanoseconds (`hz` = 1000).
const TICK: u64 = 1_000_000;

impl Timers {
    pub(crate) fn new(p: &Arc<Process>) -> Box<Self> {
        Box::new(Self {
            real: Callout::new(),
            cpu: Callout::new(),
            p: Arc::downgrade(p),
            st: SpinLock::new(TimersState {
                itimers: [Itimer::default(); 3],
                real_held: false,
                cpu_held: false,
            }),
            posix: SpinLock::new([const { None }; TIMER_MAX]),
        })
    }

    /// What timer `which` counts: uptime, the time the process ran in user
    /// mode, or all the time it ran.
    fn time_of(&self, which: usize) -> u64 {
        if which == 0 {
            return now();
        }
        self.p.upgrade().map_or(0, |p| Self::cpu_time(&p, which))
    }

    /// [`Self::time_of`] one of the CPU-time timers.
    fn cpu_time(p: &Process, which: usize) -> u64 {
        if which == ITIMER_VIRTUAL as usize {
            crate::usage::user_ns(p)
        } else {
            crate::time::ticks_to_ns(p.runtime())
        }
    }

    /// `kern_getitimer`: the time left and the period.
    pub(crate) fn getitimer(&self, which: usize) -> (u64, u64) {
        let it = self.st.lock().itimers[which];
        if it.value == 0 {
            return (0, it.interval);
        }
        // One due but not yet seen by the poll has some time left: 0 would
        // say it is not armed (`itimerdecr` never leaves it so).
        let left = it.value.saturating_sub(self.time_of(which));
        (left.max(if which == 0 { 0 } else { 1000 }), it.interval)
    }

    /// `kern_setitimer`: sets `which` to fire in `value` ns, then every
    /// `interval`; returns the old setting as [`Timers::getitimer`] does.
    pub(crate) fn setitimer(&self, which: usize, value: u64, interval: u64) -> (u64, u64) {
        let old = self.getitimer(which);
        let base = self.time_of(which);
        let mut st = self.st.lock();
        let (mut value, mut interval) = (value, interval);
        if which != 0 {
            // The CPU-time timers count in ticks.
            if value != 0 && value < TICK {
                value = TICK;
            }
            if interval != 0 && interval < TICK {
                interval = TICK;
            }
        }
        st.itimers[which] = Itimer {
            value: if value == 0 {
                0
            } else {
                base.saturating_add(value)
            },
            interval: if value == 0 { 0 } else { interval },
        };
        let me = core::ptr::from_ref(self).expose_provenance();
        if which == 0 {
            st.real_held = false;
            if value == 0 {
                self.real.stop();
            } else {
                self.real
                    .as_ref()
                    .reset(until(st.itimers[0].value), Self::real_expire, me);
            }
        } else if value != 0 {
            self.cpu
                .as_ref()
                .reset(value.min(CPU_POLL), Self::cpu_expire, me);
        }
        old
    }

    fn arm_real(&self, at: u64) {
        let me = core::ptr::from_ref(self).expose_provenance();
        self.real.as_ref().reset(until(at), Self::real_expire, me);
    }

    /// As [`KqTimer::go_on`].
    fn go_on(&self) {
        let real = {
            let mut st = self.st.lock();
            if core::mem::take(&mut st.cpu_held) {
                let me = core::ptr::from_ref(self).expose_provenance();
                self.cpu.as_ref().reset(1, Self::cpu_expire, me);
            }
            core::mem::take(&mut st.real_held)
        };
        if real {
            self.real_expired();
        }
        let all: Vec<_> = self.posix.lock().iter().flatten().cloned().collect();
        for t in all {
            t.go_on();
        }
    }

    /// `itimer_accept`: timer `id`'s signal is delivered; how often it fired since it was sent.
    pub(crate) fn accept(&self, id: i32) -> Option<i32> {
        self.with_timer(id, |t| {
            let mut st = t.st.lock();
            st.overrun_last = core::mem::take(&mut st.overrun);
            st.overrun_last
        })
        .ok()
    }

    /// `realitexpire`: `SIGALRM`, and the next period, skipping those
    /// missed.
    fn real_expire(_s: &Sleepable, arg: usize) {
        // SAFETY: the callout is drained before the timers go.
        let me = unsafe { &*core::ptr::with_exposed_provenance::<Self>(arg) };
        me.real_expired();
    }

    fn real_expired(&self) {
        let me = self;
        let Some(p) = me.p.upgrade() else {
            return;
        };
        let fire = {
            let mut guard = me.st.lock();
            let st = &mut *guard;
            let it = &mut st.itimers[0];
            let t = now();
            if it.value == 0 {
                false
            } else if t < it.value {
                // The stop ends before `go_on` takes the lock held here.
                st.real_held = p.is_stopped();
                if !st.real_held {
                    me.arm_real(it.value);
                }
                false
            } else {
                if it.interval == 0 {
                    it.value = 0;
                } else {
                    // At once: it may have been stopped for days.
                    it.value = next_due(it.value, it.interval, t);
                    st.real_held = p.is_stopped();
                    if !st.real_held {
                        me.arm_real(it.value);
                    }
                }
                true
            }
        };
        if fire {
            let _ = crate::signal::post(
                &p,
                crate::signal::user_info(abi::signal::SIGALRM, 0, abi::signal::code::SI_KERNEL),
            );
        }
        drop(p);
    }

    /// The CPU-time timers' poll: `SIGVTALRM` and `SIGPROF` once the
    /// process has used their time. FreeBSD counts them down in the clock
    /// interrupt (`hardclock_itimer`).
    fn cpu_expire(_s: &Sleepable, arg: usize) {
        // SAFETY: as for `real_expire`.
        let me = unsafe { &*core::ptr::with_exposed_provenance::<Self>(arg) };
        let Some(p) = me.p.upgrade() else {
            return;
        };
        let used = [
            Self::cpu_time(&p, ITIMER_VIRTUAL as usize),
            Self::cpu_time(&p, ITIMER_PROF as usize),
        ];
        let mut fire = [false; 2];
        let mut next = u64::MAX;
        {
            let mut st = me.st.lock();
            for (i, f) in fire.iter_mut().enumerate() {
                let it = &mut st.itimers[i + 1];
                if it.value == 0 {
                    continue;
                }
                let used = used[i];
                if used >= it.value {
                    *f = true;
                    it.value = next_due(it.value, it.interval, used);
                }
                if it.value != 0 {
                    next = next.min(it.value - used.min(it.value));
                }
            }
            // A stopped process uses no time.
            st.cpu_held = next != u64::MAX && p.is_stopped();
            if next != u64::MAX && !st.cpu_held {
                me.cpu
                    .as_ref()
                    .reset(next.clamp(1, CPU_POLL), Self::cpu_expire, arg);
            }
        }
        for (i, sig) in [abi::signal::SIGVTALRM, abi::signal::SIGPROF]
            .into_iter()
            .enumerate()
        {
            if fire[i] {
                let _ = crate::signal::post(
                    &p,
                    crate::signal::user_info(sig, 0, abi::signal::code::SI_KERNEL),
                );
            }
        }
        drop(p);
    }

    /// `kern_ktimer_create`: the new timer's id.
    pub(crate) fn create(&self, clock_id: u32, sigev: Option<Sigev>) -> Result<i32, Errno> {
        if !matches!(
            clock_id,
            clock::REALTIME | clock::MONOTONIC | clock::UPTIME | clock::TAI
        ) {
            return Err(Errno::EINVAL);
        }
        if let Some(e) = &sigev {
            if !matches!(e.notify, SIGEV_NONE | SIGEV_SIGNAL | SIGEV_THREAD_ID) {
                return Err(Errno::EINVAL);
            }
            if matches!(e.notify, SIGEV_SIGNAL | SIGEV_THREAD_ID)
                && !(1..=abi::signal::SIG_MAXSIG).contains(&e.signo)
            {
                return Err(Errno::EINVAL);
            }
        }
        let mut all = self.posix.lock();
        let id = (3..TIMER_MAX)
            .find(|&i| all[i].is_none())
            .ok_or(Errno::EAGAIN)?;
        let id32 = i32::try_from(id).unwrap_or(0);
        let sigev = sigev.unwrap_or(Sigev {
            notify: SIGEV_SIGNAL,
            signo: abi::signal::SIGALRM,
            value: u64::from(id32.cast_unsigned()),
            tid: 0,
        });
        all[id] = Some(Arc::new_cyclic(|me| PosixTimer {
            me: Weak::clone(me),
            callout: Callout::new(),
            p: Weak::clone(&self.p),
            id: id32,
            clock: clock_id,
            sigev,
            st: SpinLock::new(PosixState {
                value: 0,
                interval: 0,
                overrun: 0,
                overrun_last: 0,
                held: false,
                firing: false,
            }),
        }));
        Ok(id32)
    }

    fn with_timer<R>(&self, id: i32, f: impl FnOnce(&PosixTimer) -> R) -> Result<R, Errno> {
        let i = usize::try_from(id)
            .ok()
            .filter(|&i| (3..TIMER_MAX).contains(&i));
        let all = self.posix.lock();
        let t = i.and_then(|i| all[i].as_ref()).ok_or(Errno::EINVAL)?;
        Ok(f(t))
    }

    /// `kern_ktimer_delete`.
    pub(crate) fn delete(&self, id: i32) -> Result<(), Errno> {
        let i = usize::try_from(id)
            .ok()
            .filter(|&i| i < TIMER_MAX)
            .ok_or(Errno::EINVAL)?;
        let t = self.posix.lock()[i].take().ok_or(Errno::EINVAL)?;
        t.remove();
        Ok(())
    }

    /// `realtimer_gettime`.
    pub(crate) fn gettime(&self, id: i32) -> Result<Itimerspec, Errno> {
        self.with_timer(id, |t| {
            let cts = crate::syscall::clock_ns(t.clock)?;
            let st = t.st.lock();
            let value = if st.value == 0 {
                0
            } else {
                st.value.saturating_sub(cts).max(1)
            };
            Ok(Itimerspec {
                it_interval: ns_ts(st.interval),
                it_value: ns_ts(value),
            })
        })?
    }

    /// `realtimer_settime`: the old value.
    pub(crate) fn settime(
        &self,
        id: i32,
        flags: u32,
        val: &Itimerspec,
    ) -> Result<Itimerspec, Errno> {
        let fix = |ts: &Timespec| -> Result<u64, Errno> {
            let ns = ts_ns(ts)?;
            Ok(if ts.tv_sec == 0 && ns != 0 && ns < TICK {
                TICK
            } else {
                ns
            })
        };
        let value = fix(&val.it_value)?;
        let interval = if value != 0 {
            fix(&val.it_interval)?
        } else {
            0
        };
        let old = self.gettime(id)?;
        self.with_timer(id, |t| {
            let cts = crate::syscall::clock_ns(t.clock)?;
            let mut st = t.st.lock();
            st.interval = interval;
            st.held = false;
            if value != 0 {
                st.value = if flags & abi::event::TIMER_ABSTIME == 0 {
                    cts.saturating_add(value)
                } else {
                    value
                };
                if !st.firing {
                    t.arm(st.value);
                }
            } else {
                st.value = 0;
                t.callout.stop();
            }
            Ok(old)
        })?
    }

    /// `kern_ktimer_getoverrun`.
    pub(crate) fn getoverrun(&self, id: i32) -> Result<i32, Errno> {
        self.with_timer(id, |t| t.st.lock().overrun_last)
    }

    /// `itimers_exit`: everything goes.
    pub(crate) fn exit(&self) {
        for which in 0..3 {
            self.setitimer(which, 0, 0);
        }
        self.st.lock().cpu_held = false;
        self.real.drain();
        self.cpu.drain();
        self.exec();
    }

    /// `itimers_exec`: POSIX timers go; interval timers stay.
    pub(crate) fn exec(&self) {
        let gone: Vec<_> = self
            .posix
            .lock()
            .iter_mut()
            .filter_map(Option::take)
            .collect();
        for t in &gone {
            t.remove();
        }
    }
}
