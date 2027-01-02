// SPDX-License-Identifier: BSD-2-Clause
use alloc::vec;
use alloc::vec::Vec;

use super::{Cpus, Random, next_after, run};

/// Made-up CPUs: each runs one thread if it has any and the rest wait.
#[derive(Debug, Default)]
struct Fake {
    load: Vec<usize>,
    /// CPUs whose core has another busy CPU.
    shared: Vec<bool>,
    /// Pairs (from, to) between which no thread may move.
    barred: Vec<(usize, usize)>,
    repicked: Vec<usize>,
    moves: Vec<(usize, usize)>,
}

impl Fake {
    fn new(load: &[usize]) -> Self {
        Self {
            load: load.to_vec(),
            shared: vec![false; load.len()],
            ..Self::default()
        }
    }
}

impl Cpus for Fake {
    fn count(&self) -> usize {
        self.load.len()
    }

    fn load(&self, cpu: usize) -> usize {
        self.load[cpu]
    }

    fn waiting(&self, cpu: usize) -> usize {
        self.load[cpu].saturating_sub(1)
    }

    fn shared(&self, cpu: usize) -> bool {
        self.shared[cpu]
    }

    fn repick(&mut self, cpu: usize) {
        self.repicked.push(cpu);
    }

    fn transfer(&mut self, high: usize, low: usize) -> bool {
        if self.barred.contains(&(high, low))
            || self.waiting(high) == 0
            || self.load[high] <= self.load[low]
        {
            return false;
        }
        self.load[high] -= 1;
        self.load[low] += 1;
        self.moves.push((high, low));
        true
    }
}

/// Runs the balancer once for each of several random sequences.
fn each_seed(make: impl Fn() -> Fake, check: impl Fn(&Fake, u32)) {
    for seed in 0..200 {
        let mut f = make();
        run(&mut f, &mut Random(seed));
        check(&f, seed);
    }
}

#[test]
fn a_waiting_thread_goes_to_the_least_loaded_cpu() {
    each_seed(
        || Fake::new(&[3, 1, 2, 0]),
        |f, seed| {
            assert_eq!(f.moves.first(), Some(&(0, 3)), "seed {seed}");
            assert_eq!(f.load.iter().sum::<usize>(), 6);
        },
    );
}

#[test]
fn loads_that_differ_by_one_are_swapped() {
    // Three threads on two CPUs: the one that waits changes CPU.
    each_seed(
        || Fake::new(&[2, 1]),
        |f, seed| {
            assert_eq!(f.load, [1, 2], "seed {seed}");
            assert_eq!(f.moves, [(0, 1)]);
        },
    );
}

#[test]
fn a_cpu_given_a_thread_gives_none_in_the_same_run() {
    each_seed(|| Fake::new(&[2, 1]), |f, _| assert_eq!(f.moves.len(), 1));
    // Every donor gives at most one, and no taker gives.
    each_seed(
        || Fake::new(&[5, 0, 0, 4]),
        |f, seed| {
            assert_eq!(f.moves.len(), 2, "seed {seed}");
            let mut from: Vec<usize> = f.moves.iter().map(|m| m.0).collect();
            from.sort_unstable();
            assert_eq!(from, [0, 3]);
            assert!(f.moves.iter().all(|m| m.1 == 1 || m.1 == 2));
        },
    );
}

#[test]
fn equal_loads_stay() {
    each_seed(
        || Fake::new(&[2, 2, 2]),
        |f, seed| {
            assert!(f.moves.is_empty(), "seed {seed}");
            assert!(f.repicked.is_empty());
        },
    );
}

#[test]
fn single_threads_are_told_to_choose_again_once() {
    each_seed(
        || Fake::new(&[1, 0, 1, 0]),
        |f, seed| {
            assert!(f.moves.is_empty(), "seed {seed}");
            assert_eq!(f.repicked.len(), 1);
            assert!(f.repicked[0] == 0 || f.repicked[0] == 2);
        },
    );
}

#[test]
fn idle_cpus_do_nothing() {
    each_seed(
        || Fake::new(&[0, 0]),
        |f, _| assert!(f.moves.is_empty() && f.repicked.is_empty()),
    );
    each_seed(
        || Fake::new(&[4]),
        |f, _| assert!(f.moves.is_empty() && f.repicked.is_empty()),
    );
}

#[test]
fn a_barred_cpu_is_passed_over_for_the_next() {
    each_seed(
        || {
            let mut f = Fake::new(&[3, 0, 1]);
            f.barred.push((0, 1));
            f
        },
        |f, seed| assert_eq!(f.moves, [(0, 2)], "seed {seed}"),
    );
    // Barred everywhere: nothing moves, and the run ends.
    each_seed(
        || {
            let mut f = Fake::new(&[3, 0, 0]);
            f.barred.extend([(0, 1), (0, 2)]);
            f
        },
        |f, seed| assert!(f.moves.is_empty(), "seed {seed}"),
    );
}

#[test]
fn a_core_to_itself_is_preferred_among_equal_loads() {
    each_seed(
        || {
            let mut f = Fake::new(&[3, 0, 0]);
            f.shared[1] = true;
            f
        },
        |f, seed| assert_eq!(f.moves, [(0, 2)], "seed {seed}"),
    );
    // Less load still counts for more.
    each_seed(
        || {
            let mut f = Fake::new(&[4, 0, 1]);
            f.shared[1] = true;
            f
        },
        |f, seed| assert_eq!(f.moves.first(), Some(&(0, 1)), "seed {seed}"),
    );
}

#[test]
fn sixty_four_cpus_fit() {
    let mut load = vec![1; 64];
    load[63] = 3;
    load[0] = 0;
    each_seed(
        || Fake::new(&load),
        |f, seed| assert_eq!(f.moves, [(63, 0)], "seed {seed}"),
    );
}

#[test]
fn the_next_run_is_half_to_one_and_a_half_intervals_away() {
    let mut r = Random(1);
    let (mut least, mut most) = (u32::MAX, 0);
    for _ in 0..10_000 {
        let n = next_after(127, &mut r);
        least = least.min(n);
        most = most.max(n);
    }
    assert!(least >= 63 && most <= 63 + 126, "{least}..{most}");
    assert!(least < 70 && most > 180, "{least}..{most}");
    assert_eq!(next_after(0, &mut r), 1);
    assert_eq!(next_after(1, &mut r), 1);
}
