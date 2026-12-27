// SPDX-License-Identifier: BSD-2-Clause
//! Per-CPU counters.
//!
//! A [`PerCpuCounter`] keeps one signed count per CPU, each on its own cache
//! line, so frequent updates from many CPUs never contend: each CPU only
//! touches its own line. Reading the total sums every CPU's count. An
//! increment and its matching decrement may happen on different CPUs (the
//! thread migrated), so individual counts can go negative; only the sum is
//! meaningful.
//!
//! Gates (revocable references to driver bindings) and interrupt-handler
//! teardown use these to count calls in flight (docs/drivers/model.md
//! §8.3, §9.2).
//!
//! Behavior reference: sys/kern/subr_counter.c (counter(9)).

use alloc::boxed::Box;
use core::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};

use hal::MAX_CPUS;

/// The CPUs that can run: [`PerCpuStats`] keeps a row for each. One until
/// the kernel knows how many it started.
static POSSIBLE: AtomicUsize = AtomicUsize::new(1);

/// Sets how many CPUs there are (`mp_ncpus`), once they are started and
/// before anything sizes per-CPU statistics by it.
pub fn set_possible(n: usize) {
    // Relaxed: read by later code on CPUs started after this store's
    // release by the scheduler's own publication.
    POSSIBLE.store(n.clamp(1, MAX_CPUS), Ordering::Relaxed);
}

/// How many there are, for the code of modules, which reaches functions
/// only.
#[inline(never)]
#[must_use]
pub(crate) fn possible() -> usize {
    POSSIBLE.load(Ordering::Relaxed)
}

/// Holds the thread on its CPU and says which that is, or nothing in an
/// interrupt handler. A call of its own: the code of modules would else make
/// one for each step.
#[inline(never)]
pub(crate) fn pin() -> Option<usize> {
    if !cfg!(target_os = "none") || hal::interrupt::active() {
        return None;
    }
    hal::critical::enter();
    Some(hal::cpu_id().index())
}

/// Ends what [`pin`] began.
#[inline(never)]
pub(crate) fn unpin() {
    hal::critical::exit();
}

/// One CPU's statistics, starting on a cache line of their own.
#[repr(C, align(64))]
#[derive(Debug)]
struct Row<const N: usize>([AtomicU64; N]);

/// A statistics structure of `N` words kept per CPU (`counter(9)`'s
/// `counter_u64_t`, an array of them): an update touches only this CPU's
/// row, a read sums the rows.
pub struct PerCpuStats<const N: usize> {
    rows: Box<[Row<N>]>,
}

impl<const N: usize> core::fmt::Debug for PerCpuStats<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PerCpuStats")
            .field("rows", &self.rows.len())
            .finish()
    }
}

impl<const N: usize> PerCpuStats<N> {
    /// All zero, two rows for each CPU there is now: its threads', and
    /// its interrupt handlers'.
    #[must_use]
    pub fn new() -> Self {
        let rows = Box::<[Row<N>]>::new_zeroed_slice(2 * possible());
        // SAFETY: a row is atomics only, for which all-zero bytes are
        // valid (zero).
        let rows = unsafe { rows.assume_init() };
        Self { rows }
    }

    /// This CPU's interrupt row (the second half); another's (a CPU
    /// beyond the rows, or nested interrupts) only shares its line, as
    /// the adds there are atomic.
    #[inline]
    fn interrupt_row(&self) -> &Row<N> {
        let half = self.rows.len() / 2;
        &self.rows[half + hal::cpu_id().index() % half]
    }

    /// Adds `n` to word `i` (`counter_u64_add`).
    #[inline]
    pub fn add(&self, i: usize, n: u64) {
        self.update([(i, n)], false);
    }

    /// [`Self::add`] of several words, by the price of one: a packet and
    /// its bytes.
    #[inline]
    pub fn add_all<const K: usize>(&self, words: [(usize, u64); K]) {
        if let Some(cpu) = pin() {
            // One that was started late has no row.
            let row = self.rows.get(cpu).filter(|_| cpu < self.rows.len() / 2);
            if let Some(row) = row {
                for (i, n) in words {
                    let Some(c) = row.0.get(i) else { continue };
                    // Relaxed: as in `update`.
                    let v = c.load(Ordering::Relaxed);
                    c.store(v.wrapping_add(n), Ordering::Relaxed);
                }
                unpin();
                return;
            }
            unpin();
        }
        self.update(words, false);
    }

    /// Takes `n` from word `i`.
    #[inline]
    pub fn sub(&self, i: usize, n: u64) {
        self.update([(i, n)], true);
    }

    /// Each word plus its number (less, with `sub`), on this CPU's row. As amd64's
    /// `counter_u64_add` is one unlocked `add` to the CPU's own copy, a
    /// thread changes its CPU's thread row with a plain load and store,
    /// with no lock prefix (no barrier draining the store buffer), in a
    /// critical section so no other thread of the CPU comes between them.
    /// Interrupt handlers, which could, count in a row of their own with
    /// atomic adds, as does a CPU started after the rows were made.
    #[inline]
    fn update<const K: usize>(&self, words: [(usize, u64); K], sub: bool) {
        if cfg!(target_os = "none") && !hal::interrupt::active() {
            hal::critical::enter();
            let cpu = hal::cpu_id().index();
            if cpu < self.rows.len() / 2 {
                let row = &self.rows[cpu].0;
                for (i, n) in words {
                    let Some(c) = row.get(i) else { continue };
                    // Relaxed: a statistic only this CPU's threads write, and
                    // none of them can run until the store is done.
                    let v = c.load(Ordering::Relaxed);
                    let v = if sub {
                        v.wrapping_sub(n)
                    } else {
                        v.wrapping_add(n)
                    };
                    c.store(v, Ordering::Relaxed);
                }
                hal::critical::exit();
                return;
            }
            hal::critical::exit();
        }
        let row = &self.interrupt_row().0;
        for (i, n) in words {
            let Some(c) = row.get(i) else { continue };
            // Relaxed: a statistic.
            if sub {
                c.fetch_sub(n, Ordering::Relaxed);
            } else {
                c.fetch_add(n, Ordering::Relaxed);
            }
        }
    }

    /// Word `i` summed over the CPUs (`counter_u64_fetch`).
    #[must_use]
    pub fn get(&self, i: usize) -> u64 {
        if i >= N {
            return 0;
        }
        self.rows
            .iter()
            // Relaxed: a statistic.
            .fold(0u64, |a, r| a.wrapping_add(r.0[i].load(Ordering::Relaxed)))
    }

    /// Word `i` to zero.
    pub fn clear_word(&self, i: usize) {
        if i < N {
            for r in &*self.rows {
                // Relaxed: a statistic.
                r.0[i].store(0, Ordering::Relaxed);
            }
        }
    }

    /// Every word to zero (`counter_u64_zero`).
    pub fn clear(&self) {
        for r in &*self.rows {
            for c in &r.0 {
                // Relaxed: a statistic.
                c.store(0, Ordering::Relaxed);
            }
        }
    }
}

impl<const N: usize> Default for PerCpuStats<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// One statistic kept per CPU (`counter_u64_t`).
#[derive(Debug, Default)]
pub struct PerCpuU64(PerCpuStats<1>);

impl PerCpuU64 {
    #[must_use]
    pub fn new() -> Self {
        Self(PerCpuStats::new())
    }

    /// `counter_u64_add`.
    #[inline]
    pub fn add(&self, n: u64) {
        self.0.add(0, n);
    }

    /// `counter_u64_fetch`.
    #[must_use]
    pub fn get(&self) -> u64 {
        self.0.get(0)
    }
}

/// `N` system-wide statistics kept per CPU in a `static`, from before there
/// is a heap (FreeBSD's `vm_cnt`, which counts in `pcpu` from the start).
/// For what is counted on every system call, fault and switch: an update is
/// a plain load and store to a line only this CPU writes.
#[derive(Debug)]
pub struct CpuWords<const N: usize> {
    rows: [CpuRows<N>; MAX_CPUS],
}

/// One CPU's: what its threads count, and what its interrupt handlers do,
/// which could come between a thread's load and store.
#[derive(Debug)]
struct CpuRows<const N: usize> {
    threads: Row<N>,
    interrupts: Row<N>,
}

impl<const N: usize> CpuWords<N> {
    /// All zero.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            rows: [const {
                CpuRows {
                    threads: Row([const { AtomicU64::new(0) }; N]),
                    interrupts: Row([const { AtomicU64::new(0) }; N]),
                }
            }; MAX_CPUS],
        }
    }

    /// Adds `n` to word `i` (`VM_CNT_ADD`), from any context but an NMI.
    #[inline]
    pub fn add(&self, i: usize, n: u64) {
        if let Some(cpu) = pin() {
            // Relaxed: a statistic only this CPU's threads write, and none
            // of them can run until the store is done.
            let c = &self.rows[cpu].threads.0[i];
            c.store(c.load(Ordering::Relaxed).wrapping_add(n), Ordering::Relaxed);
            unpin();
        } else {
            // Relaxed: a statistic.
            self.rows[hal::cpu_id().index()].interrupts.0[i].fetch_add(n, Ordering::Relaxed);
        }
    }

    /// Adds one to word `i` with interrupts masked, outside interrupt
    /// handlers: with no critical section to enter. Called elsewhere, it
    /// may lose counts, no more.
    #[inline]
    pub fn count_masked(&self, i: usize) {
        // Relaxed: as in `add`; masked interrupts keep other threads away.
        let c = &self.rows[hal::cpu_id().index()].threads.0[i];
        c.store(c.load(Ordering::Relaxed).wrapping_add(1), Ordering::Relaxed);
    }

    /// Word `i` summed over the CPUs.
    #[must_use]
    pub fn get(&self, i: usize) -> u64 {
        // Relaxed: a statistic.
        self.rows.iter().fold(0u64, |a, r| {
            a.wrapping_add(r.threads.0[i].load(Ordering::Relaxed))
                .wrapping_add(r.interrupts.0[i].load(Ordering::Relaxed))
        })
    }
}

impl<const N: usize> Default for CpuWords<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// One CPU's count, alone on its cache line.
#[repr(align(64))]
#[derive(Debug)]
struct Slot(AtomicI64);

/// A counter with one count per CPU.
#[derive(Debug)]
pub struct PerCpuCounter {
    slots: [Slot; MAX_CPUS],
}

impl PerCpuCounter {
    /// A counter at zero.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [const { Slot(AtomicI64::new(0)) }; MAX_CPUS],
        }
    }

    /// Adds `n` to this CPU's count. The add is atomic because a migration
    /// between finding the CPU and adding could land it on another CPU's
    /// slot; that is rare, so the line is almost never shared. `order`
    /// orders the add like any atomic read-modify-write.
    #[inline]
    pub fn add(&self, n: i64, order: Ordering) {
        self.slots[hal::cpu_id().index()].0.fetch_add(n, order);
    }

    /// [`Self::add`], returning the slot added to, for [`Self::add_to`].
    #[inline]
    pub fn add_noting(&self, n: i64, order: Ordering) -> usize {
        let slot = hal::cpu_id().index();
        self.slots[slot].0.fetch_add(n, order);
        slot
    }

    /// Adds to the slot [`Self::add_noting`] gave. An addition undone in its own slot is never
    /// seen by [`Self::sum`] without the addition; split between two slots it can be, and then
    /// cancels another's count.
    #[inline]
    pub fn add_to(&self, slot: usize, n: i64, order: Ordering) {
        self.slots[slot].0.fetch_add(n, order);
    }

    /// The sum over every CPU. Updates made meanwhile may or may not be
    /// counted; with no updates in flight it is exact. `order` applies to
    /// each slot's load.
    #[must_use]
    pub fn sum(&self, order: Ordering) -> i64 {
        self.slots.iter().map(|s| s.0.load(order)).sum()
    }
}

impl Default for PerCpuCounter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_across_slots() {
        let c = PerCpuCounter::new();
        assert_eq!(c.sum(Ordering::Relaxed), 0);
        c.add(5, Ordering::Relaxed);
        c.add(-2, Ordering::Relaxed);
        // A decrement recorded on another CPU's slot (a migrated thread).
        c.slots[3].0.fetch_sub(3, Ordering::Relaxed);
        assert_eq!(c.sum(Ordering::Relaxed), 0);
        assert_eq!(
            c.slots[3].0.load(Ordering::Relaxed),
            -3,
            "slots go negative"
        );
        assert_eq!(align_of::<Slot>(), 64);
    }

    #[test]
    fn words_sum_threads_and_interrupts() {
        static W: CpuWords<3> = CpuWords::new();
        W.add(1, 4);
        W.count_masked(1);
        W.rows[3].interrupts.0[1].store(10, Ordering::Relaxed);
        W.count_masked(2);
        assert_eq!([W.get(0), W.get(1), W.get(2)], [0, 15, 1]);
        assert_eq!(align_of::<CpuRows<3>>(), 64, "no line shared by two CPUs");
    }

    #[test]
    fn stats_sum_rows() {
        let s = PerCpuStats::<3>::new();
        s.add(1, 4);
        s.add_all([(1, 1), (3, 7)]);
        s.sub(1, 2);
        s.add(7, 1);
        assert_eq!(s.get(1), 3);
        assert_eq!(s.get(7), 0);
        s.clear();
        assert_eq!(s.get(1), 0);
        assert_eq!(align_of::<Row<3>>(), 64);
    }
}
