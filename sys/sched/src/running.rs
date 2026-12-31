// SPDX-License-Identifier: BSD-2-Clause
//! Which threads are on a CPU, asked by a thread's address alone.
//!
//! A thread that finds a lock held spins while the owner runs and sleeps
//! once it does not (FreeBSD's `TD_IS_RUNNING(owner)` in `__mtx_lock_sleep`).
//! FreeBSD reads the owner's thread structure for that, with nothing held:
//! its thread structures are never returned to free memory. Here a thread's
//! memory is freed, so the answer is kept outside it: a table, by a hash of
//! the address, that holds the address of a thread while it is on a CPU.
//! A look is one read, and touches nothing of the owner's.
//!
//! The answer only steers spinning. Two running threads whose addresses
//! share a slot leave one of them looking stopped, and so does a thread
//! that leaves a CPU just as another with its slot arrives: their waiters
//! sleep instead of spinning, until the thread is next put on a CPU.

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::thread::Thread;

/// Far more than the CPUs there can be, so that two running threads seldom
/// share a slot.
const SLOTS: usize = 2048;

static ON_CPU: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];

/// 2^64 over the golden ratio.
#[cfg(target_pointer_width = "64")]
const MULTIPLIER: usize = 0x9e37_79b9_7f4a_7c15;

fn slot(addr: usize) -> &'static AtomicUsize {
    // Fibonacci hashing: thread structures are large and aligned, so the
    // low bits say little.
    let h = addr.wrapping_mul(MULTIPLIER) >> (usize::BITS - SLOTS.trailing_zeros());
    &ON_CPU[h]
}

/// `t` is put on a CPU.
#[inline]
pub(crate) fn enter(t: &Thread) {
    let addr = core::ptr::from_ref(t).addr();
    slot(addr).store(addr, Ordering::Relaxed);
}

/// `t` has left its CPU.
#[inline]
pub(crate) fn leave(t: &Thread) {
    let addr = core::ptr::from_ref(t).addr();
    let s = slot(addr);
    if s.load(Ordering::Relaxed) == addr {
        s.store(0, Ordering::Relaxed);
    }
}

/// Whether the thread at `addr` is on a CPU, as far as the table tells.
#[inline]
pub(crate) fn is(addr: usize) -> bool {
    slot(addr).load(Ordering::Relaxed) == addr
}
