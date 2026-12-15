// SPDX-License-Identifier: BSD-2-Clause
//! A vnode's range lock (FreeBSD's `kern_rangelock.c`, `vn_rangelock_rlock` and
//! `vn_rangelock_wlock`): byte ranges of a file locked for reading, shared, or for writing,
//! exclusive where they overlap. Requests are granted in the order they came: one waits for
//! every earlier one it conflicts with, granted or not, so a writer is not starved by readers.
//!
//! `read` and `write` take it where the file system asks for transfers that do not fault
//! (`FileSystem::no_fault_io`, `vn_io_fault`): a transfer goes in pieces then, and the range
//! keeps it whole to others, an appender's from the size it found to the end.

use alloc::vec::Vec;

use sched::{Sleepable, WaitQueue};
use sync::PreemptLock;

#[derive(Debug, Clone, Copy)]
struct Entry {
    id: u64,
    start: u64,
    end: u64,
    write: bool,
}

impl Entry {
    fn conflicts(&self, o: &Entry) -> bool {
        (self.write || o.write) && self.start < o.end && o.start < self.end
    }
}

#[derive(Debug, Default)]
struct Inner {
    next: u64,
    /// In the order they came; held or waiting.
    entries: Vec<Entry>,
}

/// The range lock.
#[derive(Debug)]
pub struct RangeLock {
    inner: PreemptLock<Inner>,
    waiters: WaitQueue,
}

impl Default for RangeLock {
    fn default() -> Self {
        Self::new()
    }
}

impl RangeLock {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: PreemptLock::new(Inner::default()),
            waiters: WaitQueue::new(),
        }
    }

    /// Locks `[start, end)` (an empty range locks nothing), for writing or reading; held until
    /// the guard drops.
    pub fn lock(&self, s: &Sleepable, start: u64, end: u64, write: bool) -> RangeGuard<'_> {
        let id = {
            let mut i = self.inner.lock();
            let id = i.next;
            i.next += 1;
            i.entries.push(Entry {
                id,
                start,
                end,
                write,
            });
            id
        };
        self.waiters
            .wait_until(s, || Self::granted(&self.inner.lock(), id));
        RangeGuard { of: self, id }
    }

    /// [`Self::lock`] if no earlier request is in the way, else `None`
    /// (`vn_rangelock_tryrlock`, `vn_rangelock_trywlock`).
    pub fn try_lock(&self, start: u64, end: u64, write: bool) -> Option<RangeGuard<'_>> {
        let mut i = self.inner.lock();
        let me = Entry {
            id: i.next,
            start,
            end,
            write,
        };
        if i.entries.iter().any(|e| e.conflicts(&me)) {
            return None;
        }
        i.next += 1;
        i.entries.push(me);
        Some(RangeGuard {
            of: self,
            id: me.id,
        })
    }

    fn granted(i: &Inner, id: u64) -> bool {
        let mut earlier = i.entries.iter().take_while(|e| e.id != id);
        let me = i.entries.iter().find(|e| e.id == id);
        me.is_some_and(|me| !earlier.any(|e| e.conflicts(me)))
    }
}

/// A held range.
#[derive(Debug)]
pub struct RangeGuard<'a> {
    of: &'a RangeLock,
    id: u64,
}

impl Drop for RangeGuard<'_> {
    fn drop(&mut self) {
        self.of.inner.lock().entries.retain(|e| e.id != self.id);
        self.of.waiters.wake_all();
    }
}

#[cfg(test)]
mod tests {
    use super::Entry;

    fn e(start: u64, end: u64, write: bool) -> Entry {
        Entry {
            id: 0,
            start,
            end,
            write,
        }
    }

    #[test]
    fn readers_share_writers_exclude_overlaps() {
        assert!(!e(0, 10, false).conflicts(&e(5, 15, false)));
        assert!(e(0, 10, true).conflicts(&e(5, 15, false)));
        assert!(e(0, 10, false).conflicts(&e(9, 15, true)));
        assert!(!e(0, 10, true).conflicts(&e(10, 15, true)));
        assert!(!e(0, 0, true).conflicts(&e(0, u64::MAX, true)));
    }
}
