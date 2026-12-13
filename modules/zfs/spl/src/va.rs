// SPDX-License-Identifier: BSD-2-Clause
//! The Rust side of modules/zfs/c/va_check.c.

use core::ffi::{VaList, c_int, c_long};

/// Adds `pairs` pairs of an `int` and a `long`.
///
/// # Safety
/// `ap` holds them.
unsafe fn sum(pairs: c_int, ap: &mut VaList<'_>) -> c_long {
    (0..pairs)
        .map(|_| {
            // SAFETY: the caller says the next two arguments are these.
            unsafe { c_long::from(ap.next_arg::<c_int>()) + ap.next_arg::<c_long>() }
        })
        .sum()
}

/// # Safety
/// `ap` holds `pairs` pairs of an `int` and a `long`.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_va_list_sum(pairs: c_int, mut ap: VaList<'_>) -> c_long {
    // SAFETY: the caller's contract is `sum`'s.
    unsafe { sum(pairs, &mut ap) }
}

/// # Safety
/// `pairs` pairs of an `int` and a `long` follow.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_va_sum(pairs: c_int, mut ap: ...) -> c_long {
    // SAFETY: the caller's contract is `sum`'s.
    unsafe { sum(pairs, &mut ap) }
}
