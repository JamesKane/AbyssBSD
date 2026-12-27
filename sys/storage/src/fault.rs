// SPDX-License-Identifier: BSD-2-Clause
//! Faults the kernel's tests inject into the disk drivers' mapping of a request for its
//! device: memory that runs out, and a buffer that can never be mapped. Nothing is injected
//! until a test names a request.

use core::sync::atomic::{AtomicBool, Ordering};

use sync::SpinLock;
use vm::dma::DmaError;

use crate::bio::Bio;

/// The request refused, by its offset on the driver's disk and its length, and how often it
/// has been.
struct Refusal {
    offset: u64,
    len: usize,
    error: DmaError,
    times: u32,
}

static REFUSAL: SpinLock<Option<Refusal>> = SpinLock::new(None);

/// Whether there is one: all that a request costs without.
static ARMED: AtomicBool = AtomicBool::new(false);

/// Refuses to map requests of `len` bytes at `offset`, with `error`, until [`clear`]. The
/// length should be one that nothing else uses.
pub fn refuse(offset: u64, len: usize, error: DmaError) {
    *REFUSAL.lock() = Some(Refusal {
        offset,
        len,
        error,
        times: 0,
    });
    // Relaxed: set before the request it affects is sent, by its sender.
    ARMED.store(true, Ordering::Relaxed);
}

/// Injects nothing more. Returns how often the request was refused.
pub fn clear() -> u32 {
    ARMED.store(false, Ordering::Relaxed);
    REFUSAL.lock().take().map_or(0, |r| r.times)
}

/// What a driver asks before it maps `bio`.
///
/// # Errors
///
/// The error a test wants mapping it to end with.
#[inline]
pub fn mapping(bio: &Bio) -> Result<(), DmaError> {
    if !ARMED.load(Ordering::Relaxed) {
        return Ok(());
    }
    refused(bio)
}

#[cold]
fn refused(bio: &Bio) -> Result<(), DmaError> {
    match &mut *REFUSAL.lock() {
        Some(r) if r.offset == bio.offset && r.len == bio.len() => {
            r.times += 1;
            Err(r.error)
        }
        _ => Ok(()),
    }
}
