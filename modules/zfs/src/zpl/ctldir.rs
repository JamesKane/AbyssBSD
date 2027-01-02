// SPDX-License-Identifier: BSD-2-Clause
//! `.zfs`, the control directory of a mounted dataset, and the snapshots mounted under it
//! (docs/storage/zfs.md §9): the directory `.zfs` (inode 1) in the dataset's root, its `snapshot`
//! directory (inode 2), and one directory for each snapshot (inode `SNAPSHOT | object number`
//! of the snapshot, so that it cannot meet a file's number), on which the snapshot is mounted
//! when a lookup first crosses it (`zfsctl_snapdir_lookup`'s `mount_snapshot`). All are read
//! only, owned by the superuser, and mode 0555.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zfs_ctldir.c.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::ffi::c_char;

use abi::errno::Errno;
use abi::mount::{MNT_NOSUID, MNT_RDONLY};
use abi::time::Timespec;
use sched::Sleepable;
use vfs::namei::Namespace;
use vfs::node::{
    Attr, Create, DirEntry, DirectoryNode, Kind, Made, NewNode, Node, NodeOps, SetAttr,
};
use vfs::types::MountRequest;
use vfs::{Cred, Mount, Vnode};

use super::fs::{Entered, Zfs};
use super::sys::*;

/// What every control directory's inode has over the number `stat` shows, so that none meets a
/// file's: objects 1 and 2 are files in some datasets (FreeBSD keys its vnodes by parent too).
const CTL: u64 = 1 << 62;
/// `ZFSCTL_INO_ROOT`: the `.zfs` directory, shown as inode 1.
pub(crate) const ROOT: u64 = CTL | 1;
/// `ZFSCTL_INO_SNAPDIR`: `.zfs/snapshot`, shown as inode 2.
pub(crate) const SNAPDIR: u64 = CTL | 2;
/// What a snapshot directory's inode has over its snapshot's object number.
const SNAPSHOT: u64 = CTL | 1 << 61;
/// `z_ctldir`'s value on a mounted dataset that has a `.zfs`: nothing but not null.
pub(crate) const MARK: usize = 1;

/// The inode of the directory of the snapshot whose object number is `id`.
pub(crate) fn snapshot_ino(id: u64) -> u64 {
    SNAPSHOT | id
}

/// Whether `ino` is one of the control directory's.
pub(crate) fn is_ctl(ino: u64) -> bool {
    ino & CTL != 0
}

/// What one control directory is.
enum What {
    Root,
    SnapDir,
    Snapshot { id: u64, name: Vec<u8> },
}

/// A control directory's node.
pub(crate) struct Ctl {
    zfsvfs: *mut Zfsvfs,
    what: What,
}

// SAFETY: the `zfsvfs_t` is the C's, made for concurrent use under its own locks, and it lives
// as long as its mount, whose vnodes these are.
unsafe impl Send for Ctl {}
// SAFETY: as `Send`; the rest is read only.
unsafe impl Sync for Ctl {}

/// The names a snapshot is listed under, `ZFS_MAX_DATASET_NAME_LEN`.
const NAME_LEN: usize = 256;

/// The next snapshot of `os` from `cookie`: its name, object number, and the cookie after it;
/// `None` at the end.
fn next_snapshot(zfsvfs: *mut Zfsvfs, cookie: u64) -> Result<Option<(Vec<u8>, u64, u64)>, Errno> {
    let mut name = [0 as c_char; NAME_LEN];
    let (mut id, mut off) = (0u64, cookie);
    // SAFETY: the file system is entered by the caller, so its objset is owned; a buffer of
    // the length given and places for the results.
    let error = unsafe {
        zfs_abyss_snap_next(
            rd!(zfsvfs, z_os),
            name.as_mut_ptr(),
            NAME_LEN,
            &raw mut id,
            &raw mut off,
        )
    };
    match error {
        0 => {
            // SAFETY: the C wrote a NUL-terminated name into the buffer.
            let bytes = unsafe { core::ffi::CStr::from_ptr(name.as_ptr()) }.to_bytes();
            Ok(Some((bytes.to_vec(), id, off)))
        }
        e if e == Errno::ENOENT.get() => Ok(None),
        e => Err(super::zfsvfs::errno(e)),
    }
}

/// The name of the snapshot of object number `id`.
fn snapshot_name(zfsvfs: *mut Zfsvfs, id: u64) -> Result<Vec<u8>, Errno> {
    let mut cookie = 0;
    while let Some((name, found, next)) = next_snapshot(zfsvfs, cookie)? {
        if found == id {
            return Ok(name);
        }
        cookie = next;
    }
    Err(Errno::ENOENT)
}

/// The node of control inode `ino` of the (entered) file system `zfsvfs`.
pub(crate) fn load(zfsvfs: *mut Zfsvfs, ino: u64) -> Result<NodeOps, Errno> {
    if rd!(zfsvfs, z_ctldir).is_null() {
        return Err(Errno::ENOENT);
    }
    let what = match ino {
        ROOT => What::Root,
        SNAPDIR => What::SnapDir,
        _ => {
            // Only the inodes this file system hands out: a snapshot's has both bits.
            if ino & SNAPSHOT != SNAPSHOT || ino == SNAPSHOT {
                return Err(Errno::ENOENT);
            }
            let id = ino & !SNAPSHOT;
            What::Snapshot {
                id,
                name: snapshot_name(zfsvfs, id)?,
            }
        }
    };
    Ok(NodeOps::Directory(Box::new(Ctl { zfsvfs, what })))
}

/// `zfsvfs`'s dataset's name.
pub(crate) fn dataset_name(zfsvfs: *mut Zfsvfs) -> Vec<u8> {
    let mut buf = [0 as c_char; NAME_LEN];
    // SAFETY: the file system is entered by the caller; a buffer of the length the C needs.
    unsafe { dmu_objset_name(rd!(zfsvfs, z_os), buf.as_mut_ptr()) };
    // SAFETY: the C wrote a NUL-terminated name into the buffer.
    unsafe { core::ffi::CStr::from_ptr(buf.as_ptr()) }
        .to_bytes()
        .to_vec()
}

fn time(sec: u64, nsec: u64) -> Timespec {
    Timespec {
        tv_sec: i64::try_from(sec).unwrap_or(i64::MAX),
        tv_nsec: i64::try_from(nsec).unwrap_or(0),
    }
}

impl Ctl {
    fn ino(&self) -> u64 {
        match self.what {
            What::Root => ROOT,
            What::SnapDir => SNAPDIR,
            What::Snapshot { id, .. } => SNAPSHOT | id,
        }
    }

    /// `zfsctl_common_getattr` and the nodes' own: the link count and size, and the times.
    fn getattr(&self) -> Result<Attr, Errno> {
        let _in = Entered::new(self.zfsvfs)?;
        let (mut sec, mut nsec) = (0u64, 0u64);
        let nlink = match self.what {
            What::Root => {
                // The root directory's creation time.
                // SAFETY: entered, so the objset is owned.
                let _ = unsafe { zfs_abyss_root_crtime(self.zfsvfs, &raw mut sec, &raw mut nsec) };
                3
            }
            What::SnapDir => {
                // SAFETY: entered, so the objset is owned.
                unsafe {
                    zfs_abyss_snap_cmtime(rd!(self.zfsvfs, z_os), &raw mut sec, &raw mut nsec);
                }
                // SAFETY: as above.
                2 + unsafe { zfs_abyss_snap_count(rd!(self.zfsvfs, z_os)) }
            }
            What::Snapshot { .. } => {
                // SAFETY: entered, so the objset is owned.
                unsafe {
                    zfs_abyss_snap_cmtime(rd!(self.zfsvfs, z_os), &raw mut sec, &raw mut nsec);
                }
                2
            }
        };
        let t = time(sec, nsec);
        Ok(Attr {
            mode: 0o555,
            uid: 0,
            gid: 0,
            nlink,
            size: nlink,
            atime: vfs::now(),
            mtime: t,
            ctime: t,
            birthtime: t,
            fileid: match self.what {
                What::Root => 1,
                What::SnapDir => 2,
                What::Snapshot { id, .. } => id,
            },
            ..Attr::default()
        })
    }
}

impl Node for Ctl {
    fn attr(&self, _s: &Sleepable) -> Attr {
        self.getattr().unwrap_or_default()
    }

    /// `zfsctl_common_access`: nothing here is written.
    fn access(&self, _s: &Sleepable, _cred: &Cred, want: u32) -> Option<Result<(), Errno>> {
        // `VWRITE`.
        Some(if want & 0o200 != 0 {
            Err(Errno::EACCES)
        } else {
            Ok(())
        })
    }

    fn setattr(&mut self, _s: &Sleepable, _cred: &Cred, _a: &SetAttr) -> Result<(), Errno> {
        Err(Errno::EROFS)
    }

    /// The snapshot's directory is where it is mounted.
    fn automount(&self) -> bool {
        matches!(self.what, What::Snapshot { .. })
    }

    fn vptocnp(&self, _s: &Sleepable) -> Option<(u64, Vec<u8>)> {
        Some(match &self.what {
            What::Root => (rd!(self.zfsvfs, z_root), b".zfs".to_vec()),
            What::SnapDir => (ROOT, b"snapshot".to_vec()),
            What::Snapshot { name, .. } => (SNAPDIR, name.clone()),
        })
    }

    fn reclaim(self: Box<Self>, _s: &Sleepable) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

impl DirectoryNode for Ctl {
    /// `zfsctl_root_lookup` and `zfsctl_snapdir_lookup`: `snapshot` in `.zfs`, and the
    /// snapshots by name in it.
    fn lookup(&self, _s: &Sleepable, name: &[u8]) -> Result<u64, Errno> {
        let _in = Entered::new(self.zfsvfs)?;
        match self.what {
            What::Root if name == b"snapshot" => Ok(SNAPDIR),
            What::SnapDir => {
                if name.len() >= NAME_LEN {
                    return Err(Errno::ENOENT);
                }
                let mut cname = name.to_vec();
                cname.push(0);
                let mut id = 0u64;
                // SAFETY: entered, so the objset is owned; a C string and a place for the id.
                let error = unsafe {
                    zfs_abyss_snap_lookup(
                        rd!(self.zfsvfs, z_os),
                        cname.as_ptr().cast(),
                        &raw mut id,
                    )
                };
                if error != 0 {
                    return Err(Errno::ENOENT);
                }
                Ok(SNAPSHOT | id)
            }
            _ => Err(Errno::ENOENT),
        }
    }

    fn parent(&self, _s: &Sleepable) -> u64 {
        match self.what {
            What::Root => rd!(self.zfsvfs, z_root),
            What::SnapDir => ROOT,
            What::Snapshot { .. } => SNAPDIR,
        }
    }

    fn create(
        &mut self,
        _s: &Sleepable,
        _cred: &Cred,
        _name: &[u8],
        _node: &NewNode,
        _c: &Create,
    ) -> Result<Made, Errno> {
        Err(self.refusal())
    }

    fn link(
        &mut self,
        _s: &Sleepable,
        _cred: &Cred,
        _name: &[u8],
        _ino: u64,
        _target: &mut dyn Node,
    ) -> Result<(), Errno> {
        Err(self.refusal())
    }

    fn remove(
        &mut self,
        _s: &Sleepable,
        _cred: &Cred,
        _name: &[u8],
        _child: &mut dyn Node,
    ) -> Result<(), Errno> {
        Err(self.refusal())
    }

    fn rmdir(
        &mut self,
        _s: &Sleepable,
        _cred: &Cred,
        _name: &[u8],
        _child: &mut dyn DirectoryNode,
    ) -> Result<(), Errno> {
        Err(self.refusal())
    }

    /// `zfsctl_root_readdir` and `zfsctl_snapdir_readdir`: `.` and `..`, then `snapshot`, or
    /// the snapshots from the cookie the last one left, as the pool's name table keeps it.
    fn readdir(
        &self,
        _s: &Sleepable,
        from: u64,
        f: &mut dyn FnMut(DirEntry<'_>) -> bool,
    ) -> Result<(), Errno> {
        let _in = Entered::new(self.zfsvfs)?;
        let dir = |name: &'static [u8], ino: u64, next: u64| DirEntry {
            name,
            ino,
            kind: Some(Kind::Directory),
            next,
        };
        if from == 0 && !f(dir(b".", self.ino(), 1)) {
            return Ok(());
        }
        if from <= 1 && !f(dir(b"..", self.parent_ino(), 2)) {
            return Ok(());
        }
        match self.what {
            What::Root => {
                if from <= 2 {
                    f(dir(b"snapshot", SNAPDIR, 3));
                }
            }
            What::SnapDir => {
                let mut cookie = from.saturating_sub(2);
                while let Some((name, id, next)) = next_snapshot(self.zfsvfs, cookie)? {
                    let entry = DirEntry {
                        name: &name,
                        ino: SNAPSHOT | id,
                        kind: Some(Kind::Directory),
                        next: next.saturating_add(2),
                    };
                    if !f(entry) {
                        break;
                    }
                    cookie = next;
                }
            }
            What::Snapshot { .. } => {}
        }
        Ok(())
    }
}

impl Ctl {
    /// What a change here is refused with: `ENOTSUP` in the snapshots' directories
    /// (`zfsctl_snapdir_lookup`), the file system being read only in `.zfs`.
    fn refusal(&self) -> Errno {
        match self.what {
            What::Root => Errno::EROFS,
            _ => Errno::EOPNOTSUPP,
        }
    }

    fn parent_ino(&self) -> u64 {
        match self.what {
            What::Root => rd!(self.zfsvfs, z_root),
            What::SnapDir => ROOT,
            What::Snapshot { .. } => SNAPDIR,
        }
    }
}

/// The `zfsvfs_t` of `m`, if it is a mount of ZFS's.
fn zfsvfs_of(m: &Mount) -> Option<*mut Zfsvfs> {
    m.fs().as_any().downcast_ref::<Zfs>().map(|z| z.zfsvfs)
}

/// `zfsctl_snapdir_lookup`'s `mount_snapshot`: a lookup crossed `v`, the directory of snapshot
/// `name` of `zfs`'s dataset, with nothing mounted on it. The snapshot is mounted read only on
/// it, and the dataset it came from is its parent (`z_parent`). Lookups that meet here find it
/// mounted by one of them: a mount that finds the snapshot already being mounted is retried
/// until it is seen.
pub(crate) fn cross(zfs: &Zfs, s: &Sleepable, v: &Arc<Vnode>, ns: &Namespace) -> Result<(), Errno> {
    // The inode says which snapshot this is; the name the vnode was found under may be an old one
    // (the snapshot renamed since), so the dataset is asked for the present name. A snapshot
    // destroyed since ends as `ENOENT`.
    let ino = v.ino();
    if ino & SNAPSHOT != SNAPSHOT || ino == SNAPSHOT {
        return Ok(());
    }
    let (mut full, name) = {
        let _in = Entered::new(zfs.zfsvfs)?;
        (
            dataset_name(zfs.zfsvfs),
            snapshot_name(zfs.zfsvfs, ino & !SNAPSHOT)?,
        )
    };
    full.push(b'@');
    full.extend_from_slice(&name);
    let Some(entry) = vfs::types::find(b"zfs") else {
        return Err(Errno::ENODEV);
    };
    let on = ns.path_of(s, v, ns.root()).unwrap_or_default();
    let options = [(b"from".to_vec(), full), (b"ro".to_vec(), Vec::new())];
    let mut tries = 0;
    loop {
        if v.mounted().is_some() {
            return Ok(());
        }
        let req = MountRequest {
            options: &options,
            flags: MNT_RDONLY | MNT_NOSUID,
            covered: Some(v),
        };
        match vfs::types::mount(s, &entry, &req) {
            Ok(m) => {
                if let Some(child) = zfsvfs_of(&m) {
                    // SAFETY: the new mount's `zfsvfs_t` is its own, and this one's lives
                    // while the covered vnode, which holds this mount, does.
                    unsafe { (*child).z_parent = zfs.zfsvfs };
                }
                match ns.mount(s, Arc::clone(v), m, &on) {
                    Err(Errno::EBUSY) if v.mounted().is_some() => return Ok(()),
                    r => return r,
                }
            }
            // Another lookup is mounting it, or an unmount of it is ending.
            Err(Errno::EBUSY) if tries < 200 => {
                tries += 1;
                sched::let_run(s, &mut tries.clone());
            }
            Err(e) => return Err(e),
        }
    }
}

/// `zfsctl_umount_snapshots`: the snapshots mounted from `zfs`'s dataset unmounted, as the
/// unmount of the dataset begins, forced when it is.
pub(crate) fn unmount_snapshots(
    zfs: &Zfs,
    s: &Sleepable,
    ns: &Namespace,
    force: bool,
) -> Result<(), Errno> {
    for m in ns.mounts() {
        let Some(child) = zfsvfs_of(&m) else {
            continue;
        };
        // SAFETY: both `zfsvfs_t`s live as long as their mounts, which this holds.
        let ours = unsafe { (*child).z_issnap != 0 && (*child).z_parent == zfs.zfsvfs };
        if ours {
            ns.unmount(s, &m, force)?;
        }
    }
    Ok(())
}

/// `zfsctl_snapshot_unmount`: the mount of snapshot `name` (`pool/dataset@snapshot`), if there
/// is one, unmounted by force; nothing is not an error. The snapshot is about to go or change
/// name, so the names the dataset's mounts have cached for its `.zfs/snapshot` (the old name,
/// which a lookup would otherwise find again) are forgotten.
pub(crate) fn unmount_snapshot(s: &Sleepable, name: &[u8]) {
    let Some(ns) = vfs::namei::global() else {
        return;
    };
    let dataset = name.split(|&c| c == b'@').next().unwrap_or(name);
    for m in ns.mounts() {
        if m.type_name() == "zfs" && m.from_name() == name {
            let _ = ns.unmount(s, &m, true);
        }
    }
    for m in ns.mounts() {
        if m.type_name() == "zfs" && m.from_name() == dataset {
            vfs::cache::purge_fs(m.id);
        }
    }
}
