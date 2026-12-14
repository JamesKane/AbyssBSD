// SPDX-License-Identifier: BSD-2-Clause
//! What the portable code asks of mounted file systems and of volumes' device nodes, answered
//! while there are neither (ZFS.md §5.7): no file system is found, held or busy, and no volume
//! has a node. Mounting is stage Z2's and volumes' nodes are Z3's.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_ioctl_os.c, zfs_vfsops.c,
//! zvol_os.c and zfs_racct.c.

use core::ffi::{c_char, c_int, c_void};

use abi::errno::Errno;

/// `zfs_vfs_held`.
#[unsafe(no_mangle)]
extern "C" fn zfs_vfs_held(_fs: *const c_void) -> c_int {
    0
}

/// # Safety
/// `fs` is writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_vfs_ref(fs: *mut *mut c_void) -> c_int {
    // SAFETY: the caller's contract.
    unsafe { fs.write(core::ptr::null_mut()) };
    Errno::ESRCH.get()
}

#[unsafe(no_mangle)]
extern "C" fn zfs_vfs_rele(_fs: *mut c_void) {}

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

/// No path names a volume of ours while volumes have no nodes.
#[unsafe(no_mangle)]
extern "C" fn zvol_os_is_zvol(_path: *const c_char) -> c_int {
    0
}

/// A volume is made with no device node, so there is nothing to set up, resize or take down.
#[unsafe(no_mangle)]
extern "C" fn zvol_os_create_minor(_name: *const c_char) -> c_int {
    0
}

#[unsafe(no_mangle)]
extern "C" fn zvol_os_free(_volume: *mut c_void) {}

#[unsafe(no_mangle)]
extern "C" fn zvol_os_remove_minor(_volume: *mut c_void) {}

#[unsafe(no_mangle)]
extern "C" fn zvol_os_rename_minor(_volume: *mut c_void, _name: *const c_char) -> c_int {
    0
}

#[unsafe(no_mangle)]
extern "C" fn zvol_os_set_capacity(_volume: *mut c_void, _capacity: u64) {}

#[unsafe(no_mangle)]
extern "C" fn zvol_os_set_disk_ro(_volume: *mut c_void, _read_only: c_int) {}

#[unsafe(no_mangle)]
extern "C" fn zvol_os_update_volsize(_volume: *mut c_void, _size: u64) -> c_int {
    0
}

#[unsafe(no_mangle)]
extern "C" fn zvol_wait_close(_volume: *mut c_void) {}
