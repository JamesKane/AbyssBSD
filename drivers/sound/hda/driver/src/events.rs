// SPDX-License-Identifier: BSD-2-Clause
//! Who the controller's interrupt tells: a sound device's thread that a block of its stream
//! went by, and a function group's jack thread that a codec has something to say.
//!
//! The interrupt handler only acknowledges and wakes. The responses themselves are read by a
//! thread, as the response ring is under a lock that commands sleep on.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hda::intr::Enabled;
use sched::WaitQueue;
use sync::SpinLock;

/// A sound device's streams tell its thread here.
#[derive(Debug)]
pub(crate) struct Signal {
    /// A block completed since the thread last looked.
    pub(crate) fired: AtomicBool,
    pub(crate) wake: WaitQueue,
}

impl Signal {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            fired: AtomicBool::new(false),
            wake: WaitQueue::new(),
        })
    }
}

/// A function group listens here for its codec.
#[derive(Debug)]
pub(crate) struct Ear {
    /// The codec's address.
    cad: u8,
    /// Responses may be waiting in the ring.
    pub(crate) arrived: AtomicBool,
    /// The tags of the unsolicited responses that came, a bit each.
    pub(crate) heard: AtomicU64,
    pub(crate) wake: WaitQueue,
}

impl Ear {
    pub(crate) fn new(cad: u8) -> Arc<Self> {
        Arc::new(Self {
            cad,
            arrived: AtomicBool::new(false),
            heard: AtomicU64::new(0),
            wake: WaitQueue::new(),
        })
    }

    /// Whether the listener has something to do.
    pub(crate) fn news(&self) -> bool {
        self.arrived.load(Ordering::Acquire) || self.heard.load(Ordering::Acquire) != 0
    }

    fn look(&self) {
        self.arrived.store(true, Ordering::Release);
        self.wake.wake_all();
    }
}

/// One controller's listeners, and what it may interrupt for.
#[derive(Debug)]
pub(crate) struct Events {
    /// The interrupt handler is installed.
    pub(crate) installed: AtomicBool,
    /// What `INTCTL` has. Its lock is held for the register's write too.
    pub(crate) enabled: SpinLock<Enabled>,
    /// By stream descriptor.
    signals: SpinLock<Vec<Option<Arc<Signal>>>>,
    ears: SpinLock<Vec<Arc<Ear>>>,
}

impl Events {
    pub(crate) fn new(streams: usize) -> Self {
        Self {
            installed: AtomicBool::new(false),
            enabled: SpinLock::new(Enabled::default()),
            signals: SpinLock::new(alloc::vec![None; streams]),
            ears: SpinLock::new(Vec::new()),
        }
    }

    /// Stream descriptor `index` tells `signal`, or nobody.
    pub(crate) fn assign(&self, index: usize, signal: Option<Arc<Signal>>) {
        let old = match self.signals.lock().get_mut(index) {
            Some(slot) => core::mem::replace(slot, signal),
            None => signal,
        };
        // Outside the lock, which the interrupt handler takes.
        drop(old);
    }

    /// Stream descriptor `index` completed a block.
    pub(crate) fn block(&self, index: usize) {
        if let Some(Some(signal)) = self.signals.lock().get(index) {
            signal.fired.store(true, Ordering::Release);
            signal.wake.wake_all();
        }
    }

    pub(crate) fn listen(&self, ear: &Arc<Ear>) {
        let mut ears = self.ears.lock();
        ears.push(Arc::clone(ear));
    }

    pub(crate) fn unlisten(&self, ear: &Arc<Ear>) {
        self.ears.lock().retain(|e| !Arc::ptr_eq(e, ear));
    }

    /// Responses are in the ring, or the listeners are to look at how they get their news.
    pub(crate) fn responses(&self) {
        for ear in self.ears.lock().iter() {
            ear.look();
        }
    }

    /// Codec `cad` sent the unsolicited response `response`.
    pub(crate) fn unsolicited(&self, cad: u8, response: u32) {
        let tag = 1 << hda::intr::tag_of(response);
        for ear in self.ears.lock().iter().filter(|e| e.cad == cad) {
            ear.heard.fetch_or(tag, Ordering::AcqRel);
            ear.wake.wake_all();
        }
    }
}
