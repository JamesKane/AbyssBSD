// SPDX-License-Identifier: BSD-2-Clause
//! Who holds a disk, so that nothing writes it under a holder that must be alone with it: GEOM's
//! access counts, as far as they refuse anything (`g_access`).
//!
//! There are three holds. An open of a disk node for writing ([`Disk::hold_for_write`]). A
//! mount, a swap device or a dump device ([`Disk::claim_for_mount`]). And an exclusive claim
//! ([`Disk::claim`], `r1w1e1`), which ZFS takes on a pool's disks: it is refused while another
//! writes or mounts the disk, and while it lasts none of those begins. A disk and its partitions
//! hold each other off, as GEOM's partition class passes its consumers' counts down to the disk;
//! two partitions of one disk do not.
//!
//! Claims of one owner on one disk do not hold each other off, as one GEOM consumer's counts
//! do not: two pools share a spare disk. A claim of a disk and one of its partition do, whoever
//! owns them.
//!
//! Behavior reference: sys/geom/geom_subr.c (`g_access`), sys/geom/part/g_part.c
//! (`g_part_access`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use abi::errno::Errno;
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::SpinLock;

use crate::disk::Disk;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Write,
    /// An owner's exclusive claim, and whether it writes.
    Claim(&'static str, bool),
}

/// Told that a claimed disk was withdrawn.
pub trait Withdrawn: Send + Sync {
    /// The disk has gone: its requests fail from now on. Called once, from the thread
    /// withdrawing it, which may sleep; it must not give the claim up there.
    fn withdrawn(&self, s: &Sleepable);
}

static WATCH: LockClass = LockClass::new_untracked("disk claim watch");

/// A claim's watcher, taken away when the claim is given up.
type Watch = Arc<Mutex<Option<Arc<dyn Withdrawn>>>>;

struct Entry {
    id: u64,
    disk: Arc<Disk>,
    kind: Kind,
    watch: Option<Watch>,
}

/// Every hold but the mounts', which the disks themselves record; this lock guards those too.
static HOLDS: SpinLock<Vec<Entry>> = SpinLock::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

/// A hold on a disk, given up when dropped. One with a watcher is given up by
/// [`Hold::release`], which waits for a call in it.
pub struct Hold {
    id: u64,
    watch: Option<Watch>,
}

impl core::fmt::Debug for Hold {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Hold").field("id", &self.id).finish()
    }
}

impl Hold {
    /// Gives the hold up once no call of its watcher is running: none runs afterwards.
    pub fn release(self, s: &Sleepable) {
        if let Some(watch) = &self.watch {
            let old = watch.lock(s).take();
            drop(old);
        }
    }
}

impl Drop for Hold {
    #[inline]
    fn drop(&mut self) {
        self.leave();
    }
}

impl Hold {
    /// Takes the hold's entry away, if it is still there. What dropping one does, by a name
    /// a module can be given: a destructor has none.
    #[inline(never)]
    pub fn leave(&mut self) {
        let gone = {
            let mut holds = HOLDS.lock();
            let at = holds.iter().position(|e| e.id == self.id);
            at.map(|i| holds.swap_remove(i))
        };
        // Outside the lock: it may be the disk's last reference.
        drop(gone);
    }
}

/// Whether `a` is `b`, a partition of it, or holds it as one.
fn overlaps(a: &Arc<Disk>, b: &Arc<Disk>) -> bool {
    fn within(d: &Arc<Disk>, whole: &Arc<Disk>) -> bool {
        // By the index, which is read without copying the entry: a spin lock is held here.
        Arc::ptr_eq(d, whole) || d.partition_index().is_some_and(|(p, _)| within(p, whole))
    }
    within(a, b) || within(b, a)
}

fn add(holds: &mut Vec<Entry>, disk: &Arc<Disk>, kind: Kind, watch: Option<Watch>) -> Hold {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    holds.push(Entry {
        id,
        disk: Arc::clone(disk),
        kind,
        watch: watch.clone(),
    });
    Hold { id, watch }
}

impl Disk {
    /// Records an open of the disk's node for writing: `EPERM` while it is claimed, unless
    /// `anyway` (`kern.geom.debugflags` 0x10).
    pub fn hold_for_write(self: &Arc<Self>, anyway: bool) -> Result<Hold, Errno> {
        let mut holds = HOLDS.lock();
        if !anyway
            && holds
                .iter()
                .any(|e| matches!(e.kind, Kind::Claim(..)) && overlaps(&e.disk, self))
        {
            return Err(Errno::EPERM);
        }
        Ok(add(&mut holds, self, Kind::Write, None))
    }

    /// Claims the disk for `owner` alone, to write it if `writes`: `EPERM` while another writes
    /// it, mounts it or has claimed it (or its whole or a partition of it), `EROFS` to write a
    /// read-only one, `ENXIO` once it has gone. `watcher` is told if the disk is withdrawn
    /// while claimed.
    pub fn claim(
        self: &Arc<Self>,
        owner: &'static str,
        writes: bool,
        watcher: Option<Arc<dyn Withdrawn>>,
    ) -> Result<Hold, Errno> {
        // Made before the lock: it allocates.
        let watch = watcher.map(|w| Arc::new(Mutex::new(&WATCH, Some(w))));
        // Read before the lock: the list of disks has its own.
        let mounted: Vec<Arc<Disk>> = crate::disk::all()
            .into_iter()
            .filter(|d| overlaps(d, self))
            .collect();
        if crate::dump::overlaps(self) {
            return Err(Errno::EPERM);
        }
        let mut holds = HOLDS.lock();
        if self.is_gone() {
            return Err(Errno::ENXIO);
        }
        if writes && self.is_read_only() {
            return Err(Errno::EROFS);
        }
        // Edits of the table not yet committed hold the disk (`g_part`'s own open).
        if writes && self.table().is_some_and(|t| t.part.opened) {
            return Err(Errno::EPERM);
        }
        if mounted.iter().any(|d| d.is_mounted())
            || holds.iter().any(|e| {
                // Only the owner's own claim of this very disk is shared.
                let shared =
                    matches!(e.kind, Kind::Claim(o, _) if o == owner) && Arc::ptr_eq(&e.disk, self);
                !shared && overlaps(&e.disk, self)
            })
        {
            return Err(Errno::EPERM);
        }
        Ok(add(&mut holds, self, Kind::Claim(owner, writes), watch))
    }

    /// Whether the disk, its whole or a partition of it is claimed.
    #[must_use]
    pub fn is_claimed(self: &Arc<Self>) -> bool {
        HOLDS
            .lock()
            .iter()
            .any(|e| matches!(e.kind, Kind::Claim(..)) && overlaps(&e.disk, self))
    }

    /// The claims on exactly this disk: each one's owner, and whether it writes.
    #[must_use]
    pub fn claims(self: &Arc<Self>) -> Vec<(&'static str, bool)> {
        HOLDS
            .lock()
            .iter()
            .filter(|e| Arc::ptr_eq(&e.disk, self))
            .filter_map(|e| match e.kind {
                Kind::Claim(owner, writes) => Some((owner, writes)),
                Kind::Write => None,
            })
            .collect()
    }
}

/// Whether exactly this disk is claimed by one that writes it.
pub(crate) fn claimed_to_write(disk: &Arc<Disk>) -> bool {
    HOLDS
        .lock()
        .iter()
        .any(|e| matches!(e.kind, Kind::Claim(_, true)) && Arc::ptr_eq(&e.disk, disk))
}

/// Runs `f` with no claim being made, if none holds `disk`, its whole or a part of it.
pub(crate) fn unless_claimed<T>(disk: &Arc<Disk>, f: impl FnOnce() -> T) -> Option<T> {
    let holds = HOLDS.lock();
    let claimed = holds
        .iter()
        .any(|e| matches!(e.kind, Kind::Claim(..)) && overlaps(&e.disk, disk));
    (!claimed).then(f)
}

/// Tells whoever watches a claim on `gone` that it has been withdrawn.
pub(crate) fn tell_withdrawn(s: &Sleepable, gone: &Arc<Disk>) {
    let watches: Vec<Watch> = HOLDS
        .lock()
        .iter()
        .filter(|e| Arc::ptr_eq(&e.disk, gone))
        .filter_map(|e| e.watch.clone())
        .collect();
    for watch in watches {
        // Held over the call, so that a release waits for it.
        let held = watch.lock(s);
        if let Some(w) = held.as_ref() {
            w.withdrawn(s);
        }
    }
}
