// SPDX-License-Identifier: BSD-2-Clause
//! A resource arena for address ranges: kernel virtual memory for stacks
//! and mappings.
//!
//! The free ranges live in a sorted array, so the arena never allocates
//! memory itself and can be used before (and by) the heap. The array
//! starts inline, `N` ranges; the owner can give it a larger one
//! ([`Vmem::grow`]) whenever [`Vmem::full`] says the next operation might
//! need a slot, as FreeBSD's vmem keeps boundary tags in reserve so that a
//! free never fails. Allocation is first fit with alignment; freeing
//! coalesces with both neighbors and refuses ranges that overlap free
//! space, which catches double frees.
//!
//! Behavior reference: sys/kern/subr_vmem.c (the interface, not the
//! boundary-tag implementation).

use core::fmt;

/// One free range: a slot of the arena's array, opaque to its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    start: u64,
    end: u64,
}

impl Span {
    /// An unused slot.
    pub const EMPTY: Self = Self { start: 0, end: 0 };
}

/// Why an arena operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmemError {
    /// No free range is large enough.
    Exhausted,
    /// The size or alignment is zero, not a multiple of the quantum, or
    /// the alignment is not a power of two.
    BadRequest,
    /// The free-range array is full (the arena is too fragmented), and
    /// was not given a larger one.
    TooFragmented,
    /// The freed range is outside the arena or overlaps free space.
    NotAllocated { start: u64, size: u64 },
}

impl fmt::Display for VmemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exhausted => f.write_str("arena exhausted"),
            Self::BadRequest => f.write_str("bad size or alignment"),
            Self::TooFragmented => f.write_str("arena too fragmented"),
            Self::NotAllocated { start, size } => {
                write!(f, "{start:#x}+{size:#x} was not allocated")
            }
        }
    }
}

/// An arena over `[base, base + size)` holding `N` free ranges inline,
/// and more once [`Vmem::grow`] gives it a larger array.
#[derive(Debug)]
pub struct Vmem<const N: usize> {
    base: u64,
    size: u64,
    quantum: u64,
    inline: [Span; N],
    /// The larger array, once given: it replaces `inline`.
    more: Option<&'static mut [Span]>,
    len: usize,
    allocated: u64,
}

impl<const N: usize> Vmem<N> {
    /// An arena with all of `[base, base + size)` free. `quantum` (a power
    /// of two) is the allocation granule; `base` and `size` must be
    /// multiples of it.
    #[must_use]
    pub const fn new(base: u64, size: u64, quantum: u64) -> Self {
        assert!(N > 0 && quantum.is_power_of_two());
        assert!(base.is_multiple_of(quantum) && size.is_multiple_of(quantum));
        assert!(base.checked_add(size).is_some());
        let mut inline = [Span::EMPTY; N];
        inline[0] = Span {
            start: base,
            end: base + size,
        };
        Self {
            base,
            size,
            quantum,
            inline,
            more: None,
            len: if size > 0 { 1 } else { 0 },
            allocated: 0,
        }
    }

    /// How many free ranges the array holds.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.more.as_ref().map_or(N, |m| m.len())
    }

    /// Whether every slot is in use: the next split or lone free needs a
    /// larger array first.
    #[must_use]
    pub fn full(&self) -> bool {
        self.len == self.capacity()
    }

    /// Moves the free ranges into `bigger`, which must hold more than the
    /// current array, and returns the array given before, if any, for its
    /// owner to free. A `bigger` that is no bigger is handed back.
    pub fn grow(&mut self, bigger: &'static mut [Span]) -> Option<&'static mut [Span]> {
        if bigger.len() <= self.capacity() {
            return Some(bigger);
        }
        bigger[..self.len].copy_from_slice(&self.spans()[..self.len]);
        self.more.replace(bigger)
    }

    fn spans(&self) -> &[Span] {
        self.more.as_deref().unwrap_or(&self.inline)
    }

    fn spans_mut(&mut self) -> &mut [Span] {
        match &mut self.more {
            Some(m) => m,
            None => &mut self.inline,
        }
    }

    /// Allocates `size` bytes aligned to `align`.
    pub fn alloc(&mut self, size: u64, align: u64) -> Result<u64, VmemError> {
        let align = align.max(self.quantum);
        if size == 0 || !size.is_multiple_of(self.quantum) || !align.is_power_of_two() {
            return Err(VmemError::BadRequest);
        }
        let mut short_of_slots = false;
        for i in 0..self.len {
            let Span { start, end } = self.spans()[i];
            let Some(at) = start.checked_next_multiple_of(align) else {
                continue;
            };
            if at.checked_add(size).is_none_or(|e| e > end) {
                continue;
            }
            let (left, right) = (at > start, at + size < end);
            match (left, right) {
                (false, false) => self.remove(i),
                (true, false) => self.spans_mut()[i].end = at,
                (false, true) => self.spans_mut()[i].start = at + size,
                (true, true) => {
                    if self.full() {
                        // Splitting needs a slot; an exact fit elsewhere
                        // might not.
                        short_of_slots = true;
                        continue;
                    }
                    self.spans_mut()[i].end = at;
                    self.insert(
                        i + 1,
                        Span {
                            start: at + size,
                            end,
                        },
                    );
                }
            }
            self.allocated += size;
            return Ok(at);
        }
        Err(if short_of_slots {
            VmemError::TooFragmented
        } else {
            VmemError::Exhausted
        })
    }

    /// Returns `[start, start + size)`, which [`Vmem::alloc`] handed out
    /// (in whole or as part of a larger allocation).
    pub fn free(&mut self, start: u64, size: u64) -> Result<(), VmemError> {
        let bad = VmemError::NotAllocated { start, size };
        let end = start.checked_add(size).ok_or(bad)?;
        if size == 0
            || !start.is_multiple_of(self.quantum)
            || !size.is_multiple_of(self.quantum)
            || start < self.base
            || end > self.base + self.size
        {
            return Err(bad);
        }
        let spans = &self.spans()[..self.len];
        let p = spans.partition_point(|s| s.start < start);
        let left = p.checked_sub(1).map(|i| spans[i]);
        let right = spans.get(p).copied();
        if left.is_some_and(|l| l.end > start) || right.is_some_and(|r| r.start < end) {
            return Err(bad);
        }
        let joins_left = left.is_some_and(|l| l.end == start);
        let joins_right = right.is_some_and(|r| r.start == end);
        match (joins_left, joins_right) {
            (true, true) => {
                let joined = self.spans()[p].end;
                self.spans_mut()[p - 1].end = joined;
                self.remove(p);
            }
            (true, false) => self.spans_mut()[p - 1].end = end,
            (false, true) => self.spans_mut()[p].start = start,
            (false, false) => {
                if self.full() {
                    return Err(VmemError::TooFragmented);
                }
                self.insert(p, Span { start, end });
            }
        }
        self.allocated -= size;
        Ok(())
    }

    /// Bytes currently allocated.
    #[must_use]
    pub const fn allocated(&self) -> u64 {
        self.allocated
    }

    /// The arena's whole range.
    #[must_use]
    pub const fn range(&self) -> (u64, u64) {
        (self.base, self.base + self.size)
    }

    /// Number of free ranges (a fragmentation measure).
    #[must_use]
    pub const fn free_ranges(&self) -> usize {
        self.len
    }

    fn remove(&mut self, i: usize) {
        let len = self.len;
        self.spans_mut().copy_within(i + 1..len, i);
        self.len -= 1;
    }

    fn insert(&mut self, i: usize, s: Span) {
        let len = self.len;
        let spans = self.spans_mut();
        spans.copy_within(i..len, i + 1);
        spans[i] = s;
        self.len += 1;
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use super::*;

    const Q: u64 = 0x1000;

    #[test]
    fn allocates_aligned_and_coalesces() {
        let mut v = Vmem::<8>::new(0x10_0000, 0x10_0000, Q);
        let a = v.alloc(Q, Q).unwrap();
        assert_eq!(a, 0x10_0000);
        let b = v.alloc(4 * Q, 0x4_0000).unwrap();
        assert_eq!(b, 0x14_0000);
        assert_eq!(v.free_ranges(), 2);
        assert_eq!(v.allocated(), 5 * Q);
        v.free(b, 4 * Q).unwrap();
        v.free(a, Q).unwrap();
        assert_eq!(v.free_ranges(), 1);
        assert_eq!(v.allocated(), 0);
        assert_eq!(v.alloc(0x10_0000, Q), Ok(0x10_0000));
        assert_eq!(v.alloc(Q, Q), Err(VmemError::Exhausted));
    }

    #[test]
    fn refuses_double_and_foreign_frees() {
        let mut v = Vmem::<8>::new(0, 16 * Q, Q);
        let a = v.alloc(2 * Q, Q).unwrap();
        v.free(a, 2 * Q).unwrap();
        assert!(matches!(
            v.free(a, 2 * Q),
            Err(VmemError::NotAllocated { .. })
        ));
        let b = v.alloc(4 * Q, Q).unwrap();
        assert!(matches!(
            v.free(b + 2 * Q, 4 * Q),
            Err(VmemError::NotAllocated { .. })
        ));
        assert!(matches!(
            v.free(64 * Q, Q),
            Err(VmemError::NotAllocated { .. })
        ));
        assert_eq!(v.alloc(Q + 1, Q), Err(VmemError::BadRequest));
        assert_eq!(v.alloc(Q, 3 * Q), Err(VmemError::BadRequest));
        // Partial frees of an allocation are allowed.
        v.free(b + Q, Q).unwrap();
        v.free(b, Q).unwrap();
        v.free(b + 2 * Q, 2 * Q).unwrap();
        assert_eq!(v.allocated(), 0);
        assert_eq!(v.free_ranges(), 1);
    }

    #[test]
    fn reports_fragmentation() {
        let mut v = Vmem::<2>::new(0, 64 * Q, Q);
        let ranges: Vec<u64> = (0..8).map(|_| v.alloc(Q, Q).unwrap()).collect();
        // Free every other page: the second free range needs a slot.
        v.free(ranges[1], Q).unwrap();
        assert_eq!(v.free(ranges[3], Q), Err(VmemError::TooFragmented));
        // An aligned request that would split the tail range also needs one.
        assert_eq!(v.alloc(Q, 32 * Q), Err(VmemError::TooFragmented));
        assert_eq!(v.alloc(Q, Q), Ok(ranges[1]));
    }

    #[test]
    fn a_larger_array_takes_the_ranges_and_frees_succeed() {
        let mut v = Vmem::<2>::new(0, 64 * Q, Q);
        let ranges: Vec<u64> = (0..16).map(|_| v.alloc(Q, Q).unwrap()).collect();
        v.free(ranges[1], Q).unwrap();
        assert!(v.full());
        assert_eq!(v.free(ranges[3], Q), Err(VmemError::TooFragmented));
        // The owner grows the array whenever it is full; a smaller one comes back unused.
        let small: &'static mut [Span] = Vec::leak(std::vec![Span::EMPTY; 2]);
        assert_eq!(v.grow(small).map(|s| s.len()), Some(2));
        assert_eq!(v.grow(Vec::leak(std::vec![Span::EMPTY; 4])), None);
        assert_eq!(v.capacity(), 4);
        let mut old = None;
        for r in [3, 5, 7, 9, 11, 13] {
            if v.full() {
                let n = v.capacity() * 2;
                old = v.grow(Vec::leak(std::vec![Span::EMPTY; n]));
            }
            v.free(ranges[r], Q).unwrap();
        }
        assert_eq!(
            old.map(|s| s.len()),
            Some(4),
            "the array given before comes back"
        );
        assert_eq!(v.free_ranges(), 8);
        for r in [0, 2, 4, 6, 8, 10, 12, 14, 15] {
            v.free(ranges[r], Q).unwrap();
        }
        assert_eq!(v.free_ranges(), 1);
        assert_eq!(v.allocated(), 0);
        assert_eq!(v.alloc(64 * Q, Q), Ok(0));
    }

    #[test]
    fn churn_balances() {
        let mut v = Vmem::<256>::new(0xffff_c000_0000_0000, 1 << 30, Q);
        let mut rng = 0x9e37_79b9_u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut live: Vec<(u64, u64)> = Vec::new();
        for _ in 0..10_000 {
            if next() % 2 == 0 || live.is_empty() {
                let size = (1 + next() % 8) * Q;
                let align = Q << (next() % 4);
                if let Ok(a) = v.alloc(size, align) {
                    assert_eq!(a % align, 0);
                    live.push((a, size));
                }
            } else {
                let k = usize::try_from(next()).unwrap() % live.len();
                let (a, s) = live.swap_remove(k);
                v.free(a, s).unwrap();
            }
            assert_eq!(v.allocated(), live.iter().map(|l| l.1).sum::<u64>());
        }
        live.sort_unstable();
        for w in live.windows(2) {
            assert!(w[0].0 + w[0].1 <= w[1].0);
        }
        for (a, s) in live {
            v.free(a, s).unwrap();
        }
        assert_eq!(v.free_ranges(), 1);
    }
}
