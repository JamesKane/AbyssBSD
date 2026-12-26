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
    /// Whether the client gave up the processor's use of it.
    closed: AtomicBool,
}

/// What a client says of the processor's use of a buffer it asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// It never will.
    Never,
    /// It will.
    Needed,
    /// Nothing. `movable`: the buffer is its client's alone, so it can be
    /// moved if the processor is to use it after all.
    Unsaid { movable: bool },
}

/// The memory for buffers: `near`, in the processor's window, and `far`,
/// past it, which only the engines reach (empty if the window has it all).
#[derive(Clone, Debug)]
pub(crate) struct VideoMemory {
    pub(crate) near: Arc<VramPool>,
    pub(crate) far: Arc<VramPool>,
}

impl VideoMemory {
    /// All of it in the window.
    pub(crate) fn near_only(near: Arc<VramPool>) -> Self {
        Self {
            near,
            far: VramPool::new(0, 0),
        }
    }

    pub(crate) fn total(&self) -> u64 {
        self.near.total() + self.far.total()
    }

    pub(crate) fn used(&self) -> u64 {
        self.near.used() + self.far.used()
    }

    /// Memory for a buffer, or `None`: it goes to system memory. What the
    /// processor does not use goes far, as in the reference
    /// (`amdgpu_bo_placement_from_domain`), and so does what is large for
    /// the window: programs copy to those rather than map them. The small
    /// ones nothing is said of are near, unlike there: a program mostly maps
    /// them, and each would have to be moved.
    pub(crate) fn take(&self, bytes: u64, alignment: u64, reach: Reach) -> Option<Arc<VramBlock>> {
        let large = bytes > self.near.total() / 16;
        let (first, second) = match reach {
            Reach::Never => (&self.far, Some(&self.near)),
            Reach::Unsaid { movable: true } if large => (&self.far, Some(&self.near)),
            Reach::Unsaid { movable: true } => (&self.near, Some(&self.far)),
            // A picture for the display, mostly: from system memory the
            // processor would copy each.
            Reach::Unsaid { movable: false } if large => (&self.near, Some(&self.far)),
            Reach::Needed | Reach::Unsaid { movable: false } => (&self.near, None),
        };
        // No buffer takes most of a pool.
        // Past the window a run of pages is as long as the buffer lets it be.
        const RUN: u64 = 8 << 20;
        let whole = 1 << bytes.clamp(1, RUN).ilog2();
        let from = |pool: &Arc<VramPool>| {
            let alignment = if Arc::ptr_eq(pool, &self.far) {
                alignment.max(whole)
            } else {
                alignment
            };
            (bytes <= pool.total() / 4)
                .then(|| pool.alloc_at(bytes, alignment))
                .flatten()
        };
        from(first).or_else(|| second.and_then(from))
    }

    /// Whether the processor cannot reach `block`.
    pub(crate) fn is_far(&self, block: &VramBlock) -> bool {
        Arc::ptr_eq(&block.pool, &self.far)
    }
}

impl VramPool {
    /// A pool of the pages `start..end` (byte offsets in video memory).
    pub(crate) fn new(start: u64, end: u64) -> Arc<Self> {
        Self::of(core::slice::from_ref(&(start..end)))
    }

    /// A pool of the pages in `ranges`, which are in address order and do not
    /// meet.
    pub(crate) fn of(ranges: &[core::ops::Range<u64>]) -> Arc<Self> {
        let free: Vec<_> = ranges
            .iter()
            .map(|r| (r.start / PAGE, r.end.saturating_sub(r.start) / PAGE))
            .filter(|(_, pages)| *pages != 0)
            .collect();
        let pages: u64 = free.iter().map(|r| r.1).sum();
        Arc::new(Self {
            free: SpinLock::new(free),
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
            closed: AtomicBool::new(false),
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

    /// The processor is not to use it.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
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
    fn what_the_processor_uses_is_where_it_reaches() {
        let memory = VideoMemory {
            near: VramPool::new(64 * MIB, 192 * MIB),
            far: VramPool::new(256 * MIB, 1280 * MIB),
        };
        let far = |bytes, reach| memory.take(bytes, PAGE, reach).map(|b| memory.is_far(&b));
        let own = Reach::Unsaid { movable: true };
        let shared = Reach::Unsaid { movable: false };
        assert_eq!(far(MIB, Reach::Never), Some(true));
        assert_eq!(far(MIB, own), Some(false));
        assert_eq!(far(9 * MIB, own), Some(true));
        for reach in [Reach::Needed, shared] {
            assert_eq!(far(9 * MIB, reach), Some(false));
        }
        assert_eq!(far(33 * MIB, Reach::Needed), None);
        assert_eq!(far(33 * MIB, shared), Some(true));
        assert_eq!(far(257 * MIB, Reach::Never), None);
        // The window is full.
        let held: Vec<_> = (0..4).map(|_| memory.near.alloc(32 * MIB)).collect();
        assert_eq!(far(MIB, own), Some(true));
        for reach in [Reach::Needed, shared] {
            assert_eq!(far(MIB, reach), None);
        }
        assert_eq!(far(9 * MIB, Reach::Needed), None);
        assert_eq!(far(9 * MIB, shared), Some(true));
        assert_eq!(memory.used(), 128 * MIB);
        drop(held);
        // What is past the window is.
        let _held: Vec<_> = (0..4).map(|_| memory.far.alloc(256 * MIB)).collect();
        assert_eq!(far(MIB, Reach::Never), Some(false));
    }

    #[test]
    fn a_window_with_it_all_has_nothing_past_it() {
        let memory = VideoMemory::near_only(VramPool::new(0, 32 * MIB));
        let block = memory.take(8 * MIB, PAGE, Reach::Never).unwrap();
        assert!(!memory.is_far(&block));
        assert_eq!((memory.total(), memory.used()), (32 * MIB, 8 * MIB));
        assert!(memory.take(9 * MIB, PAGE, Reach::Never).is_none());
    }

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
