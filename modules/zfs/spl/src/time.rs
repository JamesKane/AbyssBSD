// SPDX-License-Identifier: BSD-2-Clause
//! The C's clocks and delays. A tick is a millisecond (`zfs_hz` is 1000).
//!
//! Behavior reference: `gethrtime(9F)`, `ddi_get_lbolt(9F)`, `delay(9F)`.

use core::ffi::{c_int, c_long, c_ulong};

use sched::{Sleepable, WaitQueue};

/// C's `hz`.
#[unsafe(no_mangle)]
static zfs_hz: c_int = 1000;

const NS_PER_TICK: u64 = 1_000_000;
const NS_PER_S: u64 = 1_000_000_000;

/// `timestruc_t`.
#[repr(C)]
pub(crate) struct Timespec {
    seconds: i64,
    nanoseconds: i64,
}

impl Timespec {
    fn of(ns: u64) -> Self {
        Self {
            seconds: i64::try_from(ns / NS_PER_S).unwrap_or(i64::MAX),
            nanoseconds: i64::try_from(ns % NS_PER_S).unwrap_or(0),
        }
    }
}

/// Nanoseconds since boot.
pub(crate) fn now_ns() -> u64 {
    sched::now_ns()
}

/// Ticks since boot.
pub(crate) fn lbolt() -> c_long {
    c_long::try_from(now_ns() / NS_PER_TICK).unwrap_or(c_long::MAX)
}

/// The nanoseconds in `ticks`, none when that is in the past.
pub(crate) fn ticks_to_ns(ticks: c_long) -> u64 {
    u64::try_from(ticks)
        .unwrap_or(0)
        .saturating_mul(NS_PER_TICK)
}

/// Sleeps at least `ns` nanoseconds.
pub(crate) fn sleep_ns(ns: u64) {
    // SAFETY: what C calls to sleep is a thread that may.
    let s = unsafe { Sleepable::assume() };
    let queue = WaitQueue::new();
    sched::wait_for(&s, &queue, &mut || false, Some(ns), false);
}

#[unsafe(no_mangle)]
extern "C" fn gethrtime() -> i64 {
    i64::try_from(now_ns()).unwrap_or(i64::MAX)
}

/// Not the wall clock: what is measured with it is time between.
#[unsafe(no_mangle)]
extern "C" fn getlrtime() -> i64 {
    gethrtime()
}

fn wall() -> u64 {
    sched::realtime_ns().unwrap_or_else(now_ns)
}

#[unsafe(no_mangle)]
extern "C" fn gethrestime(into: &mut core::mem::MaybeUninit<Timespec>) {
    into.write(Timespec::of(wall()));
}

#[unsafe(no_mangle)]
extern "C" fn gethrestime_lasttick(into: &mut core::mem::MaybeUninit<Timespec>) {
    gethrestime(into);
}

#[unsafe(no_mangle)]
extern "C" fn gethrestime_sec() -> c_long {
    c_long::try_from(wall() / NS_PER_S).unwrap_or(c_long::MAX)
}

#[unsafe(no_mangle)]
extern "C" fn spl_getnanouptime(into: &mut core::mem::MaybeUninit<Timespec>) {
    into.write(Timespec::of(now_ns()));
}

#[unsafe(no_mangle)]
extern "C" fn zfs_lbolt() -> c_long {
    lbolt()
}

#[unsafe(no_mangle)]
extern "C" fn delay(ticks: c_long) {
    let ns = ticks_to_ns(ticks);
    if ns != 0 {
        sleep_ns(ns);
    }
}

#[unsafe(no_mangle)]
extern "C" fn spl_usleep_range(least: c_ulong, _most: c_ulong) {
    sleep_ns(least.saturating_mul(1000));
}
