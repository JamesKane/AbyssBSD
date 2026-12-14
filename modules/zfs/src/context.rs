// SPDX-License-Identifier: BSD-2-Clause
//! What loading and unloading `zfs.ko` does (docs/ZFS.md §5.8).

use abi::errno::Errno;
use sched::Sleepable;

// SAFETY: modules/zfs/c/va_check.c defines it, with this signature, and it takes nothing and
// touches only its own locals. It is sound to call if a `VaList` of Rust's is C's `va_list`,
// which both targets' definitions say and the call confirms: were they to differ, it could
// fault rather than answer.
unsafe extern "C" {
    safe fn zfs_abyss_va_check() -> core::ffi::c_int;
}

pub(crate) fn load(s: &Sleepable) -> Result<(), Errno> {
    // C hands `va_list`s to the porting layer, whose layout differs between the architectures
    // and which no host test crosses: every load checks it.
    if zfs_abyss_va_check() != 0 {
        return Err(Errno::ENOEXEC);
    }
    zfs_spl::start(s)
}

pub(crate) fn unload(s: &Sleepable) -> Result<(), Errno> {
    let left = zfs_spl::stop(s);
    if left == zfs_spl::Ledger::default() {
        return Ok(());
    }
    // Something of the C's is still out: the module stays mapped, and says what.
    zfs_spl::report(&left);
    Err(Errno::EBUSY)
}
