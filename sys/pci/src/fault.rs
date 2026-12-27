// SPDX-License-Identifier: BSD-2-Clause
//! Failures the kernel's tests ask for.

use core::sync::atomic::{AtomicBool, Ordering};

static LOSE: AtomicBool = AtomicBool::new(false);

/// The next function to resume does not come back.
pub fn lose_next_resume() {
    LOSE.store(true, Ordering::Relaxed);
}

pub(crate) fn take_lost() -> bool {
    LOSE.load(Ordering::Relaxed) && LOSE.swap(false, Ordering::Relaxed)
}
