// SPDX-License-Identifier: BSD-2-Clause
//! Whose turn it is to change a stack's rules and tables.
//!
//! What takes long, as merging two tables of many thousands, is done without
//! the lock that packets' states and other requests need, on a copy that is
//! then put in the old one's place. That holds only if nobody changes the
//! original meanwhile: so those who change one take turns, in the order they
//! came, and sleep until theirs. Packets take none, nor does who only looks.
//!
//! Behavior reference: `pf_rules_lock` as a writer has it, pf_ioctl.c.

use core::sync::atomic::{AtomicU32, Ordering};

use abi::errno::Errno;

use crate::Pf;
use crate::rulesets::Rulesets;

/// Numbers, as at a counter.
#[derive(Debug, Default)]
pub(crate) struct Turns {
    next: AtomicU32,
    serving: AtomicU32,
}

/// The turn, until it is dropped.
#[must_use]
pub(crate) struct Turn<'a>(&'a Pf);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        // Release: the next sees what this one did.
        self.0.turns.serving.fetch_add(1, Ordering::Release);
        (self.0.host.wake)();
    }
}

impl Pf {
    /// Sleeps until it is the caller's turn. Whoever has one must not ask
    /// for another.
    pub(crate) fn turn(&self) -> Turn<'_> {
        // Relaxed: only the number counts.
        let mine = self.turns.next.fetch_add(1, Ordering::Relaxed);
        // Acquire: with the last one's release.
        let mut due = || self.turns.serving.load(Ordering::Acquire) == mine;
        if !due() {
            (self.host.wait)(&mut due);
        }
        Turn(self)
    }

    /// The turn, if nobody has it.
    pub(crate) fn try_turn(&self) -> Option<Turn<'_>> {
        let now = self.turns.serving.load(Ordering::Acquire);
        let next = &self.turns.next;
        next.compare_exchange(
            now,
            now.wrapping_add(1),
            Ordering::Relaxed,
            Ordering::Relaxed,
        )
        .ok()?;
        Some(Turn(self))
    }

    /// [`Turn::prepare`], as a turn of its own.
    pub(crate) fn prepare<R>(&self, f: impl FnOnce(&mut Rulesets) -> R) -> R {
        self.turn().prepare(f)
    }
}

impl Turn<'_> {
    /// Changes the rule sets or tables in force: what packets go by follows.
    pub(crate) fn change<R>(&self, f: impl FnOnce(&mut Rulesets) -> R) -> R {
        self.prepare(|t| {
            let r = f(t);
            self.0.world.replace(t.world());
            r
        })
    }

    /// Changes only what is not in force yet, or not until
    /// [`publish`](Self::publish). What is no longer wanted is dropped
    /// without the lock.
    pub(crate) fn prepare<R>(&self, f: impl FnOnce(&mut Rulesets) -> R) -> R {
        let mut t = self.0.rulesets.lock();
        let r = f(&mut t);
        let gone = core::mem::take(&mut t.tables.gone);
        let fresh = core::mem::take(&mut t.tables.fresh);
        drop(t);
        drop(gone);
        fresh.iter().for_each(crate::tables::Content::zero);
        r
    }

    /// Puts what was prepared in force.
    pub(crate) fn publish(&self) {
        self.change(|_| ());
    }

    /// Does `f` to each of `all`, a part at a time: there may be too many to
    /// hold the lock for. Packets see it when all are done.
    ///
    /// # Errors
    ///
    /// The first that `f` gives, with those before it done and not in force.
    pub(crate) fn each<T>(
        &self,
        all: impl IntoIterator<Item = T>,
        mut f: impl FnMut(&mut Rulesets, T) -> Result<(), Errno>,
    ) -> Result<(), Errno> {
        const PART: usize = 256;
        let mut all = all.into_iter().fuse().peekable();
        while all.peek().is_some() {
            let part = all.by_ref().take(PART);
            self.prepare(|t| {
                let mut part = part;
                part.try_for_each(|x| f(t, x))
            })?;
        }
        Ok(())
    }
}
