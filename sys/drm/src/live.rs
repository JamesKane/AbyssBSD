// SPDX-License-Identifier: BSD-2-Clause
//! What keeps a graphics driver's code reachable after its device has gone, and so what stops
//! its module from being unloaded (docs/drivers/modules.md §7.5).
//!
//! A driver's fences, buffer tags and the card itself are handed to the core, and the core hands
//! them on to user space as open files, buffers, synchronisation objects and sync files, which
//! may pass between cards and outlive any one of them. Following each into the driver that made
//! it would take every driver's help. Instead each such object counts itself here, and a module
//! is unloaded only when there are none ([`quiesce`]), which no driver can get wrong.
//!
//! A mapping is not counted: it holds the memory object the core made for the buffer, not the
//! buffer, and no code of the driver's is reached through it.

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Objects user space can hold.
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// Unloads under way: no file is opened while there is one.
static CLOSING: AtomicUsize = AtomicUsize::new(0);
/// Cards taken away whose last reference has not gone.
static RETIRED: AtomicUsize = AtomicUsize::new(0);

/// A field of every object user space can hold: counted while it exists.
///
/// The last field of its object, so that it is counted until the driver's parts are dropped.
#[derive(Debug)]
pub(crate) struct Live(());

impl Live {
    pub(crate) fn new() -> Self {
        // SeqCst, against `quiesce`: either it sees this object, or an open that made it sees
        // the unload.
        LIVE.fetch_add(1, Ordering::SeqCst);
        Self(())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whether an unload is under way, for an open to refuse itself.
pub(crate) fn closing() -> bool {
    CLOSING.load(Ordering::SeqCst) != 0
}

/// Held while a graphics driver's module is unloaded: no file is opened until it is dropped.
#[derive(Debug)]
pub struct Quiesce(());

impl Drop for Quiesce {
    fn drop(&mut self) {
        CLOSING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Stops further opens if user space holds nothing of any card: no open file, buffer,
/// synchronisation object or sync file. `None` while it holds something.
///
/// A card with no file open first lets go of what its last client left on the display, where its
/// driver can ([`crate::DrmDriver::release_display`]).
#[must_use]
pub fn quiesce(s: &sched::Sleepable) -> Option<Quiesce> {
    CLOSING.fetch_add(1, Ordering::SeqCst);
    let held = Quiesce(());
    for card in crate::cards() {
        card.release_display(s);
    }
    (LIVE.load(Ordering::SeqCst) == 0).then_some(held)
}

/// The cards taken away that something still refers to. A card's driver is dropped with it, so
/// its code must stay until this is zero.
#[must_use]
pub fn retired_cards() -> usize {
    RETIRED.load(Ordering::Acquire)
}

/// The last field of a card: counts it from [`Retired::retire`] until its driver is dropped.
#[derive(Debug, Default)]
pub(crate) struct Retired(AtomicBool);

impl Retired {
    /// Once, when the card is taken away.
    pub(crate) fn retire(&self) {
        if !self.0.swap(true, Ordering::AcqRel) {
            RETIRED.fetch_add(1, Ordering::AcqRel);
        }
    }
}

impl Drop for Retired {
    fn drop(&mut self) {
        if *self.0.get_mut() {
            // Release: what was dropped before is done with.
            RETIRED.fetch_sub(1, Ordering::AcqRel);
        }
    }
}
