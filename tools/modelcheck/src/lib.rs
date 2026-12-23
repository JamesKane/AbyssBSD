// SPDX-License-Identifier: BSD-2-Clause
//! A model checker for lock-free code (host only).
//!
//! [`check`] runs a small test, a few threads over the atomics of
//! [`atomic`], once for every way it can go: every interleaving of the
//! threads' atomic operations and, for every load, every value the memory
//! model lets it return. A panic, a data race on a [`Data`] and a wait
//! nothing can end are failures, reported with the operations that led there.
//!
//! # The memory model
//!
//! C++20's as an operational model over *views*. A location keeps all its
//! stores in modification order; a thread's view says how far along each
//! location it must have seen; a load may read any store from there on;
//! acquire and release, on operations and fences, carry views between
//! threads; sequentially consistent fences and operations go through one
//! global view. A store may be placed in modification order before others
//! its thread has not seen.
//!
//! What it does not show:
//!
//! - **Load buffering.** A load never returns a store that is executed later,
//!   so a relaxed (or acquire) load delayed past a later relaxed store of its
//!   own thread, which arm64 allows, is not explored.
//! - **Spurious failures** of `compare_exchange_weak`, which is not offered.
//! - Anything beyond the threads and operations the test has.
//!
//! # Waiting
//!
//! A loop that waits calls [`spin`] each time round. The thread then stops
//! until every other thread has finished or waits too, and goes on having seen
//! every store. Nothing is lost if a failed round has no effects of its own:
//! the run where the first look succeeds is explored as well.
//!
//! # Cost
//!
//! Runs that differ only in the order of independent operations are cut with
//! sleep sets. Two or three threads of about five operations are practical.

pub mod atomic;
mod exec;
mod memory;

use std::panic::Location;
use std::sync::{Mutex, PoisonError};

pub use exec::{Failure, Model, Report, Threads};

/// Checks `test` with the default limit, and panics with the failing run's
/// operations if there is one. `test` is called for each run: it makes the
/// shared state and hands over the threads.
pub fn check(test: impl Fn(&mut Threads)) -> Report {
    match Model::new().run(test) {
        Ok(report) => report,
        Err(failure) => panic!("{failure}"),
    }
}

/// One of `0..n`, every one of them explored: for what a thread meets by
/// chance, such as the CPU it is on.
#[must_use]
pub fn choose(n: usize) -> usize {
    exec::choose(n)
}

/// One round of a wait has failed (see the crate's documentation).
#[track_caller]
pub fn spin() {
    exec::spin(Location::caller());
}

/// Memory that is not atomic. Two accesses, one of them a write, that
/// nothing orders are a data race and fail the check. Freeing something is a
/// write to it.
#[derive(Debug, Default)]
pub struct Data<T> {
    value: Mutex<T>,
    accesses: Mutex<exec::Accesses>,
}

impl<T: Copy> Data<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Mutex::new(value),
            accesses: Mutex::default(),
        }
    }

    #[track_caller]
    pub fn read(&self) -> T {
        exec::access(&self.accesses, false, Location::caller());
        *self.value.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[track_caller]
    pub fn write(&self, value: T) {
        exec::access(&self.accesses, true, Location::caller());
        *self.value.lock().unwrap_or_else(PoisonError::into_inner) = value;
    }
}
