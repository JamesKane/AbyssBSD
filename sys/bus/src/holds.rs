// SPDX-License-Identifier: BSD-2-Clause
//! Whether a device has power, and how many keep it: the one word behind
//! [`crate::powered`]. Taking and dropping a hold is one atomic operation
//! each, in any context; the state changes under the owner's lock.

use core::sync::atomic::{AtomicU64, Ordering};

/// What a device's power is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Off: its registers must not be touched.
    Off,
    /// Being switched on.
    Rising,
    /// On.
    On,
    /// Being switched off. No one holds it.
    Falling,
    /// A change stopped part-way and could not be undone: which supplies
    /// are on is known ([`crate::powered::Fault`]), what the device does
    /// is not.
    Faulted,
    /// Its driver has detached; for good.
    Closed,
}

/// The holds are the low half of the word, the phase is above them.
const PHASE: u64 = 1 << 32;

const fn bits(p: Phase) -> u64 {
    (p as u64) * PHASE
}

/// The phase and the holds.
#[derive(Debug)]
pub(crate) struct Holds(AtomicU64);

impl Holds {
    pub(crate) const fn new() -> Self {
        Self(AtomicU64::new(bits(Phase::Off)))
    }

    pub(crate) fn phase(&self) -> Phase {
        match self.0.load(Ordering::Relaxed) / PHASE {
            0 => Phase::Off,
            1 => Phase::Rising,
            2 => Phase::On,
            3 => Phase::Falling,
            4 => Phase::Faulted,
            _ => Phase::Closed,
        }
    }

    pub(crate) fn count(&self) -> u32 {
        // Acquire: what the holders did is seen once they have let go.
        u32::try_from(self.0.load(Ordering::Acquire) % PHASE).unwrap_or(u32::MAX)
    }

    /// Takes a hold if the device is on.
    pub(crate) fn take(&self) -> bool {
        let mut v = self.0.load(Ordering::Relaxed);
        while v / PHASE == Phase::On as u64 && v % PHASE < PHASE / 2 {
            // Acquire: what switching it on did is seen by who uses it.
            match self
                .0
                .compare_exchange(v, v + 1, Ordering::Acquire, Ordering::Relaxed)
            {
                Ok(_) => return true,
                Err(now) => v = now,
            }
        }
        false
    }

    /// Takes one more, for someone who has one.
    pub(crate) fn again(&self) {
        let was = self.0.fetch_add(1, Ordering::Relaxed);
        // Long before the count would reach the phase, as `Arc`'s.
        assert!(was % PHASE < PHASE / 2, "too many holds");
    }

    /// Drops a hold.
    pub(crate) fn drop_one(&self) {
        // Release: the use is over for whoever switches it off.
        self.0.fetch_sub(1, Ordering::Release);
    }

    /// From on to falling, if no one holds it. From here on no one can.
    pub(crate) fn fall(&self) -> bool {
        self.0
            .compare_exchange(
                bits(Phase::On),
                bits(Phase::Falling),
                Ordering::Acquire,
                Ordering::Relaxed,
            )
            .is_ok()
    }

    /// Sets the phase and `holds`, while no one can hold it: the phase is
    /// neither on nor closed, and the caller is the one who changes it.
    pub(crate) fn set(&self, p: Phase, holds: u32) {
        self.0.store(bits(p) + u64::from(holds), Ordering::Release);
    }

    /// Closed from now on: no new holds. Those there are stay counted.
    pub(crate) fn close(&self) {
        // With both, any phase becomes one past the last, which reads as
        // closed.
        self.0
            .fetch_or(bits(Phase::Closed) | bits(Phase::On), Ordering::Relaxed);
    }
}
