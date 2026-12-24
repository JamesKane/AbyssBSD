// SPDX-License-Identifier: BSD-2-Clause
//! The thread that does what must sleep and has nobody to do it: it watches
//! the hot-plug lines, and brings the console's mode back when a client has
//! gone.

use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicBool, Ordering};

use sched::{Sleepable, WaitQueue};

use crate::card::Card;

/// How often the ports are looked at while one is waited for, or none of them
/// can tell by itself.
const SOON_NS: u64 = 1_000_000_000;
/// And how often otherwise, should a word from one be lost.
const LATE_NS: u64 = 10_000_000_000;

/// What wakes the worker.
#[derive(Debug)]
pub(crate) struct Bell {
    queue: WaitQueue,
    rung: AtomicBool,
    leave: AtomicBool,
    /// No worker runs.
    gone: AtomicBool,
}

impl Bell {
    pub(crate) const fn new() -> Self {
        Self {
            queue: WaitQueue::new(),
            rung: AtomicBool::new(false),
            leave: AtomicBool::new(false),
            gone: AtomicBool::new(true),
        }
    }

    pub(crate) fn ring(&self) {
        // Release: the worker sees what it was rung for.
        self.rung.store(true, Ordering::Release);
        self.queue.wake_all();
    }

    /// Sends the worker away, and waits for the end of its round.
    pub(crate) fn dismiss(&self, s: &Sleepable) {
        self.leave.store(true, Ordering::Release);
        self.ring();
        while !self.gone.load(Ordering::Acquire) {
            bus::manager().sleep_ms(s, 1);
        }
    }
}

/// Starts the worker for `card`; whether it did.
pub(crate) fn start(card: &Arc<Card>) -> bool {
    let bell = card.bell();
    bell.gone.store(false, Ordering::Release);
    let me: Weak<Card> = Arc::downgrade(card);
    let mut watch = card.watch();
    let mut period = SOON_NS;
    let spawned = sched::spawn("i915 display", sched::Priority::KERNEL, move |s| {
        while let Some(card) = me.upgrade() {
            let bell = Arc::clone(card.bell());
            drop(card);
            let rung = || bell.rung.load(Ordering::Acquire);
            let _ = bus::manager().wait_timeout(s, &bell.queue, &mut { rung }, period);
            bell.rung.store(false, Ordering::Release);
            if !bell.leave.load(Ordering::Acquire)
                && let Some(card) = me.upgrade()
            {
                period = if card.round(s, &mut watch) {
                    SOON_NS
                } else {
                    LATE_NS
                };
                continue;
            }
            bell.gone.store(true, Ordering::Release);
            return;
        }
    });
    if spawned.is_err() {
        bell.gone.store(true, Ordering::Release);
    }
    spawned.is_ok()
}
