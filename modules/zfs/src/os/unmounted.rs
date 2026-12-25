// SPDX-License-Identifier: BSD-2-Clause
//! What the portable code asks of mounted file systems and of volumes' device nodes, answered
//! while there are neither (docs/storage/zfs.md §5.3): no file system is found, held or busy, and no volume
//! has a node. Mounting is stage Z2's and volumes' nodes are Z3's.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_ioctl_os.c, zfs_vfsops.c,
//! zvol_os.c and zfs_racct.c.

use core::ffi::{c_char, c_int, c_void};

use abi::errno::Errno;

#[unsafe(no_mangle)]
extern "C" fn zfs_ioctl_update_mount_cache(_dataset: *const c_char) {}

/// A mounted file system's options override its properties; none is mounted.
#[unsafe(no_mangle)]
extern "C" fn zfs_get_temporary_prop(
    _dataset: *mut c_void,
    _property: c_int,
    _value: *mut u64,
    _source: *mut c_char,
) -> c_int {
    Errno::ESRCH.get()
}

/// Whether a file system is on its way to being unmounted.
#[unsafe(no_mangle)]
extern "C" fn zfs_get_vfs_flag_unmounted(_os: *mut c_void) -> c_int {
    0
}

/// Accounting for resource limits, which FreeBSD's `racct` does and this kernel does not.
#[unsafe(no_mangle)]
extern "C" fn zfs_racct_read(_spa: *mut c_void, _size: u64, _ops: u64, _flags: c_int) {}

#[unsafe(no_mangle)]
extern "C" fn zfs_racct_write(_spa: *mut c_void, _size: u64, _ops: u64, _flags: c_int) {}
