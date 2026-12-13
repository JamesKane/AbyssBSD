// SPDX-License-Identifier: BSD-2-Clause
//! Contended acquisitions of sleepable locks, by class: how often a lock
//! was found held, how many backoff rounds were spun on it, and how often
//! its taker slept (FreeBSD's `LOCK_PROFILING`, much reduced). Only the
//! slow paths count, and only while the profiler asks ([`enable`]): the
//! counts are one table every CPU writes, and a contended lock that also
//! contends for the table is twice as slow (FreeBSD compiles its
//! profiling out). The profiler reports and clears the counts per
//! benchmark.

use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};

use sync::SpinLock;

use super::witness::LockClass;

/// Held while a slot's class is read through, and while classes are forgotten: a module's must
/// not be unmapped under a report.
static NAMES: SpinLock<()> = SpinLock::new(());

/// Classes counted at once; contention past that many goes uncounted.
const SLOTS: usize = 64;

struct Slot {
    class: AtomicPtr<LockClass>,
    taken: AtomicU64,
    spins: AtomicU64,
    sleeps: AtomicU64,
}

static SLOTS_IN_USE: [Slot; SLOTS] = [const {
    Slot {
        class: AtomicPtr::new(ptr::null_mut()),
        taken: AtomicU64::new(0),
        spins: AtomicU64::new(0),
        sleeps: AtomicU64::new(0),
    }
}; SLOTS];

/// Whether contention is counted.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Starts counting (the profiler, `abyss.prof`).
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

/// One contended acquisition under way: counted as it ends.
pub(super) struct Note {
    class: &'static LockClass,
    pub(super) spins: u64,
    pub(super) sleeps: u64,
}

impl Note {
    pub(super) fn new(class: &'static LockClass) -> Self {
        Self {
            class,
            spins: 0,
            sleeps: 0,
        }
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        if !ENABLED.load(Ordering::Relaxed) {
            return;
        }
        let want = ptr::from_ref(self.class).cast_mut();
        for s in &SLOTS_IN_USE {
            let found = match s.class.compare_exchange(
                ptr::null_mut(),
                want,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => true,
                Err(have) => have == want,
            };
            if found {
                s.taken.fetch_add(1, Ordering::Relaxed);
                s.spins.fetch_add(self.spins, Ordering::Relaxed);
                s.sleeps.fetch_add(self.sleeps, Ordering::Relaxed);
                return;
            }
        }
    }
}

/// Forgets the classes in `start..start + len`: a module's, which goes with it. A report would
/// otherwise read the name of a class that is no longer mapped.
pub fn forget(start: usize, len: usize) {
    let _names = NAMES.lock();
    for slot in &SLOTS_IN_USE {
        let class = slot.class.load(Ordering::Acquire);
        if class.addr().wrapping_sub(start) < len {
            slot.taken.store(0, Ordering::Relaxed);
            slot.spins.store(0, Ordering::Relaxed);
            slot.sleeps.store(0, Ordering::Relaxed);
            slot.class.store(ptr::null_mut(), Ordering::Release);
        }
    }
}

/// Calls `f` with each class's name (its first 64 bytes) and counts (times found held, rounds
/// spun, sleeps) since the last call, and clears them.
pub fn take(mut f: impl FnMut(&str, u64, u64, u64)) {
    for s in &SLOTS_IN_USE {
        // The name is copied out under the lock, as a module's goes with the module; `f`
        // prints, so it runs without it.
        let mut name = [0u8; 64];
        let len;
        {
            let _names = NAMES.lock();
            let class = s.class.load(Ordering::Acquire);
            // SAFETY: only `Note::drop` stores here, from a `&'static LockClass`; a module's are
            // forgotten, under `NAMES`, before it is unmapped ([`forget`]).
            let Some(class) = (unsafe { class.as_ref() }) else {
                // Not the end: a forgotten class leaves a hole.
                continue;
            };
            len = class.name.floor_char_boundary(name.len());
            name[..len].copy_from_slice(&class.name.as_bytes()[..len]);
        }
        let taken = s.taken.swap(0, Ordering::Relaxed);
        let spins = s.spins.swap(0, Ordering::Relaxed);
        let sleeps = s.sleeps.swap(0, Ordering::Relaxed);
        if taken != 0 {
            let name = core::str::from_utf8(&name[..len]).unwrap_or("?");
            f(name, taken, spins, sleeps);
        }
    }
}
