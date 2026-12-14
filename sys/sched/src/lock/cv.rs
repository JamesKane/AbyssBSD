// SPDX-License-Identifier: BSD-2-Clause
//! Condition variables over [`RawMutex`], in storage a C caller owns (`kcondvar_t`).
//!
//! A count of wakeups stands for "atomically": a waiter reads it with the mutex held, leaves
//! the mutex, and sleeps only while the count is unchanged, which the queue checks with its
//! lock held. Those who read the count before a signal are queued ahead of any who read it
//! after, so waking the longest waiter wakes one the signal was for.
//!
//! Behavior reference: sys/kern/kern_condvar.c (`condvar(9)`).

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::RawMutex;
use crate::{Sleepable, WaitQueue, Waited};

/// A condition variable.
///
/// [`retire`](RawCv::retire) waits out waiters, not signallers: whoever signals one that
/// another thread may destroy does so holding the mutex its waiters give.
#[derive(Debug)]
pub struct RawCv {
    queue: WaitQueue,
    wakeups: AtomicU64,
    /// Waiters that may still touch this ([`RawCv::retire`]).
    inside: AtomicUsize,
}

impl RawCv {
    /// A condition variable nobody waits on.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            queue: WaitQueue::new(),
            wakeups: AtomicU64::new(0),
            inside: AtomicUsize::new(0),
        }
    }

    /// Leaves `mutex`, sleeps until a signal or broadcast, `ns` nanoseconds pass, or (if
    /// `interruptible`) the thread is interrupted, and takes `mutex` again. As any condition
    /// variable's, a return of [`Waited::Done`] may be spurious.
    ///
    /// # Panics
    ///
    /// If the running thread does not hold `mutex`.
    pub fn wait(
        &self,
        s: &Sleepable,
        mutex: &RawMutex,
        ns: Option<u64>,
        interruptible: bool,
    ) -> Waited {
        self.inside.fetch_add(1, Ordering::Relaxed);
        let before = self.wakeups.load(Ordering::SeqCst);
        mutex.unlock();
        let how = crate::wait_for(
            s,
            &self.queue,
            &mut || self.wakeups.load(Ordering::SeqCst) != before,
            ns,
            interruptible,
        );
        // The last touch of this: the variable may be destroyed by now's holder of `mutex`.
        self.inside.fetch_sub(1, Ordering::Release);
        mutex.lock(s);
        how
    }

    /// Wakes one waiter.
    pub fn signal(&self) {
        self.wakeups.fetch_add(1, Ordering::SeqCst);
        self.queue.wake_one();
    }

    /// Wakes every waiter.
    pub fn broadcast(&self) {
        self.wakeups.fetch_add(1, Ordering::SeqCst);
        self.queue.wake_all();
    }

    /// Waits until the waiters that were woken are done with the variable, after which its
    /// storage may be freed or used again. The caller must not have anyone still asleep on it.
    pub fn retire(&self) {
        while self.inside.load(Ordering::Acquire) != 0 {
            crate::yield_now();
        }
    }
}

impl Default for RawCv {
    fn default() -> Self {
        Self::new()
    }
}
