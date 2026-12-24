// SPDX-License-Identifier: BSD-2-Clause
//! The part of video memory the driver gives to buffers: a pool of pages
//! handed out in contiguous runs, first fit, and taken back when the buffer
//! goes. Everything below it is the driver's own (rings, page tables, display
//! surfaces) and everything above it is the security processor's.

use alloc::sync::Arc;
use alloc::vec::Vec;

use core::sync::atomic::{AtomicBool, Ordering};

use sync::SpinLock;

const PAGE: u64 = 4096;

/// The free runs, as (first page, pages), in address order, never adjacent.
#[derive(Debug)]
pub(crate) struct VramPool {
    free: SpinLock<Vec<(u64, u64)>>,
    total: u64,
}

/// A run taken from the pool; dropping it gives the pages back.
#[derive(Debug)]
pub(crate) struct VramBlock {
    pool: Arc<VramPool>,
    first: u64,
    pages: u64,
    /// Whether a job or a program may have written to it since it was
    /// cleared.
    used: AtomicBool,
}

impl VramPool {
    /// A pool of the pages `start..end` (byte offsets in video memory).
    pub(crate) fn new(start: u64, end: u64) -> Arc<Self> {
        let first = start / PAGE;
        let pages = (end - start) / PAGE;
        Arc::new(Self {
            free: SpinLock::new(alloc::vec![(first, pages)]),
            total: pages * PAGE,
        })
    }

    /// Its size in bytes.
    pub(crate) fn total(&self) -> u64 {
        self.total
    }

    /// Bytes in use.
    pub(crate) fn used(&self) -> u64 {
        self.total - self.free.lock().iter().map(|r| r.1 * PAGE).sum::<u64>()
    }

    /// A run of `bytes` (rounded up to pages), or `None` if no free run is
    /// that long.
    pub(crate) fn alloc(self: &Arc<Self>, bytes: u64) -> Option<Arc<VramBlock>> {
        self.alloc_at(bytes, PAGE)
    }

    /// The same, starting at a multiple of `alignment` bytes, in whole pages.
    pub(crate) fn alloc_at(self: &Arc<Self>, bytes: u64, alignment: u64) -> Option<Arc<VramBlock>> {
        let pages = bytes.div_ceil(PAGE).max(1);
        let step = alignment.div_ceil(PAGE).max(1);
        // Pages passed over at the start of the free run.
        let skip = |r: &(u64, u64)| {
            let start = r.0.checked_next_multiple_of(step)?;
            Some(start - r.0).filter(|skip| r.1.checked_sub(*skip).is_some_and(|n| n >= pages))
        };
        let mut free = self.free.lock();
        let (i, skip) = free
            .iter()
            .enumerate()
            .find_map(|(i, r)| Some((i, skip(r)?)))?;
        let (start, len) = free[i];
        let first = start + skip;
        let after = len - skip - pages;
        match (skip, after) {
            (0, 0) => {
                free.remove(i);
            }
            (0, _) => free[i] = (first + pages, after),
            (_, 0) => free[i] = (start, skip),
            _ => {
                free[i] = (start, skip);
                free.insert(i + 1, (first + pages, after));
            }
        }
        Some(Arc::new(VramBlock {
            pool: Arc::clone(self),
            first,
            pages,
            used: AtomicBool::new(false),
        }))
    }

    fn give_back(&self, first: u64, pages: u64) {
        let mut free = self.free.lock();
        let at = free.partition_point(|r| r.0 < first);
        free.insert(at, (first, pages));
        // Join with the run after, then the run before.
        if at + 1 < free.len() && free[at].0 + free[at].1 == free[at + 1].0 {
            free[at].1 += free[at + 1].1;
            free.remove(at + 1);
        }
        if at > 0 && free[at - 1].0 + free[at - 1].1 == free[at].0 {
            free[at - 1].1 += free[at].1;
            free.remove(at);
        }
    }
}

impl VramBlock {
    pub(crate) fn mark_used(&self) {
        self.used.store(true, Ordering::Release);
    }

    pub(crate) fn is_used(&self) -> bool {
        self.used.load(Ordering::Acquire)
    }

    /// Its first byte, as an offset in video memory.
    pub(crate) fn offset(&self) -> u64 {
        self.first * PAGE
    }
}

impl Drop for VramBlock {
    fn drop(&mut self) {
        self.pool.give_back(self.first, self.pages);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn runs_are_handed_out_first_fit_and_taken_back_whole() {
        let pool = VramPool::new(16 * MIB, 32 * MIB);
        assert_eq!(pool.total(), 16 * MIB);
        let a = pool.alloc(4 * MIB).unwrap();
        let b = pool.alloc(4 * MIB + 1).unwrap();
        assert_eq!(a.offset(), 16 * MIB);
        assert_eq!(b.offset(), 20 * MIB);
        // The extra byte took a whole page.
        assert_eq!(pool.used(), 8 * MIB + PAGE);
        drop(a);
        // The freed run is first, and fits what is no longer than it.
        assert_eq!(pool.alloc(2 * MIB).unwrap().offset(), 16 * MIB);
        drop(b);
        assert_eq!(pool.used(), 0);
    }

    #[test]
    fn a_run_starts_where_it_must_and_what_is_passed_over_stays_free() {
        let pool = VramPool::new(16 * MIB, 32 * MIB);
        let a = pool.alloc(PAGE).unwrap();
        let b = pool.alloc_at(MIB, 256 << 10).unwrap();
        assert_eq!(b.offset(), 16 * MIB + (256 << 10));
        assert_eq!(pool.used(), MIB + PAGE);
        // The gap is used, and one that fits nowhere is refused.
        assert_eq!(pool.alloc(PAGE).unwrap().offset(), 16 * MIB + PAGE);
        assert!(pool.alloc_at(PAGE, 64 * MIB).is_none());
        // Up to the very end.
        let c = pool.alloc_at(8 * MIB, 8 * MIB).unwrap();
        assert_eq!(c.offset(), 24 * MIB);
        drop((a, b, c));
        assert_eq!(pool.alloc(16 * MIB).unwrap().offset(), 16 * MIB);
    }

    #[test]
    fn neighbors_join_and_a_hole_too_small_is_skipped() {
        let pool = VramPool::new(0, 16 * MIB);
        let a = pool.alloc(4 * MIB).unwrap();
        let b = pool.alloc(4 * MIB).unwrap();
        let c = pool.alloc(8 * MIB).unwrap();
        assert!(pool.alloc(PAGE).is_none());
        drop(b);
        // 4 MiB free in the middle: 5 MiB does not fit.
        assert!(pool.alloc(5 * MIB).is_none());
        drop(a);
        // Joined with its neighbor: 8 MiB from the start.
        let d = pool.alloc(8 * MIB).unwrap();
        assert_eq!(d.offset(), 0);
        drop(c);
        drop(d);
        assert_eq!(pool.used(), 0);
        assert_eq!(pool.alloc(16 * MIB).unwrap().offset(), 0);
    }
}
