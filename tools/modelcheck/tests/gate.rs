// SPDX-License-Identifier: BSD-2-Clause
//! The model of `bus::gate` (docs/drivers/model.md §9.2): the kernel's own
//! `Gate` and `PerCpuCounter`, over the checker's atomics.
//!
//! What must hold: when `revoke` returns, no call is inside, everything the
//! calls did has happened, and no later call gets in. A call reads the
//! binding and the revoker then writes it, as freeing it would: were either
//! part wrong, the two would race. A thread may be on another CPU each time
//! it asks.

use std::sync::Arc;

use modelcheck::{Data, Failure, Model, Report, Threads};

/// The parts of the kernel the gate uses.
mod hal {
    /// Two are enough for a count and its other half to be apart.
    pub(crate) const MAX_CPUS: usize = 2;

    pub(crate) struct Cpu(usize);

    impl Cpu {
        pub(crate) fn index(&self) -> usize {
            self.0
        }
    }

    pub(crate) fn cpu_id() -> Cpu {
        Cpu(modelcheck::choose(MAX_CPUS))
    }
}

mod sched {
    #[derive(Debug)]
    pub(crate) struct Sleepable;

    #[track_caller]
    pub(crate) fn yield_now() {
        modelcheck::spin();
    }
}

mod manager {
    use crate::sched::Sleepable;

    pub(crate) struct Manager;

    impl Manager {
        pub(crate) fn log(&self, _: std::fmt::Arguments<'_>) {}
    }

    pub(crate) fn try_manager() -> Option<Manager> {
        None
    }

    pub(crate) fn try_sleep_ms(_: &Sleepable, ms: u64) -> u64 {
        ms
    }
}

#[allow(dead_code, unreachable_pub, reason = "the kernel's code, whole")]
mod sync {
    include!(concat!(env!("OUT_DIR"), "/percpu.rs"));
}

/// A copy of the gate as module `$name`, and `$name::model`: `calls` threads
/// that enter once each, and one that revokes.
macro_rules! gate {
    ($($name:ident)*) => {$(
        #[allow(dead_code, unused_imports, unreachable_pub, reason = "the kernel's code, whole")]
        mod $name {
            extern crate alloc;
            include!(concat!(env!("OUT_DIR"), "/", stringify!($name), ".rs"));

            pub(super) fn model(calls: usize) -> impl Fn(&mut super::Threads) {
                move |m| {
                    let shared = super::Arc::new((Gate::new(), super::Data::new(1)));
                    for _ in 0..calls {
                        let shared = shared.clone();
                        m.spawn(move || {
                            let (gate, binding) = &*shared;
                            if let Ok(_inside) = gate.enter() {
                                assert_eq!(binding.read(), 1, "inside a revoked gate");
                            }
                        });
                    }
                    m.spawn(move || {
                        let (gate, binding) = &*shared;
                        gate.revoke(&crate::sched::Sleepable);
                        binding.write(0);
                        assert_eq!(gate.enter().unwrap_err(), Revoked);
                    });
                }
            }
        }
    )*};
}

gate! {
    gate
    gate_enter_without_fence
    gate_revoke_without_fence
    gate_refused_leaves_elsewhere
    gate_leaves_relaxed
    gate_drains_relaxed
}

fn run(test: impl Fn(&mut Threads)) -> Result<Report, Failure> {
    Model::new().run(test)
}

#[test]
fn revoke_waits_for_every_call() {
    for calls in 1..=2 {
        let report = run(gate::model(calls)).unwrap_or_else(|f| panic!("{f}"));
        println!("{calls} call(s): {report:?}");
    }
}

/// The planted bug is found, as the call and the free racing.
#[track_caller]
fn races(result: Result<Report, Failure>) {
    let failure = result.expect_err("the planted bug is not found");
    assert!(failure.message.starts_with("data race"), "{failure}");
}

#[test]
fn both_fences_are_needed() {
    races(run(gate_enter_without_fence::model(1)));
    races(run(gate_revoke_without_fence::model(1)));
}

/// The bug of docs/dev/unsafe-review.md: it takes a second call to hide the first.
#[test]
fn a_refused_call_must_leave_where_it_entered() {
    run(gate_refused_leaves_elsewhere::model(1)).unwrap_or_else(|f| panic!("{f}"));
    races(run(gate_refused_leaves_elsewhere::model(2)));
}

#[test]
fn leaving_and_draining_are_ordered() {
    races(run(gate_leaves_relaxed::model(1)));
    races(run(gate_drains_relaxed::model(1)));
}
