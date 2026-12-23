// SPDX-License-Identifier: BSD-2-Clause
//! The checker against the standard litmus tests: exactly the outcomes the
//! C++20 model allows, or, where the crate says so, fewer.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use modelcheck::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release, SeqCst};
use modelcheck::atomic::{AtomicBool, AtomicU64, Ordering, fence};
use modelcheck::{Data, Model, Report, Threads, check, choose, spin};

type X = AtomicU64;

type Outcomes<const N: usize> = BTreeSet<([u64; N], u64, u64)>;

/// Runs `threads` over two locations at zero, and returns every
/// combination of their results with the final values: the same whether or
/// not runs are cut.
fn outcomes<const N: usize>(threads: [fn(&X, &X) -> u64; N]) -> Outcomes<N> {
    let (cut, report) = outcomes_of(Model::new(), threads);
    let (all, full) = outcomes_of(Model::new().without_cuts(), threads);
    assert_eq!(cut, all, "cutting runs hides outcomes");
    assert!(report.runs <= full.runs);
    cut
}

fn outcomes_of<const N: usize>(
    model: Model,
    threads: [fn(&X, &X) -> u64; N],
) -> (Outcomes<N>, Report) {
    let seen = Arc::new(Mutex::new(BTreeSet::new()));
    let report = model.run(|m| {
        let xy = Arc::new((X::new(0), X::new(0)));
        let results = Arc::new(Mutex::new([0; N]));
        for (i, f) in threads.into_iter().enumerate() {
            let (xy, results) = (xy.clone(), results.clone());
            m.spawn(move || {
                let r = f(&xy.0, &xy.1);
                results.lock().unwrap()[i] = r;
            });
        }
        let seen = seen.clone();
        m.finally(move || {
            let r = *results.lock().unwrap();
            let end = (r, xy.0.load(Relaxed), xy.1.load(Relaxed));
            seen.lock().unwrap().insert(end);
        });
    });
    let seen = seen.lock().unwrap().clone();
    (seen, report.unwrap())
}

/// The results alone.
fn results<const N: usize>(threads: [fn(&X, &X) -> u64; N]) -> BTreeSet<[u64; N]> {
    outcomes(threads).into_iter().map(|(r, ..)| r).collect()
}

/// Two loads as one result: 10 times the first, plus the second.
fn both(a: &X, b: &X, order: Ordering) -> u64 {
    let a = a.load(order);
    a * 10 + b.load(order)
}

#[test]
fn store_buffering() {
    let relaxed = results([
        |x, y| {
            x.store(1, Release);
            y.load(Acquire)
        },
        |x, y| {
            y.store(1, Release);
            x.load(Acquire)
        },
    ]);
    assert_eq!(relaxed, [[0, 0], [0, 1], [1, 0], [1, 1]].into());
    let fences = results([
        |x, y| {
            x.store(1, Relaxed);
            fence(SeqCst);
            y.load(Relaxed)
        },
        |x, y| {
            y.store(1, Relaxed);
            fence(SeqCst);
            x.load(Relaxed)
        },
    ]);
    assert_eq!(fences, [[0, 1], [1, 0], [1, 1]].into());
    let one_fence = results([
        |x, y| {
            x.store(1, Relaxed);
            fence(SeqCst);
            y.load(Relaxed)
        },
        |x, y| {
            y.store(1, Relaxed);
            fence(AcqRel);
            x.load(Relaxed)
        },
    ]);
    assert!(one_fence.contains(&[0, 0]));
    let operations = results([
        |x, y| {
            x.store(1, SeqCst);
            y.load(SeqCst)
        },
        |x, y| {
            y.store(1, SeqCst);
            x.load(SeqCst)
        },
    ]);
    assert_eq!(operations, [[0, 1], [1, 0], [1, 1]].into());
}

#[test]
fn message_passing() {
    let relaxed = results([
        |x, y| {
            x.store(1, Relaxed);
            y.store(1, Relaxed);
            0
        },
        |x, y| both(y, x, Relaxed),
    ]);
    assert_eq!(relaxed, [[0, 0], [0, 1], [0, 10], [0, 11]].into());
    let ordered: BTreeSet<_> = [[0, 0], [0, 1], [0, 11]].into();
    let release = results([
        |x, y| {
            x.store(1, Relaxed);
            y.store(1, Release);
            0
        },
        |x, y| both(y, x, Acquire),
    ]);
    assert_eq!(release, ordered);
    let fences = results([
        |x, y| {
            x.store(1, Relaxed);
            fence(Release);
            y.store(1, Relaxed);
            0
        },
        |x, y| {
            let a = y.load(Relaxed);
            fence(Acquire);
            a * 10 + x.load(Relaxed)
        },
    ]);
    assert_eq!(fences, ordered);
}

#[test]
fn a_read_modify_write_carries_a_release_on() {
    let r = results([
        |x, y| {
            x.store(1, Relaxed);
            y.store(1, Release);
            0
        },
        |_, y| y.fetch_add(1, Relaxed),
        |x, y| both(y, x, Acquire),
    ]);
    // 2 is the release plus one: whoever reads it sees `x`.
    assert!(r.contains(&[0, 1, 21]));
    assert!(!r.contains(&[0, 1, 20]));
    // 1 with the add before the store is the add's own: it shows nothing.
    assert!(r.contains(&[0, 0, 10]));
}

#[test]
fn one_location_is_coherent() {
    let r = results([
        |x, _| {
            x.store(1, Relaxed);
            x.store(2, Relaxed);
            0
        },
        |x, _| both(x, x, Relaxed),
    ]);
    let want: BTreeSet<_> = [0, 1, 2, 11, 12, 22].map(|v| [0, v]).into();
    assert_eq!(r, want);
}

#[test]
fn stores_need_not_end_in_the_order_they_ran() {
    let threads = |order: Ordering| -> [fn(&X, &X) -> u64; 2] {
        if order == Relaxed {
            [
                |x, y| {
                    x.store(1, Relaxed);
                    y.store(2, Relaxed);
                    0
                },
                |x, y| {
                    y.store(1, Relaxed);
                    x.store(2, Relaxed);
                    0
                },
            ]
        } else {
            [
                |x, y| {
                    x.store(1, SeqCst);
                    y.store(2, SeqCst);
                    0
                },
                |x, y| {
                    y.store(1, SeqCst);
                    x.store(2, SeqCst);
                    0
                },
            ]
        }
    };
    let first_of_each = ([0, 0], 1, 1);
    assert!(outcomes(threads(Relaxed)).contains(&first_of_each));
    assert!(!outcomes(threads(SeqCst)).contains(&first_of_each));
}

#[test]
fn two_readers_of_independent_stores() {
    let disagree = [0, 0, 10, 10];
    let acquire = results([
        |x, _| {
            x.store(1, Release);
            0
        },
        |_, y| {
            y.store(1, Release);
            0
        },
        |x, y| both(x, y, Acquire),
        |x, y| both(y, x, Acquire),
    ]);
    assert!(acquire.contains(&disagree));
    let sc = results([
        |x, _| {
            x.store(1, SeqCst);
            0
        },
        |_, y| {
            y.store(1, SeqCst);
            0
        },
        |x, y| both(x, y, SeqCst),
        |x, y| both(y, x, SeqCst),
    ]);
    assert!(!sc.contains(&disagree));
    assert_eq!(sc.len(), 15);
}

#[test]
fn read_modify_writes_are_atomic() {
    let add = outcomes([
        |x, _| x.fetch_add(1, Relaxed),
        |x, _| x.fetch_add(1, Relaxed),
        |x, _| x.fetch_add(1, Relaxed),
    ]);
    assert_eq!(add.len(), 6);
    assert!(add.iter().all(|&(_, x, _)| x == 3));
    let take = outcomes([
        |x, _| u64::from(x.compare_exchange(0, 5, Relaxed, Relaxed).is_ok()),
        |x, _| u64::from(x.compare_exchange(0, 7, Relaxed, Relaxed).is_ok()),
    ]);
    assert_eq!(take, [([1, 0], 5, 0), ([0, 1], 7, 0)].into());
}

/// A flag guards data; `order` is the store's.
fn publish(order: Ordering) -> impl Fn(&mut Threads) {
    move |m| {
        let s = Arc::new((AtomicBool::new(false), Data::new(0)));
        let t = s.clone();
        m.spawn(move || {
            t.1.write(42);
            t.0.store(true, order);
        });
        m.spawn(move || {
            while !s.0.load(Acquire) {
                spin();
            }
            assert_eq!(s.1.read(), 42);
        });
    }
}

#[test]
fn data_races_are_found() {
    check(publish(Release));
    let f = Model::new().run(publish(Relaxed)).unwrap_err();
    assert!(f.message.starts_with("data race"), "{f}");
    assert!(f.trace.contains("store #0 = 1 Relaxed"), "{f}");
}

#[test]
fn a_wait_nothing_ends_is_found() {
    let f = Model::new()
        .run(|m| {
            let x = Arc::new(X::new(0));
            let y = x.clone();
            m.spawn(move || y.store(1, Relaxed));
            m.spawn(move || {
                while x.load(Relaxed) != 2 {
                    spin();
                }
            });
        })
        .unwrap_err();
    assert_eq!(f.message, "a wait that nothing can end");
}

#[test]
fn waits_on_each_other_end() {
    check(|m| {
        let s = Arc::new([X::new(0), X::new(0)]);
        for me in 0..2 {
            let s = s.clone();
            m.spawn(move || {
                for round in 1..=2 {
                    s[me].store(round, Release);
                    while s[1 - me].load(Acquire) < round {
                        spin();
                    }
                }
            });
        }
    });
}

#[test]
fn an_unfinished_check_fails() {
    let test = |m: &mut Threads| {
        for _ in 0..2 {
            m.spawn(|| {
                let _ = choose(3);
            });
        }
    };
    assert_eq!(Model::new().run(test).unwrap().runs, 9);
    let f = Model::new().max_runs(8).run(test).unwrap_err();
    assert_eq!(f.message, "not finished after 8 runs");
}

#[test]
fn an_endless_loop_fails() {
    let f = Model::new()
        .run(|m| {
            m.spawn(|| {
                let x = X::new(0);
                loop {
                    x.store(1, Relaxed);
                }
            });
        })
        .unwrap_err();
    assert!(f.message.starts_with("still going"), "{f}");
}
