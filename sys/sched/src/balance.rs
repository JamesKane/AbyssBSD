// SPDX-License-Identifier: BSD-2-Clause
//! The periodic load balancer's decisions (ULE's `sched_balance`).
//!
//! An idle CPU takes work from a busy one by itself. Nothing else evens out
//! CPUs that are all busy, some with more threads than others: three threads
//! on two CPUs would leave two of them sharing one CPU for good. So about once
//! a second one CPU looks at all of them and moves a waiting thread from each
//! of the most loaded to the least loaded. A pair whose loads differ by one
//! swaps loads, so the thread that waits is not always the same one.
//!
//! This file is the loop, over an interface the scheduler implements for its
//! CPUs and the tests for made-up ones. FreeBSD searches its topology tree for
//! the least loaded path; here the CPUs are one flat group, and a CPU whose
//! core is otherwise idle is preferred among equally loaded ones.
//!
//! Behavior reference: sys/kern/sched_ule.c (`sched_balance`,
//! `sched_balance_group`, `sched_balance_pair`, `cpu_search_highest`,
//! `cpu_search_lowest`, `sched_random`).

/// The CPUs as the balancer sees them. Loads are read without locks and may be
/// stale: [`Cpus::transfer`] looks again.
pub(crate) trait Cpus {
    /// How many there are; at most 64.
    fn count(&self) -> usize;
    /// Threads waiting on `cpu` plus the one it runs (`tdq_load`).
    fn load(&self, cpu: usize) -> usize;
    /// Threads waiting on `cpu` (`tdq_transferable`).
    fn waiting(&self, cpu: usize) -> usize;
    /// Whether another CPU of `cpu`'s core is busy.
    fn shared(&self, cpu: usize) -> bool;
    /// Tells the thread running on `cpu` to choose its CPU again at its next
    /// switch (`TDF_PICKCPU`).
    fn repick(&mut self, cpu: usize);
    /// Moves one waiting thread from `high` to `low` if `high` still has one
    /// that may run there and is still the more loaded. Whether one moved.
    fn transfer(&mut self, high: usize, low: usize) -> bool;
}

/// `sched_random`'s generator: the upper 16 bits of a linear congruential
/// sequence.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Random(pub(crate) u32);

impl Random {
    pub(crate) fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(69069).wrapping_add(5);
        self.0 >> 16
    }
}

/// The ticks to the next run: from half the interval to one and a half
/// (`sched_balance`'s `balance_ticks`).
pub(crate) fn next_after(interval: u32, r: &mut Random) -> u32 {
    let interval = interval.max(1);
    (interval / 2).max(1) + r.next() % interval
}

fn has(mask: u64, cpu: usize) -> bool {
    mask >> cpu & 1 != 0
}

/// The most loaded CPU of `mask` that has any load; ties go to either
/// (`sched_highest` with a least load of 1).
fn highest(c: &impl Cpus, mask: u64, r: &mut Random) -> Option<usize> {
    let mut best: Option<(i64, usize)> = None;
    for cpu in (0..c.count()).rev() {
        let l = c.load(cpu);
        if l < 1 || !has(mask, cpu) {
            continue;
        }
        let key = load_key(l) - i64::from(r.next() % 256);
        if best.is_none_or(|(b, _)| key > b) {
            best = Some((key, cpu));
        }
    }
    best.map(|(_, cpu)| cpu)
}

/// The least loaded CPU of `mask` with a load of `most` or less, one with its
/// core to itself before one without; ties go to either (`sched_lowest`).
fn lowest(c: &impl Cpus, mask: u64, most: usize, r: &mut Random) -> Option<usize> {
    let mut best: Option<(i64, usize)> = None;
    for cpu in (0..c.count()).rev() {
        let l = c.load(cpu);
        if l > most || !has(mask, cpu) {
            continue;
        }
        // Half a thread's worth, which the noise below cannot outweigh.
        let shared = if c.shared(cpu) { 128 } else { 0 };
        let key = load_key(l) + shared - i64::from(r.next() % 128);
        if best.is_none_or(|(b, _)| key < b) {
            best = Some((key, cpu));
        }
    }
    best.map(|(_, cpu)| cpu)
}

fn load_key(load: usize) -> i64 {
    i64::try_from(load).unwrap_or(i64::MAX / 512) * 256
}

/// One run of the balancer (`sched_balance_group` over every CPU).
pub(crate) fn run(c: &mut impl Cpus, r: &mut Random) {
    let n = c.count().min(64);
    let mut donors = if n == 64 { u64::MAX } else { (1 << n) - 1 };
    // Bounded: every turn takes a CPU out of `donors`.
    for _ in 0..n {
        let Some(high) = highest(c, donors, r) else {
            // No CPU is left that has threads to give.
            return;
        };
        donors &= !(1 << high);
        let mut takers = donors;
        if takers == 0 {
            return;
        }
        if c.load(high) == 1 {
            // Its one thread runs and cannot be moved from here: it is told to
            // choose again. Nothing is more loaded, so this is the end.
            c.repick(high);
            return;
        }
        let mut looked_at_all = true;
        // Bounded: every turn takes a CPU out of `takers` or ends.
        for _ in 0..n {
            if c.waiting(high) == 0 {
                break;
            }
            let Some(low) = lowest(c, takers, c.load(high).saturating_sub(1), r) else {
                if looked_at_all {
                    // No CPU at all is less loaded than the most loaded.
                    return;
                }
                break;
            };
            if c.transfer(high, low) {
                // One that was given a thread gives none this time.
                donors &= !(1 << low);
                break;
            }
            // Nothing on `high` may run on `low`: another, then.
            takers &= !(1 << low);
            looked_at_all = false;
        }
    }
}

#[cfg(test)]
mod tests;
