// SPDX-License-Identifier: BSD-2-Clause
//! How deep an ioctl goes into its caller's kernel stack (docs/ZFS.md §7), measured in debug
//! builds: the stack below the call is painted, and what is no longer painted afterwards
//! counts, interrupts taken meanwhile and all.

#![allow(
    clippy::cast_possible_truncation,
    reason = "an address of these 64-bit targets"
)]

use sched::Sleepable;

#[cfg(debug_assertions)]
mod marks {
    use alloc::format;
    use core::sync::atomic::{AtomicU32, Ordering};

    // SAFETY: the kernel defines it with this signature (kernel/src/exports.rs), and both
    // are of one build.
    unsafe extern "Rust" {
        safe fn abyss_console_write(text: &[u8]);
    }

    const PAINT: u64 = 0x5afe_57ac_5afe_57ac;
    /// What is left unpainted below the frame that paints.
    const MARGIN: u64 = 512;

    /// The deepest so far.
    static DEEPEST: AtomicU32 = AtomicU32::new(0);

    pub(super) fn measure<R>(vector: u32, f: impl FnOnce() -> R) -> R {
        let Some((bottom, top)) = sched::current().stack_bounds() else {
            return f();
        };
        let here = 0_u64;
        let low = core::ptr::from_ref(core::hint::black_box(&here)).addr() as u64 - MARGIN;
        let words = |from: u64, to: u64| (from..to).step_by(8);
        for at in words(bottom, low) {
            // SAFETY: the calling thread's own stack, below every live frame of it; an
            // interrupt taken here has returned before the next write.
            unsafe {
                core::ptr::with_exposed_provenance_mut::<u64>(at as usize).write_volatile(PAINT)
            };
        }
        let result = f();
        let touched = words(bottom, low).find(|&at| {
            // SAFETY: as above.
            unsafe {
                core::ptr::with_exposed_provenance::<u64>(at as usize).read_volatile() != PAINT
            }
        });
        let used = u32::try_from(top - touched.unwrap_or(low)).unwrap_or(u32::MAX);
        if used > DEEPEST.fetch_max(used, Ordering::Relaxed) {
            let line = format!(
                "zfs: ioctl {vector:#x} used {used} of {} bytes of its caller's stack\n",
                top - bottom
            );
            abyss_console_write(line.as_bytes());
        }
        result
    }
}

pub(super) fn measure<R>(_s: &Sleepable, vector: u32, f: impl FnOnce() -> R) -> R {
    #[cfg(debug_assertions)]
    return marks::measure(vector, f);
    #[cfg(not(debug_assertions))]
    {
        let _ = vector;
        f()
    }
}
