// SPDX-License-Identifier: BSD-2-Clause
//! Frame-record stack walking. The kernel is built with frame pointers
//! (`s0`): a frame pointer is the stack pointer at the function's entry, with
//! the return address 8 bytes below it and the caller's frame pointer 16. Every read goes through
//! [`probe_read`](crate::fixup::probe_read) so a corrupt chain ends the walk
//! instead of faulting again.

use crate::fixup::probe_read;

/// Return addresses up the stack, starting from frame pointer `fp`.
///
/// # Safety
/// `fp` must be zero or the address of a frame record on a kernel stack
/// that stays mapped and whose chain nothing rewrites while the iterator
/// is used: the caller's own stack, or the one this CPU interrupted. Every
/// record the chain names is read if it is mapped, so a chain that is not
/// one of frame records can name a device register; for a stack another
/// thread may run on, use [`walk_within`]. Addresses in the lower half
/// (user addresses) are never read.
pub unsafe fn walk(fp: u64) -> impl Iterator<Item = u64> {
    // SAFETY: the records an intact chain of this function's contract
    // names are memory of that kernel stack, whatever the range.
    unsafe { walk_within(fp, 1 << 63, u64::MAX) }
}

/// As [`walk`], reading only frame records that lie wholly inside
/// `low..high`: the walk ends at the first frame pointer outside it. What
/// is read may change under the walk (the result is then only as good as
/// the chain was).
///
/// # Safety
/// For as long as the iterator is used, every address in `low..high` must
/// be ordinary memory if it is mapped (a kernel stack the caller keeps
/// from being freed): not a device register, not a user address.
pub unsafe fn walk_within(fp: u64, low: u64, high: u64) -> impl Iterator<Item = u64> {
    let mut fp = fp;
    core::iter::from_fn(move || {
        let record = fp.checked_sub(16)?;
        if fp == 0 || !fp.is_multiple_of(8) || record < low || fp > high {
            return None;
        }
        // SAFETY: the record is inside `low..high`, which is ordinary
        // memory if it is mapped, by this function's contract.
        let next = unsafe { probe_read(record) }.ok()?;
        // SAFETY: the same.
        let ret = unsafe { probe_read(record + 8) }.ok()?;
        fp = if next > fp { next } else { 0 };
        // The saved return address is the instruction after the call; step back into
        // the call for symbolization.
        (ret != 0).then_some(ret)
    })
    .take(64)
}

/// The current frame pointer.
#[inline(always)]
pub fn here() -> u64 {
    crate::cpu::frame_pointer()
}
