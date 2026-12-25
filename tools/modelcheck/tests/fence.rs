// SPDX-License-Identifier: BSD-2-Clause
//! The model of `drm::fence` (docs/graphics/overview.md §5.3): the kernel's own
//! `Completion` and `Completer`, over the checker's atomics.
//!
//! What must hold: whoever asks to be told of a fence is told, whenever it
//! asks, and finds the fence finished then; and whoever finds it finished
//! sees what was done before it was.

use modelcheck::{Data, Failure, Model, Report, Threads};

/// The parts of the kernel the fence uses.
mod abi {
    pub(crate) mod errno {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[allow(clippy::upper_case_acronyms, reason = "the kernel's names")]
        pub(crate) enum Errno {
            EPERM = 1,
            EIO = 5,
            ECANCELED = 85,
        }

        impl Errno {
            pub(crate) fn get(self) -> i32 {
                self as i32
            }

            pub(crate) fn from_raw(n: i32) -> Option<Self> {
                [Self::EPERM, Self::EIO, Self::ECANCELED]
                    .into_iter()
                    .find(|e| e.get() == n)
            }
        }
    }
}

mod vfs {
    pub(crate) mod event {
        pub(crate) trait Wake: Send + Sync {
            fn wake(&self);
        }
    }
}

mod sched {
    pub(crate) struct Interrupted;
    pub(crate) struct Sleepable;
}

mod syncobj {
    use crate::abi::errno::Errno;
    use crate::vfs::event::Wake;
    use std::sync::Arc;

    pub(crate) trait Fence: Send + Sync {
        fn signaled(&self) -> bool;
        fn outcome(&self) -> Option<Result<(), Errno>>;
        fn register(&self, w: &Arc<dyn Wake>);
        #[expect(dead_code, reason = "fence.rs implements it")]
        fn wait(&self, s: &crate::sched::Sleepable, ns: u64) -> bool;
        #[expect(dead_code, reason = "fence.rs implements it")]
        fn wait_interruptible(
            &self,
            s: &crate::sched::Sleepable,
            ns: u64,
        ) -> Result<bool, crate::sched::Interrupted>;
    }

    /// Asleep in the kernel; the checker's waiters look for themselves.
    pub(crate) fn wait_for_word(f: &dyn Fence, _: &crate::sched::Sleepable, _: u64) -> bool {
        f.signaled()
    }

    pub(crate) fn wait_for_word_or_signal(
        f: &dyn Fence,
        _: &crate::sched::Sleepable,
        _: u64,
    ) -> Result<bool, crate::sched::Interrupted> {
        Ok(f.signaled())
    }
}

/// A lock with a spin lock's ordering: taking it acquires what letting go
/// of it released.
mod sync {
    use modelcheck::atomic::{AtomicU64, Ordering};
    use std::ops::{Deref, DerefMut};
    use std::sync::{Mutex, MutexGuard};

    pub(crate) struct SpinLock<T> {
        held: AtomicU64,
        value: Mutex<T>,
    }

    pub(crate) struct Guard<'a, T>(&'a SpinLock<T>, Option<MutexGuard<'a, T>>);

    impl<T> SpinLock<T> {
        pub(crate) fn new(value: T) -> Self {
            Self {
                held: AtomicU64::new(0),
                value: Mutex::new(value),
            }
        }

        pub(crate) fn lock(&self) -> Guard<'_, T> {
            while self
                .held
                .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                modelcheck::spin();
            }
            Guard(self, Some(self.value.lock().unwrap()))
        }
    }

    impl<T> Drop for Guard<'_, T> {
        fn drop(&mut self) {
            self.1 = None;
            self.0.held.store(0, Ordering::Release);
        }
    }

    impl<T> Deref for Guard<'_, T> {
        type Target = T;
        fn deref(&self) -> &T {
            self.1.as_ref().unwrap()
        }
    }

    impl<T> DerefMut for Guard<'_, T> {
        fn deref_mut(&mut self) -> &mut T {
            self.1.as_mut().unwrap()
        }
    }
}

/// A copy of the fence as module `$name`, and `$name::model`: one thread
/// does the work and finishes the fence, by dropping the right if `lose`;
/// `waiters` others ask to be told.
macro_rules! fence {
    ($($name:ident)*) => {$(
        #[allow(dead_code, unused_imports, unreachable_pub, reason = "the kernel's code, whole")]
        mod $name {
            extern crate alloc;
            include!(concat!(env!("OUT_DIR"), "/", stringify!($name), ".rs"));

            struct Waiter {
                fence: Arc<Completion>,
                work: Arc<super::Data<u32>>,
                told: std::sync::atomic::AtomicBool,
            }

            impl Wake for Waiter {
                fn wake(&self) {
                    if self.fence.signaled() {
                        assert_eq!(self.work.read(), 1, "finished before its work");
                        self.told.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            }

            pub(super) fn model(waiters: usize, lose: bool) -> impl Fn(&mut super::Threads) {
                move |m| {
                    let (end, fence) = completion();
                    let work = Arc::new(super::Data::new(0));
                    let all: Vec<_> = (0..waiters)
                        .map(|_| {
                            Arc::new(Waiter {
                                fence: fence.clone(),
                                work: work.clone(),
                                told: false.into(),
                            })
                        })
                        .collect();
                    for w in &all {
                        let w = w.clone();
                        m.spawn(move || {
                            let me: Arc<dyn Wake> = w.clone();
                            w.fence.register(&me);
                        });
                    }
                    m.spawn(move || {
                        work.write(1);
                        if lose {
                            drop(end);
                        } else {
                            end.complete();
                        }
                    });
                    m.finally(move || {
                        let how = if lose { Err(Errno::ECANCELED) } else { Ok(()) };
                        assert_eq!(fence.outcome(), Some(how));
                        for w in &all {
                            assert!(
                                w.told.load(std::sync::atomic::Ordering::SeqCst),
                                "a waiter was never told"
                            );
                        }
                    });
                }
            }
        }
    )*};
}

fence! {
    fence
    fence_finishes_relaxed
    fence_wakes_first
    fence_registers_without_a_look
}

fn run(test: impl Fn(&mut Threads)) -> Result<Report, Failure> {
    Model::new().run(test)
}

#[test]
fn every_waiter_is_told_once_it_has_finished() {
    for (waiters, lose) in [(1, false), (1, true), (2, false)] {
        let report = run(fence::model(waiters, lose)).unwrap_or_else(|f| panic!("{f}"));
        println!("{waiters} waiter(s), lost {lose}: {report:?}");
    }
}

/// The planted bug is found, for the reason it was planted.
#[track_caller]
fn fails(result: Result<Report, Failure>, why: &str) {
    let failure = result.expect_err("the planted bug is not found");
    assert!(failure.message.contains(why), "{failure}");
}

#[test]
fn the_store_the_order_and_the_second_look_are_needed() {
    fails(run(fence_finishes_relaxed::model(1, false)), "data race");
    fails(run(fence_wakes_first::model(1, false)), "never told");
    fails(
        run(fence_registers_without_a_look::model(1, false)),
        "never told",
    );
}
