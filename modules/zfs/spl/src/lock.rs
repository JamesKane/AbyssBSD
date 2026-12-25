// SPDX-License-Identifier: BSD-2-Clause
//! The C's locks and condition variables (docs/storage/zfs.md §4.2): `kmutex_t`, `krwlock_t`,
//! `kcondvar_t` and the mount's `rmslock` are storage the C owns, with the kernel's lock in it.
//!
//! The witness does not record them: ZFS holds more at once than a thread's list has room for,
//! in orders no levels describe. Sleeping where it is not allowed is still caught.
//!
//! Behavior reference: `mutex(9F)`, `rwlock(9F)`, `condvar(9F)`; sys/kern/kern_condvar.c.

use core::ffi::{c_char, c_int, c_long, c_void};
use core::mem::MaybeUninit;

use sched::lock::{LockClass, RawCv, RawMutex, RawSx};
use sched::{CView, Sleepable, Waited};

use crate::queue::timed_wait_result;
use crate::time::{now_ns, ticks_to_ns};

static MUTEX: LockClass = LockClass::new_untracked("zfs mutex");
static RWLOCK: LockClass = LockClass::new_untracked("zfs rwlock");
static RMSLOCK: LockClass = LockClass::new_untracked("zfs rmslock");

// The C's storage is `uint64_t[8]`, `[12]`, `[6]` and `[12]` (sys/mutex.h and the rest,
// whose sizes modules/ktest-spl/c/spltest.c asserts).
const _: () = assert!(size_of::<RawMutex>() <= 64 && align_of::<RawMutex>() <= 8);
const _: () = assert!(size_of::<RawSx>() <= 96 && align_of::<RawSx>() <= 8);
const _: () = assert!(size_of::<RawCv>() <= 48 && align_of::<RawCv>() <= 8);

/// Every lock operation of the C's is in a thread that may sleep.
fn sleepable() -> Sleepable {
    // SAFETY: C's contract for these names: thread context, where sleeping is allowed.
    unsafe { Sleepable::assume() }
}

#[unsafe(no_mangle)]
extern "C" fn mutex_init(
    mutex: &mut MaybeUninit<RawMutex>,
    _name: *const c_char,
    _type: c_int,
    _cookie: *const c_void,
) {
    mutex.write(RawMutex::new(&MUTEX));
}

#[unsafe(no_mangle)]
extern "C" fn mutex_destroy(mutex: &RawMutex) {
    mutex.retire();
}

#[unsafe(no_mangle)]
extern "C" fn mutex_enter(mutex: &RawMutex) {
    mutex.lock(&sleepable());
}

/// The nesting level is for a lock checker, which these are not recorded by.
#[unsafe(no_mangle)]
extern "C" fn mutex_enter_nested(mutex: &RawMutex, _level: c_int) {
    mutex.lock(&sleepable());
}

/// 0, or `EINTR` if a signal comes while the thread waits. The kernel's mutex has no
/// interruptible sleep, so this waits by looking.
#[unsafe(no_mangle)]
extern "C" fn mutex_enter_interruptible(mutex: &RawMutex) -> c_int {
    while !mutex.try_lock() {
        if sched::current().is_interrupted() {
            return abi::errno::Errno::EINTR as c_int;
        }
        crate::time::sleep_ns(1_000_000);
    }
    0
}

#[unsafe(no_mangle)]
extern "C" fn mutex_tryenter(mutex: &RawMutex) -> c_int {
    mutex.try_lock().into()
}

#[unsafe(no_mangle)]
extern "C" fn mutex_exit(mutex: &RawMutex) {
    mutex.unlock();
}

#[unsafe(no_mangle)]
extern "C" fn mutex_owner(mutex: &RawMutex) -> *const CView {
    mutex.owner()
}

#[unsafe(no_mangle)]
extern "C" fn mutex_owned(mutex: &RawMutex) -> c_int {
    mutex.is_mine().into()
}

/// `krw_t`.
const RW_WRITER: c_int = 0;

/// In a debug build, a thread that waits to read-lock a lock it already reads panics: behind
/// a waiting writer it would never get it. The holds are kept in a table of fixed size, which
/// drops what does not fit.
#[cfg(debug_assertions)]
pub(crate) mod reads {
    use sync::SpinLock;

    const SLOTS: usize = 1024;
    /// How far from its own slot a hold may be.
    const PROBES: usize = 16;

    /// A thread, a lock it reads, and how many times over; free when the thread is 0.
    static HELD: SpinLock<[(usize, usize, u32); SLOTS]> = SpinLock::new([(0, 0, 0); SLOTS]);

    fn slots(thread: usize, lock: usize) -> impl Iterator<Item = usize> {
        let at = (thread >> 4) ^ (lock >> 3);
        (0..PROBES).map(move |i| (at + i) % SLOTS)
    }

    fn me() -> usize {
        sched::current().c_view().addr()
    }

    /// Drops an exiting thread's holds, whose address the next thread may have.
    pub(crate) fn forget(thread: usize) {
        for held in HELD.lock().iter_mut().filter(|held| held.0 == thread) {
            *held = (0, 0, 0);
        }
    }

    /// Before a read lock that may wait.
    pub(super) fn check(lock: usize) {
        let me = me();
        let held = HELD.lock();
        let again = slots(me, lock).any(|i| held[i].0 == me && held[i].1 == lock);
        drop(held);
        assert!(!again, "zfs: a thread read-locks a lock it already reads");
    }

    pub(super) fn taken(lock: usize) {
        let me = me();
        let mut held = HELD.lock();
        let found = slots(me, lock)
            .find(|&i| held[i].0 == me && held[i].1 == lock)
            .or_else(|| slots(me, lock).find(|&i| held[i].0 == 0));
        if let Some(i) = found {
            held[i] = (me, lock, held[i].2 + 1);
        }
    }

    pub(super) fn left(lock: usize) {
        let me = me();
        let mut held = HELD.lock();
        if let Some(i) = slots(me, lock).find(|&i| held[i].0 == me && held[i].1 == lock) {
            held[i].2 -= 1;
            if held[i].2 == 0 {
                held[i] = (0, 0, 0);
            }
        }
    }
}

#[cfg(not(debug_assertions))]
pub(crate) mod reads {
    pub(crate) fn forget(_: usize) {}
    pub(super) fn check(_: usize) {}
    pub(super) fn taken(_: usize) {}
    pub(super) fn left(_: usize) {}
}

#[unsafe(no_mangle)]
extern "C" fn rw_init(
    lock: &mut MaybeUninit<RawSx>,
    _name: *const c_char,
    _type: c_int,
    _cookie: *const c_void,
) {
    lock.write(RawSx::new(&RWLOCK));
}

#[unsafe(no_mangle)]
extern "C" fn rw_destroy(lock: &RawSx) {
    lock.retire();
}

#[unsafe(no_mangle)]
extern "C" fn rw_enter(lock: &RawSx, rw: c_int) {
    if rw == RW_WRITER {
        lock.write(&sleepable());
    } else {
        reads::check(core::ptr::from_ref(lock).addr());
        lock.read(&sleepable());
        reads::taken(core::ptr::from_ref(lock).addr());
    }
}

#[unsafe(no_mangle)]
extern "C" fn rw_tryenter(lock: &RawSx, rw: c_int) -> c_int {
    let taken = if rw == RW_WRITER {
        lock.try_write()
    } else {
        let taken = lock.try_read();
        if taken {
            reads::taken(core::ptr::from_ref(lock).addr());
        }
        taken
    };
    taken.into()
}

/// Always fails, which callers allow for: they drop the lock and take it again.
#[unsafe(no_mangle)]
extern "C" fn rw_tryupgrade(_lock: &RawSx) -> c_int {
    0
}

#[unsafe(no_mangle)]
extern "C" fn rw_downgrade(lock: &RawSx) {
    lock.downgrade();
    reads::taken(core::ptr::from_ref(lock).addr());
}

#[unsafe(no_mangle)]
extern "C" fn rw_exit(lock: &RawSx) {
    if !lock.is_write_mine() {
        reads::left(core::ptr::from_ref(lock).addr());
    }
    lock.unlock();
}

#[unsafe(no_mangle)]
extern "C" fn rw_read_held(lock: &RawSx) -> c_int {
    lock.is_read_held().into()
}

#[unsafe(no_mangle)]
extern "C" fn rw_write_held(lock: &RawSx) -> c_int {
    lock.is_write_mine().into()
}

#[unsafe(no_mangle)]
extern "C" fn rw_lock_held(lock: &RawSx) -> c_int {
    (lock.is_write_mine() || lock.is_read_held()).into()
}

#[unsafe(no_mangle)]
extern "C" fn rw_owner(lock: &RawSx) -> *const CView {
    lock.writer()
}

#[unsafe(no_mangle)]
extern "C" fn rms_init(lock: &mut MaybeUninit<RawSx>, _name: *const c_char) {
    lock.write(RawSx::new(&RMSLOCK));
}

#[unsafe(no_mangle)]
extern "C" fn rms_destroy(lock: &RawSx) {
    lock.retire();
}

#[unsafe(no_mangle)]
extern "C" fn rms_rlock(lock: &RawSx) {
    lock.read(&sleepable());
}

#[unsafe(no_mangle)]
extern "C" fn rms_try_rlock(lock: &RawSx) -> c_int {
    lock.try_read().into()
}

#[unsafe(no_mangle)]
extern "C" fn rms_runlock(lock: &RawSx) {
    lock.unlock();
}

#[unsafe(no_mangle)]
extern "C" fn rms_wlock(lock: &RawSx) {
    lock.write(&sleepable());
}

#[unsafe(no_mangle)]
extern "C" fn rms_wunlock(lock: &RawSx) {
    lock.unlock();
}

#[unsafe(no_mangle)]
extern "C" fn rms_unlock(lock: &RawSx) {
    lock.unlock();
}

#[unsafe(no_mangle)]
extern "C" fn rms_rowned(lock: &RawSx) -> c_int {
    lock.is_read_held().into()
}

#[unsafe(no_mangle)]
extern "C" fn rms_wowned(lock: &RawSx) -> c_int {
    lock.is_write_mine().into()
}

#[unsafe(no_mangle)]
extern "C" fn rms_owned_any(lock: &RawSx) -> c_int {
    (lock.is_write_mine() || lock.is_read_held()).into()
}

#[unsafe(no_mangle)]
extern "C" fn cv_init(
    cv: &mut MaybeUninit<RawCv>,
    _name: *const c_char,
    _type: c_int,
    _cookie: *const c_void,
) {
    cv.write(RawCv::new());
}

#[unsafe(no_mangle)]
extern "C" fn cv_destroy(cv: &RawCv) {
    cv.retire();
}

#[unsafe(no_mangle)]
extern "C" fn cv_signal(cv: &RawCv) {
    cv.signal();
}

#[unsafe(no_mangle)]
extern "C" fn cv_broadcast(cv: &RawCv) {
    cv.broadcast();
}

#[unsafe(no_mangle)]
extern "C" fn cv_wait(cv: &RawCv, mutex: &RawMutex) {
    cv.wait(&sleepable(), mutex, None, false);
}

#[unsafe(no_mangle)]
extern "C" fn cv_wait_io(cv: &RawCv, mutex: &RawMutex) {
    cv_wait(cv, mutex);
}

#[unsafe(no_mangle)]
extern "C" fn cv_wait_idle(cv: &RawCv, mutex: &RawMutex) {
    cv_wait(cv, mutex);
}

/// 0 if a signal interrupted the wait, else 1.
#[unsafe(no_mangle)]
extern "C" fn cv_wait_sig(cv: &RawCv, mutex: &RawMutex) -> c_int {
    let how = cv.wait(&sleepable(), mutex, None, true);
    (how != Waited::Interrupted).into()
}

#[unsafe(no_mangle)]
extern "C" fn cv_wait_io_sig(cv: &RawCv, mutex: &RawMutex) -> c_int {
    cv_wait_sig(cv, mutex)
}

/// Waits `ns` more nanoseconds: -1 when they pass, 0 for a signal, 1 when woken.
fn timed(cv: &RawCv, mutex: &RawMutex, ns: u64, interruptible: bool) -> c_int {
    if ns == 0 {
        return -1;
    }
    let how = cv.wait(&sleepable(), mutex, Some(ns), interruptible);
    timed_wait_result(how == Waited::TimedOut, how == Waited::Interrupted)
}

/// The nanoseconds until the tick `deadline`.
fn until_tick(deadline: c_long) -> u64 {
    ticks_to_ns(deadline.saturating_sub(crate::time::lbolt()))
}

#[unsafe(no_mangle)]
extern "C" fn cv_timedwait(cv: &RawCv, mutex: &RawMutex, deadline: c_long) -> c_long {
    timed(cv, mutex, until_tick(deadline), false).into()
}

#[unsafe(no_mangle)]
extern "C" fn cv_timedwait_io(cv: &RawCv, mutex: &RawMutex, deadline: c_long) -> c_long {
    cv_timedwait(cv, mutex, deadline)
}

#[unsafe(no_mangle)]
extern "C" fn cv_timedwait_idle(cv: &RawCv, mutex: &RawMutex, deadline: c_long) -> c_long {
    cv_timedwait(cv, mutex, deadline)
}

#[unsafe(no_mangle)]
extern "C" fn cv_timedwait_sig(cv: &RawCv, mutex: &RawMutex, deadline: c_long) -> c_long {
    timed(cv, mutex, until_tick(deadline), true).into()
}

/// sys/condvar.h.
const CALLOUT_FLAG_ABSOLUTE: c_int = 2;

/// The nanoseconds a `_hires` wait lasts: `time` is from now, or a `gethrtime` when `flag`
/// says it is absolute. The resolution asked for is the timer's own business.
fn hires(time: i64, flag: c_int) -> u64 {
    let now = if flag & CALLOUT_FLAG_ABSOLUTE != 0 {
        now_ns()
    } else {
        0
    };
    u64::try_from(time).unwrap_or(0).saturating_sub(now)
}

#[unsafe(no_mangle)]
extern "C" fn cv_timedwait_hires(
    cv: &RawCv,
    mutex: &RawMutex,
    time: i64,
    _resolution: i64,
    flag: c_int,
) -> c_long {
    timed(cv, mutex, hires(time, flag), false).into()
}

#[unsafe(no_mangle)]
extern "C" fn cv_timedwait_idle_hires(
    cv: &RawCv,
    mutex: &RawMutex,
    time: i64,
    resolution: i64,
    flag: c_int,
) -> c_long {
    cv_timedwait_hires(cv, mutex, time, resolution, flag)
}

#[unsafe(no_mangle)]
extern "C" fn cv_timedwait_sig_hires(
    cv: &RawCv,
    mutex: &RawMutex,
    time: i64,
    _resolution: i64,
    flag: c_int,
) -> c_long {
    timed(cv, mutex, hires(time, flag), true).into()
}
