// SPDX-License-Identifier: BSD-2-Clause
//! A fence that someone finishes by hand, once: [`completion`] gives the
//! [`Completer`], which is the right to finish it, and the [`Completion`]
//! that others wait on. Finishing uses the right up, so it can not happen
//! twice; losing it (an early return, a queue torn down with the job in it)
//! fails the fence, so no one is left waiting. What neither covers is a
//! right that is kept for ever, which is why whoever holds one for a device
//! also keeps a deadline.
//!
//! The fences of a ring that counts its jobs in memory have no such right to
//! hand out: they look at the ring's number (docs/graphics/overview.md §5.3).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicI32, Ordering};

use abi::errno::Errno;
use sched::{Interrupted, Sleepable};
use sync::SpinLock;
use vfs::event::Wake;

use crate::syncobj::{Fence, wait_for_word, wait_for_word_or_signal};

/// [`Completion::state`]: not finished. A failure is its error, negative.
const PENDING: i32 = 0;
/// [`Completion::state`]: finished well.
const DONE: i32 = 1;

/// The fence's side: whether it has finished, and how.
pub struct Completion {
    state: AtomicI32,
    waiters: SpinLock<Vec<Arc<dyn Wake>>>,
}

impl core::fmt::Debug for Completion {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Completion({})", self.state.load(Ordering::Relaxed))
    }
}

/// The right to finish a [`Completion`], used up by doing so. Dropped
/// without it, the fence fails with `ECANCELED`.
#[must_use = "dropping it fails the fence"]
#[derive(Debug)]
pub struct Completer(Arc<Completion>);

/// A fence, and the right to finish it.
pub fn completion() -> (Completer, Arc<Completion>) {
    let fence = Arc::new(Completion {
        state: AtomicI32::new(PENDING),
        waiters: SpinLock::new(Vec::new()),
    });
    (Completer(Arc::clone(&fence)), fence)
}

impl Completer {
    /// The work is done. Wakes the waiters, so no lock of theirs is held;
    /// takes none that is held while allocating.
    pub fn complete(self) {
        self.0.finish(DONE);
    }

    /// The work will not be done, or not well.
    pub fn fail(self, why: Errno) {
        // The kernel's own codes are negative, and one of them is `-DONE`.
        self.0.finish(-why.get().max(Errno::EPERM.get()));
    }

    /// Whether no one has the fence any more: finishing it would tell no
    /// one.
    #[must_use]
    pub fn is_unwatched(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
}

impl Drop for Completer {
    fn drop(&mut self) {
        // `complete` and `fail` end here as well, with nothing left to do.
        if self.0.state.load(Ordering::Relaxed) == PENDING {
            self.0.finish(-Errno::ECANCELED.get());
        }
    }
}

impl Completion {
    fn finish(&self, state: i32) {
        self.state.store(state, Ordering::Release);
        self.wake();
    }

    fn wake(&self) {
        // Woken outside the lock: a waiter looks at the fence again.
        let waiters = core::mem::take(&mut *self.waiters.lock());
        for w in waiters {
            w.wake();
        }
    }
}

impl Fence for Completion {
    fn signaled(&self) -> bool {
        self.state.load(Ordering::Acquire) != PENDING
    }

    fn outcome(&self) -> Option<Result<(), Errno>> {
        match self.state.load(Ordering::Acquire) {
            PENDING => None,
            DONE => Some(Ok(())),
            e => Some(Err(Errno::from_raw(-e).unwrap_or(Errno::EIO))),
        }
    }

    fn wait(&self, s: &Sleepable, ns: u64) -> bool {
        wait_for_word(self, s, ns)
    }

    fn wait_interruptible(&self, s: &Sleepable, ns: u64) -> Result<bool, Interrupted> {
        wait_for_word_or_signal(self, s, ns)
    }

    fn register(&self, w: &Arc<dyn Wake>) {
        {
            let mut waiters = self.waiters.lock();
            // One who asks again, as the sleepers do, is told once.
            if !waiters.iter().any(|o| Arc::ptr_eq(o, w)) {
                waiters.push(Arc::clone(w));
            }
        }
        // It may have finished, and woken the others, before this one was
        // among them.
        if self.signaled() {
            self.wake();
        }
    }
}
