// SPDX-License-Identifier: BSD-2-Clause
//! What `stop` waits for before it takes the hardware apart: every write of a trigger sysctl and
//! every thread that may touch the chip goes in through the [`Gate`], and none goes in once it is
//! closed. Without it a trigger or a thread could start an engine or the interrupt ring again
//! after `stop` had turned it off, with the memory it reads and writes about to be freed.

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use sched::{Sleepable, WaitQueue};

/// Work on the hardware, counted until the gate is closed.
#[derive(Debug, Default)]
pub(crate) struct Gate {
    closed: AtomicBool,
    inside: AtomicU32,
}

/// One piece of work inside the gate.
#[derive(Debug)]
pub(crate) struct Pass<'a>(&'a Gate);

impl Gate {
    /// Goes in; `None` once the gate is closed.
    pub(crate) fn enter(&self) -> Option<Pass<'_>> {
        // SeqCst, against `close`: either it sees this pass, or this sees it closed.
        self.inside.fetch_add(1, Ordering::SeqCst);
        let pass = Pass(self);
        (!self.closed.load(Ordering::SeqCst)).then_some(pass)
    }

    /// Closes the gate and waits for what is inside to come out.
    pub(crate) fn close(&self, s: &Sleepable) {
        self.closed.store(true, Ordering::SeqCst);
        let queue = WaitQueue::new();
        while self.inside.load(Ordering::SeqCst) != 0 {
            bus::manager().wait_timeout(s, &queue, &mut || false, 1_000_000);
        }
    }

    /// Opens it again.
    pub(crate) fn open(&self) {
        self.closed.store(false, Ordering::SeqCst);
    }
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        self.0.inside.fetch_sub(1, Ordering::SeqCst);
    }
}
