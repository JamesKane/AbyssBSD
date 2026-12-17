// SPDX-License-Identifier: BSD-2-Clause
//! What a command can reach that is not written yet answers as if there were none: no snapshot is
//! mounted (stage Z3 writes them), and a renamed dataset's mounts show its new name.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vfsops.c and zfs_ctldir.c.

use core::ffi::{c_char, c_int, c_void};

/// No snapshot is mounted, so there is none to unmount before it goes.
#[unsafe(no_mangle)]
extern "C" fn zfsctl_snapshot_unmount(_name: *const c_void, _flags: c_int) -> c_int {
    0
}

/// `zfsvfs_update_fromname`: a renamed dataset's mounts show its new name.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfsvfs_update_fromname(old: *const c_char, new: *const c_char) {
    // SAFETY: the C passes two non-null C strings (`dsl_dir_rename_sync`'s old and new names).
    let (old, new) = unsafe {
        (
            core::ffi::CStr::from_ptr(old),
            core::ffi::CStr::from_ptr(new),
        )
    };
    crate::zpl::prune::renamed(old.to_bytes(), new.to_bytes());
}
