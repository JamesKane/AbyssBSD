// SPDX-License-Identifier: BSD-2-Clause
//! Commits whose pictures are still being drawn. A program that need not wait for the frame
//! does not wait for the drawing either (`drm_atomic_helper_commit`): the new state counts at
//! once, a thread waits, and then programs the display. Until then the controllers it reaches
//! are busy, as they are until a frame shows a commit.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use sched::{Sleepable, WaitQueue};
use sync::SpinLock;

use crate::card::Card;
use crate::commit::{DRAWN_WAIT_NS, Work};
use crate::kms::{Fb, Kms};

/// A commit to carry out once its pictures are drawn.
pub(crate) struct Later {
    pub(crate) card: Arc<Card>,
    pub(crate) work: Work,
    pub(crate) waits: Vec<Arc<dyn crate::Fence>>,
    /// What the planes show until then.
    pub(crate) before: Vec<Option<Arc<Fb>>>,
}

/// How many there are, and what is to follow the last.
#[derive(Debug, Default)]
pub(crate) struct Outstanding {
    count: usize,
    /// The last client went ([`crate::DrmDriver::last_close`]).
    closed: bool,
}

/// A controller's thread, there from its first such commit on.
pub struct Worker {
    queue: SpinLock<VecDeque<Later>>,
    bell: WaitQueue,
    started: AtomicBool,
    leave: AtomicBool,
}

impl core::fmt::Debug for Worker {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Worker({} waiting)", self.queue.lock().len())
    }
}

impl Default for Worker {
    fn default() -> Self {
        Self {
            queue: SpinLock::new(VecDeque::new()),
            bell: WaitQueue::new(),
            started: AtomicBool::new(false),
            leave: AtomicBool::new(false),
        }
    }
}

impl Worker {
    /// Whether there is a thread, started now if there was none.
    fn is_there(self: &Arc<Self>) -> bool {
        if self.leave.load(Ordering::Acquire) {
            return false;
        }
        if self.started.swap(true, Ordering::AcqRel) {
            return true;
        }
        let there = self.start();
        self.started.store(there, Ordering::Release);
        there
    }

    #[cfg(not(test))]
    fn start(self: &Arc<Self>) -> bool {
        let me = Arc::clone(self);
        let run = move |s: &Sleepable| {
            loop {
                let leaves = || me.leave.load(Ordering::Acquire);
                me.bell
                    .wait_until(s, || leaves() || !me.queue.lock().is_empty());
                if !me.next(s) && leaves() {
                    return;
                }
            }
        };
        sched::spawn("drm commits", sched::Priority::KERNEL, run).is_ok()
    }

    /// A host test has no threads of the kernel's: it calls [`Worker::next`].
    #[cfg(test)]
    fn start(self: &Arc<Self>) -> bool {
        let _ = self;
        true
    }

    /// Carries out the next one; whether there was any.
    pub(crate) fn next(&self, s: &Sleepable) -> bool {
        let next = self.queue.lock().pop_front();
        let Some(l) = next else { return false };
        for f in &l.waits {
            // One that hangs is ended by its driver; a buffer nobody drew
            // well is shown as it is.
            let _ = f.wait(s, DRAWN_WAIT_NS);
        }
        let card = Arc::clone(&l.card);
        if let Some(k) = card.driver().kms() {
            k.carry_out_late(s, l);
        }
        true
    }

    fn dismiss(&self) {
        self.leave.store(true, Ordering::Release);
        self.bell.wake_all();
    }
}

impl Kms {
    /// The thread for commits to controller `crtc`, if it can be had.
    pub(crate) fn worker(&self, crtc: usize) -> Option<Arc<Worker>> {
        let w = self.workers.get(crtc)?;
        w.is_there().then(|| Arc::clone(w))
    }

    /// Gives `later` to `worker`. The caller has the commit lock.
    pub(crate) fn put_off(&self, worker: &Worker, later: Later) {
        self.outstanding.lock().count += 1;
        let planes = Self::planes_of(&later.work);
        for i in &later.work.touched {
            self.rt[*i].lock().late = Some(planes);
        }
        worker.queue.lock().push_back(later);
        worker.bell.wake_all();
    }

    fn carry_out_late(&self, s: &Sleepable, l: Later) {
        let Later {
            card,
            mut work,
            before,
            ..
        } = l;
        let touched = core::mem::take(&mut work.touched);
        {
            let _guard = self.commit_lock.lock(s);
            self.carry_out(card.driver().as_ref(), s, &work);
            let closed = {
                let mut o = self.outstanding.lock();
                o.count -= 1;
                o.count == 0 && core::mem::take(&mut o.closed)
            };
            // Unless another client drives the display by now.
            if closed && !card.is_driven() {
                card.driver().last_close();
            }
            self.await_frame(&work.new, work.id, &touched, work.events);
            for i in &touched {
                self.rt[*i].lock().late = None;
            }
        }
        // The display goes from these to the new ones; its driver keeps
        // what it still reads.
        drop(before);
        self.listen(&touched);
        self.done.wake_all();
    }

    /// The last client went: has `driver` bring the console back, after what is
    /// still to be shown.
    pub(crate) fn close_after(&self, driver: &dyn crate::DrmDriver) {
        {
            let mut o = self.outstanding.lock();
            if o.count != 0 {
                o.closed = true;
                return;
            }
        }
        driver.last_close();
    }

    /// Waits until no commit is outstanding; whether none is.
    pub(crate) fn settle(&self, s: &Sleepable) -> bool {
        let none = || self.outstanding.lock().count == 0;
        none() || self.wait(s, none).is_ok()
    }

    /// Sends the threads away once they are done, and waits for that.
    pub(crate) fn dismiss(&self, s: &Sleepable) {
        {
            // None is given anything once it was told to leave.
            let _guard = self.commit_lock.lock(s);
            self.workers.iter().for_each(|w| w.dismiss());
        }
        #[cfg(not(test))]
        self.done
            .wait_until(s, || self.outstanding.lock().count == 0);
        #[cfg(test)]
        while !self.settle(s) {}
    }
}
