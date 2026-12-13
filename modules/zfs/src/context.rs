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

pub(crate) fn load(_: &Sleepable) -> Result<(), Errno> {
    zfs_spl::set_cpus(sched::online_cpus());
    // C hands `va_list`s to the porting layer, whose layout differs between the architectures
    // and which no host test crosses: every load checks it.
    match zfs_abyss_va_check() {
        0 => Ok(()),
        _ => Err(Errno::ENOEXEC),
    }
}

pub(crate) fn unload(_: &Sleepable) -> Result<(), Errno> {
    Ok(())
}
