// SPDX-License-Identifier: BSD-2-Clause
//! The ZFS POSIX layer's operating-system half: the `zfs` file system type, its mounts
//! (`zfsvfs_t`) and files (`znode_t`), on the VFS (docs/storage/zfs.md).
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_vfsops.c,
//! zfs_znode_os.c and zfs_vnops_os.c.

mod acl;
mod aclset;
mod aclvop;
mod ctldir;
mod dir;
mod fs;
pub(crate) mod prune;
mod rename;
mod setattr;
pub(crate) mod sys;
mod unlink;
mod xattr;
pub(crate) mod zfsvfs;
mod znode;

use alloc::sync::Arc;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use abi::mount::{VFCF_DELEGADMIN, VFCF_FILEREVINC, VFCF_JAIL};

/// The `zfs` type registered (`VFS_SET(zfs_vfsops, zfs, ...)`).
pub(crate) fn register() -> Result<(), Errno> {
    vfs::types::register(
        "zfs",
        VFCF_DELEGADMIN | VFCF_JAIL | VFCF_FILEREVINC,
        Arc::new(fs::Type),
    )
}

/// The `zfs` type taken away, when nothing is mounted.
pub(crate) fn unregister() -> Result<(), Errno> {
    vfs::types::unregister("zfs")
}

/// Whether a dataset is mounted (`zfs_busy`).
pub(crate) fn mounted() -> bool {
    fs::ACTIVE.load(Ordering::Acquire) != 0
}

/// `zfsctl_snapshot_unmount`'s work: the mount of snapshot `name` taken down.
pub(crate) fn unmount_snapshot(s: &sched::Sleepable, name: &[u8]) {
    ctldir::unmount_snapshot(s, name);
}
