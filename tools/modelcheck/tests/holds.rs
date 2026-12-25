// SPDX-License-Identifier: BSD-2-Clause
//! The model of `bus::holds` (docs/drivers/model.md §8.5): the kernel's own
//! `Holds`, over the checker's atomics.
//!
//! What must hold: whoever has a hold uses a device that is on, and sees it
//! as switching it on left it; and what switches it off, or takes its
//! registers back, comes after every use. The device is one word, written by
//! each change and read by each use: were either wrong, the two would race.

use std::sync::Arc;

use modelcheck::{Data, Failure, Model, Report, Threads};

/// A copy of the word as module `$name`. `$name::falls`: `users` threads
/// that try for a hold each, against one that switches the device off and on
/// again. `$name::closes`: the same against a detach.
macro_rules! holds {
    ($($name:ident)*) => {$(
        #[allow(dead_code, unreachable_pub, reason = "the kernel's code, whole")]
        mod $name {
            include!(concat!(env!("OUT_DIR"), "/", stringify!($name), ".rs"));

            fn user(shared: &super::Arc<(Holds, super::Data<bool>)>) -> impl FnOnce() + use<> {
                let shared = shared.clone();
                move || {
                    let (holds, device) = &*shared;
                    if holds.take() {
                        assert!(device.read(), "used while off");
                        holds.drop_one();
                    }
                }
            }

            fn device() -> super::Arc<(Holds, super::Data<bool>)> {
                let shared = super::Arc::new((Holds::new(), super::Data::new(true)));
                shared.0.set(Phase::On, 0);
                shared
            }

            pub(super) fn falls(users: usize) -> impl Fn(&mut super::Threads) {
                move |m| {
                    let shared = device();
                    for _ in 0..users {
                        m.spawn(user(&shared));
                    }
                    m.spawn(move || {
                        let (holds, device) = &*shared;
                        if holds.fall() {
                            device.write(false);
                            holds.set(Phase::Off, 0);
                            holds.set(Phase::Rising, 0);
                            device.write(true);
                            holds.set(Phase::On, 0);
                        }
                    });
                }
            }

            pub(super) fn closes(users: usize) -> impl Fn(&mut super::Threads) {
                move |m| {
                    let shared = device();
                    for _ in 0..users {
                        m.spawn(user(&shared));
                    }
                    m.spawn(move || {
                        let (holds, device) = &*shared;
                        holds.close();
                        while holds.count() != 0 {
                            modelcheck::spin();
                        }
                        device.write(false);
                        assert_eq!(holds.phase(), Phase::Closed);
                        assert!(!holds.take());
                    });
                }
            }
        }
    )*};
}

holds! {
    holds
    holds_drops_relaxed
    holds_falls_relaxed
    holds_takes_relaxed
    holds_counts_relaxed
}

fn run(test: impl Fn(&mut Threads)) -> Result<Report, Failure> {
    Model::new().run(test)
}

#[test]
fn a_device_is_used_only_while_it_is_on() {
    for users in 1..=2 {
        let falls = run(holds::falls(users)).unwrap_or_else(|f| panic!("{f}"));
        let closes = run(holds::closes(users)).unwrap_or_else(|f| panic!("{f}"));
        println!("{users} user(s): falling {falls:?}, closing {closes:?}");
    }
}

/// The planted bug is found, as the use and the change racing.
#[track_caller]
fn races(result: Result<Report, Failure>) {
    let failure = result.expect_err("the planted bug is not found");
    assert!(failure.message.starts_with("data race"), "{failure}");
}

#[test]
fn every_ordering_is_needed() {
    races(run(holds_drops_relaxed::falls(1)));
    races(run(holds_falls_relaxed::falls(1)));
    races(run(holds_takes_relaxed::falls(1)));
    races(run(holds_counts_relaxed::closes(1)));
}
