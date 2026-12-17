// SPDX-License-Identifier: BSD-2-Clause
//! What a command can reach that is not written yet answers as if there were none: no snapshot is
//! mounted (stage Z3 writes them), and a renamed dataset's mounts show its new name.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vfsops.c and zfs_ctldir.c.

use core::ffi::{c_char, c_int};

/// `zfsctl_snapshot_unmount`: the snapshot `name` (`dataset@snapshot`), if it is mounted,
/// unmounted by force before it goes or changes name.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfsctl_snapshot_unmount(name: *const c_char, _flags: c_int) -> c_int {
    // SAFETY: the C passes a non-null C string.
    let name = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    if name.contains(&b'@') {
        // SAFETY: a control request may sleep.
        let s = unsafe { sched::Sleepable::assume() };
        crate::zpl::unmount_snapshot(&s, name);
    }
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
