// SPDX-License-Identifier: BSD-2-Clause
//! Ranges of an address space handed out first fit, for the GPU drivers
//! (docs/GRAPHICS.md §19.2, item 4). The unit is the caller's: a page, a byte.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;
use core::ops::Range;

/// What is free, in order and with no two pieces touching.
#[derive(Clone, Debug, Default)]
pub struct RangeAlloc {
    free: Vec<Range<u64>>,
}

impl RangeAlloc {
    /// All of `range` is free.
    #[must_use]
    pub fn new(range: Range<u64>) -> Self {
        let mut a = Self::default();
        a.release(range);
        a
    }

    /// Takes `len` units starting at a multiple of `align` (1 for any).
    pub fn take(&mut self, len: u64, align: u64) -> Option<Range<u64>> {
        if len == 0 {
            return None;
        }
        let (i, start) = self.free.iter().enumerate().find_map(|(i, r)| {
            let start = r.start.checked_next_multiple_of(align.max(1))?;
            (start.checked_add(len)? <= r.end).then_some((i, start))
        })?;
        let taken = start..start + len;
        self.cut(i, &taken);
        Some(taken)
    }

    /// Takes exactly `range`; whether all of it was free.
    pub fn take_at(&mut self, range: &Range<u64>) -> bool {
        let holds = |r: &Range<u64>| r.start <= range.start && range.end <= r.end;
        if range.is_empty() {
            return false;
        }
        let Some(i) = self.free.iter().position(holds) else {
            return false;
        };
        self.cut(i, range);
        true
    }

    /// Takes `taken` out of piece `i`, which holds it.
    fn cut(&mut self, i: usize, taken: &Range<u64>) {
        let r = self.free[i].clone();
        let left = [r.start..taken.start, taken.end..r.end];
        self.free
            .splice(i..=i, left.into_iter().filter(|r| !r.is_empty()));
    }

    /// Gives `range` back. What of it was free already stays free.
    pub fn release(&mut self, range: Range<u64>) {
        if range.is_empty() {
            return;
        }
        // The pieces it touches become one with it.
        let first = self.free.partition_point(|r| r.end < range.start);
        let last = self.free.partition_point(|r| r.start <= range.end);
        let touched = &self.free[first..last];
        let start = touched
            .first()
            .map_or(range.start, |r| r.start.min(range.start));
        let end = touched.last().map_or(range.end, |r| r.end.max(range.end));
        self.free.splice(first..last, core::iter::once(start..end));
    }

    /// The units free.
    #[must_use]
    pub fn free(&self) -> u64 {
        self.free.iter().map(|r| r.end - r.start).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_fit_aligned_and_joined_again() {
        let mut a = RangeAlloc::new(3..100);
        assert_eq!(a.take(10, 16), Some(16..26));
        assert_eq!(a.take(10, 1), Some(3..13));
        assert_eq!(a.take(80, 1), None);
        assert_eq!(a.take(74, 1), Some(26..100));
        assert_eq!(a.take(0, 1), None);
        assert_eq!(a.free(), 3);
        a.release(3..13);
        a.release(26..100);
        a.release(16..26);
        assert_eq!(a.take(97, 1), Some(3..100));
        assert_eq!(a.free(), 0);
    }

    #[test]
    fn a_given_place() {
        let mut a = RangeAlloc::new(0..10);
        assert!(a.take_at(&(4..6)));
        assert!(!a.take_at(&(5..7)) && !a.take_at(&(8..11)) && !a.take_at(&(1..1)));
        assert_eq!(a.take(5, 1), None);
        a.release(4..6);
        assert_eq!(a.take(10, 1), Some(0..10));
    }

    /// Against a list of units, over many steps.
    #[test]
    fn agrees_with_a_list() {
        const N: u64 = 64;
        let at =
            |r: &Range<u64>| usize::try_from(r.start).unwrap()..usize::try_from(r.end).unwrap();
        let mut a = RangeAlloc::new(0..N);
        let mut free = [true; 64];
        let mut x = 1u64;
        for _ in 0..20_000 {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let (start, len) = ((x >> 40) % N, (x >> 50) % 12 + 1);
            let r = start..(start + len).min(N);
            match (x >> 60) % 3 {
                0 => {
                    if let Some(got) = a.take(len, 1 << ((x >> 30) % 4)) {
                        assert!(free[at(&got)].iter().all(|f| *f));
                        free[at(&got)].fill(false);
                    }
                }
                1 => {
                    a.release(r.clone());
                    free[at(&r)].fill(true);
                }
                _ => {
                    let all = free[at(&r)].iter().all(|f| *f);
                    assert_eq!(a.take_at(&r), all);
                    if all {
                        free[at(&r)].fill(false);
                    }
                }
            }
            let count = free.iter().filter(|f| **f).count();
            assert_eq!(a.free(), u64::try_from(count).unwrap());
            assert!(a.free.windows(2).all(|w| w[0].end < w[1].start));
        }
    }
}
