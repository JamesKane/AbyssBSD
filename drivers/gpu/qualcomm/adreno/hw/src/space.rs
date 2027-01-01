// SPDX-License-Identifier: BSD-2-Clause
//! A process's addresses in the core's lower table: which spans hold a buffer. User space
//! places most buffers itself; the driver places the rest in the first gap that fits.

use alloc::collections::BTreeMap;

const PAGE: u64 = 0x1000;

/// The spans in use, by their first address.
#[derive(Clone, Debug)]
pub struct Space {
    start: u64,
    end: u64,
    used: BTreeMap<u64, u64>,
}

/// The span is not whole pages inside the space, or holds something already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken;

impl Space {
    /// The addresses from `start`, `len` bytes of them.
    #[must_use]
    pub const fn new(start: u64, len: u64) -> Self {
        Self {
            start,
            end: start.saturating_add(len),
            used: BTreeMap::new(),
        }
    }

    fn free(&self, at: u64, len: u64) -> bool {
        let Some(end) = at.checked_add(len) else {
            return false;
        };
        if len == 0
            || !at.is_multiple_of(PAGE)
            || !len.is_multiple_of(PAGE)
            || at < self.start
            || end > self.end
        {
            return false;
        }
        let before = self.used.range(..end).next_back();
        before.is_none_or(|(&a, &l)| a + l <= at)
    }

    /// Takes the span a program chose.
    ///
    /// # Errors
    ///
    /// [`Taken`].
    pub fn reserve(&mut self, at: u64, len: u64) -> Result<(), Taken> {
        if !self.free(at, len) {
            return Err(Taken);
        }
        self.used.insert(at, len);
        Ok(())
    }

    /// Takes the first gap of `len` bytes.
    pub fn allocate(&mut self, len: u64) -> Option<u64> {
        if len == 0 || !len.is_multiple_of(PAGE) {
            return None;
        }
        let mut at = self.start;
        for (&a, &l) in &self.used {
            if a.checked_sub(at).is_some_and(|gap| gap >= len) {
                break;
            }
            at = a + l;
        }
        self.reserve(at, len).ok().map(|()| at)
    }

    /// Gives the span at `at` back; its length, if there was one.
    pub fn release(&mut self, at: u64) -> Option<u64> {
        self.used.remove(&at)
    }

    /// Every span, for taking the space down.
    pub fn spans(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.used.iter().map(|(&a, &l)| (a, l))
    }
}
