// SPDX-License-Identifier: BSD-2-Clause
//! A queue of block requests that can keep them in the order a disk's head
//! meets them (FreeBSD's `bioq`).
//!
//! A sorted insertion ([`Bioq::disksort`]) places a request by its distance
//! ahead of the head position in the scan direction, so the queue is one
//! ascending run from the head position followed by one ascending run of
//! what lies behind it: a one-way elevator. The head position is where the
//! last request taken from the front ends.
//!
//! A request that is not a read, write or delete (a flush) goes to the end
//! and is a barrier: nothing sorted later passes it. So does every request
//! once more than a batch ([`batch_size`], 128) have been sorted in without a barrier, which
//! bounds how long a request far behind the head can be passed over.
//!
//! Behavior reference: sys/kern/subr_disk.c (`bioq_disksort`, `bioq_remove`,
//! `bioq_insert_head`, `bioq_insert_tail`).

use alloc::collections::VecDeque;
use core::sync::atomic::{AtomicI32, Ordering};

use crate::bio::{Bio, BioOp};

/// Sorted insertions without a barrier before one is made
/// (`debug.bioq_batchsize`); 0 or less for no such barrier.
static BATCH: AtomicI32 = AtomicI32::new(128);
/// Whether CAM's disk drivers sort their queues, where the disk itself does
/// not decide (`kern.cam.sort_io_queues`).
static CAM_SORT: AtomicI32 = AtomicI32::new(1);

/// `debug.bioq_batchsize`.
#[must_use]
pub fn batch_size() -> i32 {
    BATCH.load(Ordering::Relaxed)
}

/// Sets `debug.bioq_batchsize`.
pub fn set_batch_size(v: i32) {
    BATCH.store(v, Ordering::Relaxed);
}

/// `kern.cam.sort_io_queues`.
#[must_use]
pub fn cam_sort_io_queues() -> i32 {
    CAM_SORT.load(Ordering::Relaxed)
}

/// Sets `kern.cam.sort_io_queues`.
pub fn set_cam_sort_io_queues(v: i32) {
    CAM_SORT.store(v, Ordering::Relaxed);
}

/// Whether a CAM disk that may spin sorts what waits for it
/// (`cam_iosched_sort_queue` for a disk with no setting of its own).
#[must_use]
pub fn cam_sorts() -> bool {
    cam_sort_io_queues() != 0
}

/// A queue of requests, first in front.
#[derive(Debug, Default)]
pub struct Bioq {
    queue: VecDeque<Bio>,
    /// Where the head is taken to be (`last_offset`).
    head: u64,
    /// How many requests from the front are at or before the last barrier
    /// (`insert_point`, as a count: 0 is none). Sorted insertions go behind them.
    fixed: usize,
    /// Sorted insertions since the last barrier (`batched`).
    batched: u32,
}

impl Bioq {
    /// An empty queue.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            head: 0,
            fixed: 0,
            batched: 0,
        }
    }

    /// How many requests wait.
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Whether none waits.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Makes room for `more` requests, so that adding them allocates nothing.
    pub fn reserve(&mut self, more: usize) {
        self.queue.reserve(more);
    }

    /// The request in front.
    #[must_use]
    pub fn front(&self) -> Option<&Bio> {
        self.queue.front()
    }

    /// The requests in order, front first.
    pub fn iter(&self) -> impl Iterator<Item = &Bio> {
        self.queue.iter()
    }

    /// A request's distance ahead of the head in the scan direction
    /// (`bioq_bio_key`): one behind the head is farther than any ahead.
    fn key(&self, bio: &Bio) -> u64 {
        bio.offset.wrapping_sub(self.head)
    }

    /// Adds `bio`, sorted if `sorted` and in arrival order if not: what a
    /// driver whose disks may or may not spin calls.
    pub fn push(&mut self, bio: Bio, sorted: bool) {
        if sorted {
            self.disksort(bio);
        } else {
            self.push_back(bio);
        }
    }

    /// Adds `bio` where the head meets it (`bioq_disksort`).
    pub fn disksort(&mut self, bio: Bio) {
        // Only what has an offset is sorted; the rest implies an order.
        let placed = matches!(bio.op, BioOp::Read | BioOp::Write | BioOp::Delete(_));
        // Its value alone matters.
        let batch = u32::try_from(batch_size()).unwrap_or(0);
        if !placed || (batch > 0 && self.batched > batch) {
            self.push_back(bio);
            return;
        }
        let key = self.key(&bio);
        let mut at = self.fixed;
        while self.queue.get(at).is_some_and(|cur| key >= self.key(cur)) {
            at += 1;
        }
        self.queue.insert(at, bio);
        self.batched += 1;
    }

    /// Adds `bio` at the end, as a barrier (`bioq_insert_tail`).
    pub fn push_back(&mut self, bio: Bio) {
        self.head = bio.offset;
        self.queue.push_back(bio);
        self.fixed = self.queue.len();
        self.batched = 0;
    }

    /// Puts `bio` in front, where it stays (`bioq_insert_head`): what a driver
    /// does with a request it took and could not start.
    pub fn push_front(&mut self, bio: Bio) {
        if self.fixed == 0 {
            self.head = bio.offset;
        } else {
            self.fixed += 1;
        }
        self.queue.push_front(bio);
        self.batched = 0;
    }

    /// Takes the request in front, and the head to its end
    /// (`bioq_takefirst`).
    pub fn pop_front(&mut self) -> Option<Bio> {
        let bio = self.queue.pop_front()?;
        if self.fixed == 0 {
            self.head = bio.offset.wrapping_add(bio.len() as u64);
        } else {
            // Up to the barrier the head stays where the barrier put it.
            self.fixed -= 1;
        }
        if self.queue.is_empty() {
            self.batched = 0;
        }
        Some(bio)
    }

    /// Takes every request, front first.
    pub fn drain(&mut self) -> impl Iterator<Item = Bio> + '_ {
        core::iter::from_fn(move || self.pop_front())
    }
}

#[cfg(test)]
mod tests;
