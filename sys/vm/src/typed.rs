// SPDX-License-Identifier: BSD-2-Clause
//! Frames whose cache type is not write-back, in blocks.
//!
//! A frame has one cache type at a time, in every mapping of it, the
//! kernel's direct map included (docs/graphics/overview.md §4.2): both architectures
//! leave a frame mapped with two types undefined. FreeBSD keeps the type in
//! the page (`md.pat_mode`, `md.pv_memattr`) and rewrites the page's direct
//! map entry each time it changes (`pmap_page_set_memattr`). That costs a
//! flush of every CPU's translations for each page, in thread context; an
//! object may be dropped where that is not allowed. So the frames change
//! their type a block at a time, and stay in the [`Pool`] between users.
//!
//! The pool only keeps count. Who owns it changes the types, zeroes frames,
//! and takes blocks from the allocator and gives them back.

use alloc::vec::Vec;

use crate::{PAGE_SIZE, Pfn};

/// The largest block, as a power of two of frames: 2 MiB, one leaf of the
/// direct map.
pub const MAX_ORDER: u32 = 9;

const WORDS: usize = (1 << MAX_ORDER) / 64;

/// Consecutive frames of the pool's type, aligned to their number.
#[derive(Clone, Copy, Debug)]
struct Block {
    first: Pfn,
    order: u32,
    /// A bit for each frame handed out.
    used: [u64; WORDS],
    count: u32,
}

impl Block {
    const fn frames(&self) -> u32 {
        1 << self.order
    }

    const fn is_full(&self) -> bool {
        self.count == self.frames()
    }

    /// Bits `at .. at + n` of a word.
    const fn mask(at: u32, n: u32) -> u64 {
        if n >= 64 {
            u64::MAX
        } else {
            ((1 << n) - 1) << at
        }
    }

    /// Takes an aligned run of `2^order` unused frames.
    fn take(&mut self, order: u32) -> Option<Pfn> {
        let n = 1u32 << order;
        if order > self.order || self.frames() - self.count < n {
            return None;
        }
        let at = (0..self.frames()).step_by(n as usize).find(|&at| {
            (at..at + n)
                .step_by(64)
                .all(|w| self.used[(w / 64) as usize] & Self::mask(w % 64, n) == 0)
        })?;
        for w in (at..at + n).step_by(64) {
            self.used[(w / 64) as usize] |= Self::mask(w % 64, n);
        }
        self.count += n;
        Some(Pfn(self.first.0 + u64::from(at)))
    }
}

/// Blocks of frames of one cache type.
#[derive(Debug, Default)]
pub struct Pool {
    /// By first frame.
    blocks: Vec<Block>,
    /// No block before this one has an unused frame.
    from: usize,
    /// Frames of blocks with none in use.
    idle: u64,
}

impl Pool {
    /// An empty pool.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            blocks: Vec::new(),
            from: 0,
            idle: 0,
        }
    }

    /// `2^order` consecutive frames, the first aligned to their number;
    /// `None` where no block has them.
    pub fn take(&mut self, order: u32) -> Option<Pfn> {
        while self.blocks.get(self.from).is_some_and(Block::is_full) {
            self.from += 1;
        }
        // A block in use before an idle one, so that idle ones can go back.
        for idle in [false, true] {
            for b in &mut self.blocks[self.from..] {
                if (b.count == 0) != idle {
                    continue;
                }
                if let Some(pfn) = b.take(order) {
                    if idle {
                        self.idle -= u64::from(b.frames());
                    }
                    return Some(pfn);
                }
            }
        }
        None
    }

    fn position(&self, pfn: Pfn) -> Option<usize> {
        let i = self
            .blocks
            .partition_point(|b| b.first <= pfn)
            .checked_sub(1)?;
        let b = &self.blocks[i];
        (pfn.0 - b.first.0 < u64::from(b.frames())).then_some(i)
    }

    /// Whether `pfn` is a frame of the pool's, in use or not.
    #[must_use]
    pub fn holds(&self, pfn: Pfn) -> bool {
        self.position(pfn).is_some()
    }

    /// Takes back one frame [`Self::take`] handed out. Whether it was one:
    /// anything else is the caller's mistake, and changes nothing.
    #[must_use]
    pub fn give(&mut self, pfn: Pfn) -> bool {
        let Some(i) = self.position(pfn) else {
            return false;
        };
        let b = &mut self.blocks[i];
        let at = usize::try_from(pfn.0 - b.first.0).unwrap_or(usize::MAX);
        let bit = 1u64 << (at % 64);
        if b.used[at / 64] & bit == 0 {
            return false;
        }
        b.used[at / 64] &= !bit;
        b.count -= 1;
        if b.count == 0 {
            self.idle += u64::from(b.frames());
        }
        self.from = self.from.min(i);
        true
    }

    /// Whether [`Self::add`] has room for another block.
    #[must_use]
    pub fn has_room(&self) -> bool {
        self.blocks.len() < self.blocks.capacity()
    }

    /// How many blocks it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// Whether it holds no block.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Moves the list into `room`, made outside the pool's lock, and returns
    /// what to drop outside it: the old list, or `room` if it is no larger.
    #[must_use]
    pub fn move_into(&mut self, mut room: Room) -> Room {
        if room.0.capacity() > self.blocks.capacity() {
            room.0.clear();
            room.0.extend_from_slice(&self.blocks);
            core::mem::swap(&mut room.0, &mut self.blocks);
        }
        room
    }

    /// Adds a block, already of the pool's type, with no frame in use. The
    /// caller made room for it ([`Self::has_room`]); without room it is
    /// refused.
    #[must_use]
    pub fn add(&mut self, first: Pfn, order: u32) -> bool {
        if !self.has_room() || order > MAX_ORDER || !first.0.is_multiple_of(1 << order) {
            return false;
        }
        let i = self.blocks.partition_point(|b| b.first < first);
        self.blocks.insert(
            i,
            Block {
                first,
                order,
                used: [0; WORDS],
                count: 0,
            },
        );
        self.idle += 1 << order;
        self.from = self.from.min(i);
        true
    }

    /// Takes out a block with no frame in use: its first frame and order.
    /// Its type is the caller's to change back.
    pub fn remove_idle(&mut self) -> Option<(Pfn, u32)> {
        if self.idle == 0 {
            return None;
        }
        let i = self.blocks.iter().rposition(|b| b.count == 0)?;
        let b = self.blocks.remove(i);
        self.idle -= u64::from(b.frames());
        self.from = self.from.min(i);
        Some((b.first, b.order))
    }

    /// Frames of blocks with none in use: what [`Self::remove_idle`] can
    /// give back.
    #[must_use]
    pub fn idle(&self) -> u64 {
        self.idle
    }

    /// All its bytes, and those handed out.
    #[must_use]
    pub fn bytes(&self) -> (u64, u64) {
        self.blocks.iter().fold((0, 0), |(all, used), b| {
            (
                all + u64::from(b.frames()) * PAGE_SIZE,
                used + u64::from(b.count) * PAGE_SIZE,
            )
        })
    }
}

/// Room for a longer list of blocks.
#[derive(Debug)]
pub struct Room(Vec<Block>);

impl Room {
    /// Room for `blocks` blocks; `None` without memory.
    #[must_use]
    pub fn new(blocks: usize) -> Option<Self> {
        let mut v = Vec::new();
        v.try_reserve_exact(blocks).ok()?;
        Some(Self(v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(blocks: &[(u64, u32)]) -> Pool {
        let mut p = Pool::new();
        drop(p.move_into(Room::new(blocks.len()).unwrap()));
        for &(first, order) in blocks {
            assert!(p.add(Pfn(first), order));
        }
        p
    }

    #[test]
    fn runs_are_aligned_and_come_back_one_by_one() {
        let mut p = with(&[(1024, 9)]);
        assert_eq!(p.take(0), Some(Pfn(1024)));
        // The next aligned run of each size, past what is in use.
        assert_eq!(p.take(3), Some(Pfn(1032)));
        assert_eq!(p.take(7), Some(Pfn(1024 + 128)));
        assert_eq!(p.take(8), Some(Pfn(1024 + 256)));
        assert_eq!(p.take(9), None);
        assert_eq!(p.take(7), None);
        assert_eq!(p.take(6), Some(Pfn(1024 + 64)));
        assert_eq!(p.idle(), 0);
        for (first, n) in [(1024, 1), (1032, 8), (1088, 64), (1152, 128), (1280, 256)] {
            for k in 0..n {
                assert!(p.give(Pfn(first + k)));
            }
        }
        assert_eq!(p.idle(), 512);
        assert_eq!(p.take(9), Some(Pfn(1024)));
    }

    #[test]
    fn a_wrong_frame_is_refused() {
        let mut p = with(&[(512, 9), (2048, 0)]);
        let a = p.take(0).unwrap();
        assert!(p.give(a));
        assert!(!p.give(a), "given twice");
        assert!(!p.give(Pfn(511)), "before every block");
        assert!(!p.give(Pfn(1024)), "after a block");
        assert!(!p.give(Pfn(2049)), "after a small block");
        assert!(p.holds(Pfn(1023)) && p.holds(Pfn(2048)));
        assert!(!p.holds(Pfn(1024)) && !p.holds(Pfn(0)));
    }

    #[test]
    fn blocks_in_use_are_filled_before_idle_ones_which_can_go() {
        let mut p = with(&[(512, 9), (1024, 9), (1536, 9)]);
        let first = p.take(9).unwrap();
        let second = p.take(0).unwrap();
        assert_eq!((first, second), (Pfn(512), Pfn(1024)));
        for k in 0..512 {
            assert!(p.give(Pfn(512 + k)));
        }
        // The first block is idle again, but the second is in use.
        assert_eq!(p.take(0), Some(Pfn(1025)));
        assert_eq!(p.idle(), 1024);
        assert_eq!(p.remove_idle(), Some((Pfn(1536), 9)));
        assert_eq!(p.remove_idle(), Some((Pfn(512), 9)));
        assert_eq!(p.remove_idle(), None);
        assert_eq!((p.len(), p.idle()), (1, 0));
        assert_eq!(p.bytes(), (512 * PAGE_SIZE, 2 * PAGE_SIZE));
        assert_eq!(p.take(8), Some(Pfn(1280)));
    }

    #[test]
    fn a_block_needs_room_and_alignment() {
        let mut p = Pool::new();
        assert!(!p.add(Pfn(512), 9), "no room made");
        drop(p.move_into(Room::new(1).unwrap()));
        assert!(!p.add(Pfn(513), 9), "not aligned");
        assert!(!p.add(Pfn(1024), 10), "too large");
        assert!(p.add(Pfn(512), 9));
        assert!(!p.has_room());
        // More room keeps what is there, less changes nothing.
        let used = p.take(4).unwrap();
        drop(p.move_into(Room::new(4).unwrap()));
        drop(p.move_into(Room::new(1).unwrap()));
        assert!(p.has_room());
        assert!(p.give(used));
    }
}
